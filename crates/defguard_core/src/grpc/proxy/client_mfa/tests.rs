use std::{
    net::{IpAddr, Ipv4Addr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use defguard_common::{
    datetime::now_utc,
    db::{
        Id,
        models::{
            Device, DeviceType, User, WireguardNetwork,
            biometric_auth::BiometricAuth,
            device::{DeviceState, WireguardNetworkDevice},
            device_identity::DeviceAttestationStatus,
            mfa_flow::{LocationMfaFlowAssignment, MfaFlow},
            polling_token::PollingToken,
            settings::initialize_current_settings,
            user::{TOTP_CODE_DIGITS, TOTP_CODE_VALIDITY_PERIOD},
            vpn_client_mfa_session::{
                MFA_FAILED_ATTEMPT_CAP, MfaAttribution, VPN_MFA_SESSION_TIMEOUT,
                VpnClientMfaSession, VpnMfaFlowKind,
            },
            vpn_client_session::{VpnClientMfaMethod, VpnClientSession, VpnClientSessionState},
            wireguard::ServiceLocationMode,
        },
        setup_pool,
    },
    secret::SecretStringWrapper,
};
use defguard_proto::{
    client_types::{
        ClientMfaFinishRequest, ClientMfaStartRequest, MfaCodeCredential, MfaFlowApproveRequest,
        MfaFlowRemoteRequest, MfaFlowStartRequest, MfaFlowStepFinishRequest,
        MfaFlowStepStartRequest, MfaMethod, MfaMobileApprovalProof, MfaStartRejectionReason,
        mfa_flow_remote_response, mfa_flow_start_response, mfa_flow_step_finish_request,
        mfa_step_result, mfa_step_started,
    },
    enterprise::{
        attestation::{
            PossessionChallenge, PossessionChallengeSolution, Signature, SignatureAlgorithm,
            possession_challenge_solution,
        },
        posture::{BoolCheck, DevicePostureCheckRequest, DevicePostureData, bool_check},
    },
    proxy::{ClientMfaOidcAuthenticateRequest, ClientMfaTokenValidationRequest, DeviceInfo},
};
use ed25519_dalek::{Signer, SigningKey};
use ipnetwork::IpNetwork;
use openssl::{
    ec::{EcGroup, EcKey},
    hash::MessageDigest,
    nid::Nid,
    pkey::{PKey, Private},
    sign::Signer as OpenSslSigner,
};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use time::OffsetDateTime;
use tokio::{
    sync::{mpsc, oneshot},
    time::{sleep, timeout},
};
use tonic::Code;
use totp_lite::{Sha1, totp_custom};

use super::{
    AwaitRemoteMfaFinishRequest, ClientMfaServer, CoreResponse, MfaStartRejection,
    PostureCheckOutcome, hash_token, remove_remote_mfa_waiter,
};
use crate::{
    enterprise::{
        db::models::{
            device_identity::{DeviceIdentity, DeviceIdentityBackend},
            device_posture::{DevicePosture, DevicePostureLocation, DevicePostureOsRule, OsType},
        },
        handlers::openid_login::build_state,
        license::{License, LicenseTier, SupportType, set_cached_license},
        limits::{Counts, set_counts},
    },
    events::{BidiStreamEvent, BidiStreamEventType, DesktopClientMfaEvent},
    grpc::{
        GatewayCommand, proto::enterprise::license::LicenseLimits,
        proxy::client_mfa::RemoteAuthWaiters,
    },
    mfa_engine::{
        authorize::{EventChannels, create_new_session},
        multi_step::StepCredential,
    },
};

mod android;
mod app_attest;

const REPLACEMENT_MFA_PRESHARED_KEY: &str = "replacement-mfa-psk";
const NEW_MFA_PRESHARED_KEY: &str = "new-psk";
const DEVICE_INFO_IP: &str = "10.0.0.7";

/// The `DeviceInfo` the proxy attaches to every bidi request; audit events are built from it.
fn device_info() -> Option<DeviceInfo> {
    Some(DeviceInfo {
        ip_address: DEVICE_INFO_IP.to_owned(),
        user_agent: Some("defguard-client/1.6.0".to_owned()),
        ..Default::default()
    })
}

#[sqlx::test]
async fn test_posture_check_success_emits_vpn_session_authorized_event(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, _event_rx, mut gateway_rx) = make_server(pool.clone());

    let outcome = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: Some(passing_linux_posture_data()),
                token: Some(token.clone()),
            },
            device_info(),
        )
        .await
        .expect("posture check should pass");
    let preshared_key = match outcome {
        super::PostureCheckOutcome::Approved { preshared_key } => preshared_key,
        super::PostureCheckOutcome::ChallengeRequired { .. } => {
            panic!("unexpected possession challenge")
        }
        super::PostureCheckOutcome::Rejected { failed_checks } => {
            panic!("posture check unexpectedly failed: {failed_checks:?}")
        }
    };

    match gateway_rx
        .try_recv()
        .expect("expected VPN authorization gateway event")
    {
        GatewayCommand::VpnSessionAuthorized(location_id, authorized_device, network_info) => {
            assert_eq!(location_id, location.id);
            assert_eq!(authorized_device.id, device.id);
            assert_eq!(network_info.network_id, location.id);
            assert_eq!(
                network_info
                    .preshared_key
                    .as_ref()
                    .map(defguard_common::secret::SecretStringWrapper::expose_secret),
                Some(preshared_key.as_str())
            );
            assert!(network_info.is_authorized);
        }
        other => panic!("unexpected gateway event: {other:?}"),
    }

    let active_sessions =
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location.id, device.id)
            .await
            .expect("failed to fetch active sessions");
    assert_eq!(active_sessions.len(), 1);
    assert_eq!(
        active_sessions[0]
            .preshared_key
            .as_ref()
            .map(defguard_common::secret::SecretStringWrapper::expose_secret),
        Some(preshared_key.as_str())
    );
}

#[sqlx::test]
async fn test_replacing_posture_session_emits_vpn_session_deauthorized_event(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let mut old_session =
        VpnClientSession::new(location.id, user.id, device.id, Some(now_utc()), false);
    old_session.preshared_key = Some("old-posture-psk".to_owned().into());
    old_session.state = VpnClientSessionState::Connected;
    let old_session = old_session
        .save(&pool)
        .await
        .expect("failed to create previous posture session");
    let token = create_polling_token(&pool, device.id).await;
    let (server, mut event_rx, mut gateway_rx) = make_server(pool.clone());

    server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: Some(passing_linux_posture_data()),
                token: Some(token.clone()),
            },
            device_info(),
        )
        .await
        .expect("replacement posture check should pass");

    match gateway_rx
        .try_recv()
        .expect("expected VPN deauthorization gateway event for replaced posture session")
    {
        GatewayCommand::VpnSessionDeauthorized(location_id, disconnected_device) => {
            assert_eq!(location_id, location.id);
            assert_eq!(disconnected_device.id, device.id);
        }
        other => panic!("unexpected gateway event: {other:?}"),
    }
    match gateway_rx
        .try_recv()
        .expect("expected VPN authorization gateway event for replacement posture session")
    {
        GatewayCommand::VpnSessionAuthorized(location_id, authorized_device, network_info) => {
            assert_eq!(location_id, location.id);
            assert_eq!(authorized_device.id, device.id);
            assert!(network_info.preshared_key.is_some());
        }
        other => panic!("unexpected gateway event: {other:?}"),
    }

    // Replacing a connected posture-only session emits a non-MFA superseded event.
    let event = event_rx
        .try_recv()
        .expect("expected session replaced audit event for replaced posture session");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::SessionSuperseded {
                location: event_location,
                device: event_device,
                is_mfa_session,
            } => {
                assert_eq!(event_location.id, location.id);
                assert_eq!(event_device.id, device.id);
                assert!(!is_mfa_session);
            }
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }

    // The posture success event follows session replacement and commit.
    let event = event_rx
        .try_recv()
        .expect("expected posture check passed audit event");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::PostureCheckPassed { .. } => {}
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }

    let old_session = VpnClientSession::find_by_id(&pool, old_session.id)
        .await
        .expect("failed to reload old posture session")
        .expect("expected old posture session");
    assert_eq!(old_session.state, VpnClientSessionState::Disconnected);
    assert!(old_session.preshared_key.is_none());
}

/// A caller with no token must be refused. Without this, knowing a device's public key is
/// enough to mint a preshared key for it.
#[sqlx::test]
async fn test_posture_check_requires_a_token(_: PgPoolOptions, options: PgConnectOptions) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let (server, _, mut gateway_rx) = make_server(pool.clone());

    for token in [None, Some(String::new())] {
        let err = server
            .handle_posture_check(
                DevicePostureCheckRequest {
                    possession_challenge_solution: None,
                    location_id: location.id,
                    pubkey: device.wireguard_pubkey.clone(),
                    device_posture_data: Some(passing_linux_posture_data()),
                    token,
                },
                device_info(),
            )
            .await;
        let Err(err) = err else {
            panic!("posture check without a token must be refused")
        };
        assert_eq!(err.code(), Code::Unauthenticated);
    }

    // No session may be created and the gateway must not be touched.
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location.id, device.id)
            .await
            .expect("failed to query sessions")
            .is_empty()
    );
    assert!(gateway_rx.try_recv().is_err());
}

/// An unknown token must be refused, so tokens cannot be guessed or replayed after rotation.
#[sqlx::test]
async fn test_posture_check_rejects_unknown_token(_: PgPoolOptions, options: PgConnectOptions) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let (server, _, _) = make_server(pool);

    let err = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: Some(passing_linux_posture_data()),
                token: Some("not-a-real-token".to_owned()),
            },
            device_info(),
        )
        .await;
    let Err(err) = err else {
        panic!("posture check with an unknown token must be refused")
    };
    assert_eq!(err.code(), Code::Unauthenticated);
}

/// Regression test for the session-hijack denial of service: holding a valid token for *one*
/// device must not allow authorizing — and thereby superseding the live session of — another.
#[sqlx::test]
async fn test_posture_check_rejects_token_belonging_to_another_device(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;

    let victim = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, victim.id).await;

    // The attacker is a legitimately enrolled device with a token of its own.
    let attacker = Device::new(
        "attacker-device".to_owned(),
        "attacker-pubkey".to_owned(),
        user.id,
        DeviceType::User,
        None,
        true,
    )
    .save(&pool)
    .await
    .expect("failed to create attacker device");
    let attacker_token = create_polling_token(&pool, attacker.id).await;

    // The victim holds a live session.
    let mut victim_session =
        VpnClientSession::new(location.id, user.id, victim.id, Some(now_utc()), false);
    victim_session.preshared_key = Some("victim-psk".to_owned().into());
    victim_session.state = VpnClientSessionState::Connected;
    let victim_session = victim_session
        .save(&pool)
        .await
        .expect("failed to create victim session");

    let (server, _, mut gateway_rx) = make_server(pool.clone());

    // Attacker presents its own valid token but claims the victim's public key.
    let err = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: victim.wireguard_pubkey.clone(),
                device_posture_data: Some(passing_linux_posture_data()),
                token: Some(attacker_token),
            },
            device_info(),
        )
        .await;
    let Err(err) = err else {
        panic!("a token from another device must not authorize this one")
    };
    assert_eq!(err.code(), Code::Unauthenticated);

    // The victim's session must survive untouched, and the gateway must see nothing.
    let victim_session = VpnClientSession::find_by_id(&pool, victim_session.id)
        .await
        .expect("failed to reload victim session")
        .expect("victim session should still exist");
    assert_eq!(victim_session.state, VpnClientSessionState::Connected);
    assert_eq!(
        victim_session
            .preshared_key
            .as_ref()
            .map(defguard_common::secret::SecretStringWrapper::expose_secret),
        Some("victim-psk"),
        "the victim's preshared key must not have been rotated"
    );
    assert!(
        gateway_rx.try_recv().is_err(),
        "no peer delete or re-create may be sent to the gateway"
    );
}

#[sqlx::test]
async fn test_posture_check_rejects_mfa_enabled_location(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let location = create_mfa_location(&pool).await;
    // A valid token is needed to get past authentication and reach the check under test.
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, _, _) = make_server(pool);

    let Err(err) = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: "irrelevant".to_owned(),
                device_posture_data: None,
                token: Some(token),
            },
            device_info(),
        )
        .await
    else {
        panic!("MFA-enabled location should reject posture-only flow");
    };

    assert_eq!(err.code(), Code::InvalidArgument);
}

/// A location with no postures assigned hands its peers to the gateway without a preshared
/// key, so the only answer that lets a client connect is an empty one. Approving instead of
/// erroring is what allows a service location whose cached config still demands a posture check
/// to recover after an admin unassigns the last posture.
#[sqlx::test]
async fn test_posture_check_without_postures_approves_with_empty_preshared_key(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, _event_rx, mut gateway_rx) = make_server(pool.clone());

    let outcome = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: None,
                token: Some(token),
            },
            device_info(),
        )
        .await
        .expect("location without postures should be approved");

    match outcome {
        super::PostureCheckOutcome::Approved { preshared_key } => assert!(
            preshared_key.is_empty(),
            "a location without postures must not hand out a preshared key"
        ),
        super::PostureCheckOutcome::ChallengeRequired { .. } => {
            panic!("unexpected possession challenge")
        }
        super::PostureCheckOutcome::Rejected { failed_checks } => {
            panic!("posture check unexpectedly failed: {failed_checks:?}")
        }
    }

    // No session may be created and the gateway must not be touched.
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location.id, device.id)
            .await
            .expect("failed to query sessions")
            .is_empty(),
        "no VPN session may be created when a location has no postures"
    );
    assert!(
        gateway_rx.try_recv().is_err(),
        "no gateway command may be sent when a location has no postures"
    );
}

#[sqlx::test]
async fn test_posture_check_without_postures_rejects_device_not_assigned_to_location(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, mut event_rx, mut gateway_rx) = make_server(pool);

    let Err(status) = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey,
                device_posture_data: None,
                token: Some(token),
            },
            device_info(),
        )
        .await
    else {
        panic!("a device not assigned to the location must not be approved");
    };

    assert_eq!(status.code(), Code::PermissionDenied);
    assert_eq!(status.message(), "device is not assigned to location");
    assert!(event_rx.try_recv().is_err());
    assert!(gateway_rx.try_recv().is_err());
}

/// The empty-preshared-key approval must not outrank the access checks: deactivating a user has
/// to stop their devices from getting anything that reads as approval, even on a location with
/// no postures where the approval grants nothing by itself.
#[sqlx::test]
async fn test_posture_check_without_postures_still_rejects_inactive_user(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    let mut user = create_user(&pool).await;
    user.is_active = false;
    user.save(&pool).await.expect("failed to deactivate user");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, _event_rx, _gateway_rx) = make_server(pool.clone());

    let status = match server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: None,
                token: Some(token),
            },
            device_info(),
        )
        .await
    {
        Ok(super::PostureCheckOutcome::Approved { .. }) => {
            panic!("an inactive user must not be approved, even without postures")
        }
        Ok(super::PostureCheckOutcome::ChallengeRequired { .. }) => {
            panic!("unexpected possession challenge")
        }
        Ok(super::PostureCheckOutcome::Rejected { .. }) => {
            panic!("expected an inactive-user error, not a posture rejection")
        }
        Err(status) => status,
    };
    assert_eq!(status.code(), tonic::Code::InvalidArgument);
    assert_eq!(status.message(), "user is inactive");
}

async fn create_blocked_device(pool: &PgPool, user_id: Id) -> Device<Id> {
    let mut device = create_device(pool, user_id).await;
    device.state = DeviceState::Blocked;
    device.save(pool).await.expect("failed to block device");
    device
}

#[sqlx::test]
async fn test_posture_check_rejects_blocked_device(_: PgPoolOptions, options: PgConnectOptions) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    let user = create_user(&pool).await;
    let device = create_blocked_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, _event_rx, mut gateway_rx) = make_server(pool.clone());

    let Err(status) = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: None,
                token: Some(token),
            },
            device_info(),
        )
        .await
    else {
        panic!("a blocked device must not pass the posture check");
    };
    assert_eq!(status.code(), Code::PermissionDenied);
    assert_eq!(status.message(), "device is blocked");
    assert!(gateway_rx.try_recv().is_err());
}

#[sqlx::test]
async fn test_mfa_start_rejects_blocked_device(_: PgPoolOptions, options: PgConnectOptions) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    user.enable_totp(&pool)
        .await
        .expect("failed to enable TOTP");
    let device = create_blocked_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let (server, _event_rx, _gateway_rx) = make_server(pool);

    let status = match server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
    {
        Ok(_) => panic!("a blocked device must not start MFA"),
        Err(MfaStartRejection::Status(status) | MfaStartRejection::LoggedFailure(status)) => status,
        Err(MfaStartRejection::PostureFailed { .. }) => panic!("unexpected posture rejection"),
    };
    assert_eq!(status.code(), Code::PermissionDenied);
    assert_eq!(status.message(), "device is blocked");
}

/// A passing posture evaluation must be auditable, so an operator can see that a headless
/// service location connected and why.
#[sqlx::test]
async fn test_posture_check_pass_emits_posture_check_passed_event(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, mut event_rx, _gateway_rx) = make_server(pool.clone());

    let posture_data = passing_linux_posture_data();
    match server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: Some(posture_data.clone()),
                token: Some(token),
            },
            device_info(),
        )
        .await
        .expect("posture check should pass")
    {
        super::PostureCheckOutcome::Approved { preshared_key } => {
            assert_ne!(preshared_key, "");
        }
        super::PostureCheckOutcome::ChallengeRequired { .. } => {
            panic!("unexpected possession challenge")
        }
        super::PostureCheckOutcome::Rejected { failed_checks } => {
            panic!("posture check unexpectedly failed: {failed_checks:?}")
        }
    }

    let event = event_rx
        .try_recv()
        .expect("expected posture check passed audit event");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::PostureCheckPassed {
                device: event_device,
                location: event_location,
                device_posture_data,
            } => {
                assert_eq!(event_device.id, device.id);
                assert_eq!(event_location.id, location.id);
                assert_eq!(device_posture_data, Some(posture_data));
            }
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }
    assert_eq!(event.context.user_id, user.id);
    assert_eq!(event.context.username, user.username);
    assert_eq!(event.context.ip, Some(DEVICE_INFO_IP.parse().unwrap()));
}

/// A failing posture evaluation must be auditable and revoke an existing posture session.
#[sqlx::test]
async fn test_posture_check_failure_revokes_active_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let mut active_session =
        VpnClientSession::new(location.id, user.id, device.id, Some(now_utc()), false);
    active_session.preshared_key = Some("active-posture-psk".to_owned().into());
    active_session.state = VpnClientSessionState::Connected;
    let active_session = active_session
        .save(&pool)
        .await
        .expect("failed to create active posture session");
    let token = create_polling_token(&pool, device.id).await;
    let (server, mut event_rx, mut gateway_rx) = make_server(pool.clone());

    // the policy requires disk encryption
    let posture_data = DevicePostureData {
        disk_encryption: Some(BoolCheck {
            result: Some(bool_check::Result::Value(false)),
        }),
        ..passing_linux_posture_data()
    };
    let rejected_checks = match server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: Some(posture_data.clone()),
                token: Some(token),
            },
            device_info(),
        )
        .await
        .expect("posture check should complete")
    {
        super::PostureCheckOutcome::Approved { .. } => {
            panic!("posture check with unencrypted disk should be rejected")
        }
        super::PostureCheckOutcome::ChallengeRequired { .. } => {
            panic!("unexpected possession challenge")
        }
        super::PostureCheckOutcome::Rejected { failed_checks } => failed_checks,
    };
    assert_ne!(rejected_checks, [] as [String; 0]);

    let event = event_rx
        .try_recv()
        .expect("expected posture check failed audit event");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::PostureCheckFailed {
                device: event_device,
                location: event_location,
                device_posture_data,
                failed_checks,
            } => {
                assert_eq!(event_device.id, device.id);
                assert_eq!(event_location.id, location.id);
                assert_eq!(device_posture_data, Some(posture_data));
                assert_eq!(failed_checks, rejected_checks);
            }
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }
    assert_eq!(event.context.user_id, user.id);
    assert_eq!(event.context.username, user.username);

    match gateway_rx
        .try_recv()
        .expect("expected rejected posture session to be deauthorized")
    {
        GatewayCommand::VpnSessionDeauthorized(location_id, disconnected_device) => {
            assert_eq!(location_id, location.id);
            assert_eq!(disconnected_device.id, device.id);
        }
        other => panic!("unexpected gateway event: {other:?}"),
    }
    assert!(gateway_rx.try_recv().is_err());

    let event = event_rx
        .try_recv()
        .expect("expected session disconnected audit event");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::Disconnected {
                location: event_location,
                device: event_device,
                is_mfa_session,
            } => {
                assert_eq!(event_location.id, location.id);
                assert_eq!(event_device.id, device.id);
                assert!(!is_mfa_session);
            }
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }
    assert_eq!(event.context.ip, Some(DEVICE_INFO_IP.parse().unwrap()));

    let active_session = VpnClientSession::find_by_id(&pool, active_session.id)
        .await
        .expect("failed to reload active posture session")
        .expect("expected active posture session");
    assert_eq!(active_session.state, VpnClientSessionState::Disconnected);
    assert!(active_session.disconnected_at.is_some());
    assert!(active_session.preshared_key.is_none());
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location.id, device.id)
            .await
            .expect("failed to query sessions")
            .is_empty()
    );
}

#[sqlx::test]
async fn test_legacy_mfa_start_rejects_fido2(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (server, _, _) = make_server(pool);
    let error = match server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: 0,
                pubkey: String::new(),
                method: MfaMethod::Fido2 as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
    {
        Ok(_) => panic!("legacy MFA start must reject FIDO2"),
        Err(MfaStartRejection::Status(error) | MfaStartRejection::LoggedFailure(error)) => error,
        Err(MfaStartRejection::PostureFailed { .. }) => panic!("unexpected posture rejection"),
    };
    assert_eq!(error.code(), Code::Unimplemented);
    assert_eq!(error.message(), "Selected MFA method is not supported");
}

#[sqlx::test]
async fn test_mfa_start_posture_failure_revokes_active_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let mut active_session =
        VpnClientSession::new(location.id, user.id, device.id, Some(now_utc()), true);
    active_session.preshared_key = Some("active-mfa-psk".to_owned().into());
    let active_session = active_session
        .save(&pool)
        .await
        .expect("failed to create active MFA session");
    let (server, mut event_rx, mut gateway_rx) = make_server(pool.clone());
    let posture_data = DevicePostureData {
        disk_encryption: Some(BoolCheck {
            result: Some(bool_check::Result::Value(false)),
        }),
        ..passing_linux_posture_data()
    };

    let outcome = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Email as i32,
                posture_data: Some(posture_data),
            },
            device_info(),
        )
        .await;
    assert!(matches!(
        outcome,
        Err(MfaStartRejection::PostureFailed { .. })
    ));

    match gateway_rx
        .try_recv()
        .expect("expected rejected MFA session to be deauthorized")
    {
        GatewayCommand::VpnSessionDeauthorized(location_id, disconnected_device) => {
            assert_eq!(location_id, location.id);
            assert_eq!(disconnected_device.id, device.id);
        }
        other => panic!("unexpected gateway event: {other:?}"),
    }

    event_rx
        .try_recv()
        .expect("expected posture check failed audit event");
    let event = event_rx
        .try_recv()
        .expect("expected session disconnected audit event");
    assert_eq!(event.context.ip, Some(DEVICE_INFO_IP.parse().unwrap()));

    let active_session = VpnClientSession::find_by_id(&pool, active_session.id)
        .await
        .expect("failed to reload active MFA session")
        .expect("expected active MFA session");
    assert_eq!(active_session.state, VpnClientSessionState::Disconnected);
    assert!(active_session.disconnected_at.is_some());
}

#[sqlx::test]
async fn test_mfa_start_rejects_non_derivable_location_with_update_message(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;

    // Assign a two-step flow so `derive_legacy_mode` returns `None`.
    let mut tx = pool.begin().await.expect("failed to begin tx");
    let (flow, _) = MfaFlow::create(
        &mut tx,
        "multi-step".to_owned(),
        vec![
            vec![VpnClientMfaMethod::Totp],
            vec![VpnClientMfaMethod::Email],
        ],
    )
    .await
    .expect("failed to create flow");
    MfaFlow::assign_to_location(
        &mut tx,
        location.id,
        &[LocationMfaFlowAssignment {
            flow_id: flow.id,
            is_default: true,
            group_ids: Vec::new(),
        }],
    )
    .await
    .expect("failed to assign flow");
    tx.commit().await.expect("failed to commit tx");

    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, _, _) = make_server(pool);

    let error = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect_err("non-derivable location should be rejected");
    let error = match error {
        MfaStartRejection::Status(error) | MfaStartRejection::LoggedFailure(error) => error,
        MfaStartRejection::PostureFailed { .. } => panic!("unexpected posture rejection"),
    };

    assert_eq!(error.code(), Code::FailedPrecondition);
    assert_eq!(
        error.message(),
        "Defguard client version is too old to connect to this location. Please update your client."
    );
    assert!(
        !error.message().contains("no valid license"),
        "rejection message must not contain 'no valid license'"
    );
}

#[sqlx::test]
async fn test_session_revocation_survives_unavailable_side_effect_consumers(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_non_mfa_location(&pool).await;
    save_linux_posture_policy(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let session = VpnClientSession::new(location.id, user.id, device.id, Some(now_utc()), false)
        .save(&pool)
        .await
        .expect("failed to create active posture session");
    let token = create_polling_token(&pool, device.id).await;
    let (server, event_rx, gateway_rx) = make_server(pool.clone());
    drop(event_rx);
    drop(gateway_rx);
    let posture_data = DevicePostureData {
        disk_encryption: Some(BoolCheck {
            result: Some(bool_check::Result::Value(false)),
        }),
        ..passing_linux_posture_data()
    };

    let outcome = server
        .handle_posture_check(
            DevicePostureCheckRequest {
                possession_challenge_solution: None,
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                device_posture_data: Some(posture_data),
                token: Some(token),
            },
            device_info(),
        )
        .await
        .expect("side-effect delivery must not prevent posture rejection");
    assert!(matches!(
        outcome,
        super::PostureCheckOutcome::Rejected { .. }
    ));

    let session = VpnClientSession::find_by_id(&pool, session.id)
        .await
        .expect("failed to reload session")
        .expect("expected session");
    assert_eq!(session.state, VpnClientSessionState::Disconnected);
}

#[sqlx::test]
async fn test_replacing_connected_mfa_session_emits_session_superseded_event(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let location = create_mfa_location(&pool).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let old_session = VpnClientSession::new(location.id, user.id, device.id, Some(now_utc()), true)
        .save(&pool)
        .await
        .expect("failed to create existing MFA session");

    let (gateway_tx, mut gateway_rx) = mpsc::unbounded_channel();
    let (bidi_event_tx, mut event_rx) = mpsc::unbounded_channel();
    let mut conn = pool.acquire().await.expect("failed to acquire connection");

    let channels = EventChannels::new(gateway_tx, bidi_event_tx);
    create_new_session(
        &channels,
        &mut conn,
        &location,
        &user,
        &device,
        true,
        REPLACEMENT_MFA_PRESHARED_KEY.to_owned().into(),
    )
    .await
    .expect("should replace connected MFA session");

    let gateway_event = gateway_rx
        .try_recv()
        .expect("expected MFA gateway disconnect event for replaced connected session");
    match gateway_event {
        GatewayCommand::VpnSessionDeauthorized(location_id, disconnected_device) => {
            assert_eq!(location_id, location.id);
            assert_eq!(disconnected_device.id, device.id);
        }
        other => panic!("unexpected gateway event: {other:?}"),
    }

    let event = event_rx
        .try_recv()
        .expect("expected session replaced audit event for replaced connected session");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::SessionSuperseded {
                location: event_location,
                device: event_device,
                is_mfa_session,
            } => {
                assert_eq!(event_location.id, location.id);
                assert_eq!(event_device.id, device.id);
                assert!(is_mfa_session);
            }
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }
    assert_eq!(event.context.user_id, user.id);
    assert_eq!(event.context.username, user.username);

    let old_session = VpnClientSession::find_by_id(&pool, old_session.id)
        .await
        .expect("failed to query old session")
        .expect("expected old session");
    assert_eq!(old_session.state, VpnClientSessionState::Disconnected);
}

#[sqlx::test]
async fn test_replacing_new_mfa_session_marks_session_disconnected_without_disconnect_audit_event(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let location = create_mfa_location(&pool).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let old_session = VpnClientSession::new(location.id, user.id, device.id, None, true)
        .save(&pool)
        .await
        .expect("failed to create existing new MFA session");

    let (gateway_tx, mut gateway_rx) = mpsc::unbounded_channel();
    let (bidi_event_tx, mut event_rx) = mpsc::unbounded_channel();
    let mut conn = pool.acquire().await.expect("failed to acquire connection");

    let channels = EventChannels::new(gateway_tx, bidi_event_tx);
    create_new_session(
        &channels,
        &mut conn,
        &location,
        &user,
        &device,
        true,
        REPLACEMENT_MFA_PRESHARED_KEY.to_owned().into(),
    )
    .await
    .expect("should replace new MFA session");

    let gateway_event = gateway_rx
        .try_recv()
        .expect("expected MFA gateway disconnect event for replaced new session");
    match gateway_event {
        GatewayCommand::VpnSessionDeauthorized(location_id, disconnected_device) => {
            assert_eq!(location_id, location.id);
            assert_eq!(disconnected_device.id, device.id);
        }
        other => panic!("unexpected gateway event: {other:?}"),
    }

    assert!(matches!(
        event_rx.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));

    let old_session = VpnClientSession::find_by_id(&pool, old_session.id)
        .await
        .expect("failed to query old session")
        .expect("expected old session");
    assert_eq!(old_session.state, VpnClientSessionState::Disconnected);
}

fn make_server(
    pool: PgPool,
) -> (
    ClientMfaServer,
    mpsc::UnboundedReceiver<BidiStreamEvent>,
    mpsc::UnboundedReceiver<GatewayCommand>,
) {
    let (gateway_tx, gateway_rx) = mpsc::unbounded_channel();
    let (bidi_event_tx, bidi_event_rx) = mpsc::unbounded_channel();
    let remote_mfa_responses: RemoteAuthWaiters = Arc::default();

    (
        ClientMfaServer::new(pool, gateway_tx, bidi_event_tx, remote_mfa_responses),
        bidi_event_rx,
        gateway_rx,
    )
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn next_suffix() -> usize {
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

async fn create_user(pool: &PgPool) -> User<Id> {
    let suffix = next_suffix();
    User::new(
        format!("client-mfa-test-{suffix}"),
        Some("pass123"),
        "Tester".to_owned(),
        "ClientMfa".to_owned(),
        format!("client-mfa-{suffix}@example.com"),
        None,
    )
    .save(pool)
    .await
    .expect("failed to create user")
}

async fn create_device(pool: &PgPool, user_id: Id) -> Device<Id> {
    let suffix = next_suffix();
    Device::new(
        format!("client-mfa-device-{suffix}"),
        format!("client-mfa-pubkey-{suffix}"),
        user_id,
        DeviceType::User,
        None,
        true,
    )
    .save(pool)
    .await
    .expect("failed to create device")
}

/// Issues a polling token for a device, as enrollment does. Posture checks require one to
/// authenticate the caller.
async fn create_polling_token(pool: &PgPool, device_id: Id) -> String {
    PollingToken::new(device_id)
        .save(pool)
        .await
        .expect("failed to create polling token")
        .token
}

#[sqlx::test]
async fn test_create_new_mfa_session_disconnects_previous_active_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let location = create_mfa_location(&pool).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let mut previous_session =
        VpnClientSession::new(location.id, user.id, device.id, Some(now_utc()), true);
    previous_session.preshared_key = Some("old-psk".to_owned().into());
    previous_session.state = VpnClientSessionState::Connected;
    let previous_session = previous_session
        .save(&pool)
        .await
        .expect("failed to create previous active MFA session");

    let (gateway_tx, mut gateway_rx) = mpsc::unbounded_channel();
    let (bidi_event_tx, _bidi_event_rx) = mpsc::unbounded_channel();
    let mut conn = pool
        .acquire()
        .await
        .expect("failed to acquire database connection");

    let channels = EventChannels::new(gateway_tx, bidi_event_tx);
    let new_session = create_new_session(
        &channels,
        &mut conn,
        &location,
        &user,
        &device,
        true,
        NEW_MFA_PRESHARED_KEY.to_owned().into(),
    )
    .await
    .expect("failed to create replacement MFA session");

    let previous_session = VpnClientSession::find_by_id(&pool, previous_session.id)
        .await
        .expect("failed to reload previous session")
        .expect("expected previous session to exist");
    assert_eq!(previous_session.state, VpnClientSessionState::Disconnected);
    assert!(previous_session.disconnected_at.is_some());

    let active_sessions =
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location.id, device.id)
            .await
            .expect("failed to fetch active sessions");
    assert_eq!(active_sessions.len(), 1);
    assert_eq!(active_sessions[0].id, new_session.id);
    assert_eq!(
        active_sessions[0]
            .preshared_key
            .as_ref()
            .map(SecretStringWrapper::expose_secret),
        Some(NEW_MFA_PRESHARED_KEY)
    );

    match gateway_rx.try_recv() {
        Ok(GatewayCommand::VpnSessionDeauthorized(location_id, disconnected_device)) => {
            assert_eq!(location_id, location.id);
            assert_eq!(disconnected_device.id, device.id);
        }
        Ok(other) => panic!("unexpected gateway event: {other:?}"),
        Err(error) => panic!("expected MFA disconnect gateway event, got {error:?}"),
    }
}

async fn create_mfa_location(pool: &PgPool) -> WireguardNetwork<Id> {
    WireguardNetwork::new(
        "client-mfa-location".to_owned(),
        51820,
        "vpn.example.com".to_owned(),
        None,
        [IpNetwork::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0).unwrap()],
        true,
        false,
        false,
        false,
        true, // mfa_enabled
        ServiceLocationMode::Disabled,
    )
    .set_address([IpNetwork::new(IpAddr::V4(Ipv4Addr::new(10, 10, 0, 1)), 24).unwrap()])
    .expect("failed to set location address")
    .save(pool)
    .await
    .expect("failed to create location")
}

async fn create_non_mfa_location(pool: &PgPool) -> WireguardNetwork<Id> {
    WireguardNetwork::new(
        "client-posture-location".to_owned(),
        51820,
        "vpn.example.com".to_owned(),
        None,
        [IpNetwork::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0).unwrap()],
        true,
        false,
        false,
        false,
        false, // mfa_enabled
        ServiceLocationMode::Disabled,
    )
    .set_address([IpNetwork::new(IpAddr::V4(Ipv4Addr::new(10, 20, 0, 1)), 24).unwrap()])
    .expect("failed to set location address")
    .save(pool)
    .await
    .expect("failed to create location")
}

async fn attach_device_to_location(pool: &PgPool, location_id: Id, device_id: Id) {
    WireguardNetworkDevice::new(
        location_id,
        device_id,
        vec![IpAddr::V4(Ipv4Addr::new(10, 10, 0, 10))],
    )
    .insert(pool)
    .await
    .expect("failed to attach device to location");
}

async fn create_and_assign_mfa_flow(pool: &PgPool, location_id: Id) {
    let mut tx = pool.begin().await.expect("failed to begin transaction");
    let (flow, _steps) = MfaFlow::create(
        &mut tx,
        "Default Internal MFA".into(),
        vec![vec![
            VpnClientMfaMethod::Totp,
            VpnClientMfaMethod::Email,
            VpnClientMfaMethod::Biometric,
            VpnClientMfaMethod::MobileApprove,
        ]],
    )
    .await
    .expect("failed to create MFA flow");
    MfaFlow::assign_to_location(
        &mut tx,
        location_id,
        &[LocationMfaFlowAssignment {
            flow_id: flow.id,
            is_default: true,
            group_ids: Vec::new(),
        }],
    )
    .await
    .expect("failed to assign MFA flow to location");
    tx.commit().await.expect("failed to commit transaction");
}

async fn setup_mfa_flow_server(
    options: PgConnectOptions,
) -> (
    ClientMfaServer,
    PgPool,
    Id,
    String,
    mpsc::UnboundedReceiver<BidiStreamEvent>,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    user.enable_totp(&pool)
        .await
        .expect("failed to enable TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    BiometricAuth::new(device.id, "mobile-approve-test-key".to_owned())
        .save(&pool)
        .await
        .expect("failed to register mobile authenticator");
    let pubkey = device.wireguard_pubkey.clone();
    let (server, event_rx, _gateway_rx) = make_server(pool.clone());
    (server, pool, location.id, pubkey, event_rx)
}

async fn setup_mobile_mfa_flow_server(
    options: PgConnectOptions,
) -> (
    ClientMfaServer,
    PgPool,
    Id,
    String,
    String,
    SigningKey,
    mpsc::UnboundedReceiver<BidiStreamEvent>,
    mpsc::UnboundedReceiver<GatewayCommand>,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let signing_key = SigningKey::from_bytes(&[11; 32]);
    let auth_pub_key = BASE64_STANDARD.encode(signing_key.verifying_key().to_bytes());
    BiometricAuth::new(device.id, auth_pub_key.clone())
        .save(&pool)
        .await
        .expect("failed to register mobile authenticator");
    let pubkey = device.wireguard_pubkey.clone();
    let (server, event_rx, gateway_rx) = make_server(pool.clone());
    (
        server,
        pool,
        location.id,
        pubkey,
        auth_pub_key,
        signing_key,
        event_rx,
        gateway_rx,
    )
}

async fn setup_totp_mfa_server(
    options: PgConnectOptions,
) -> (
    ClientMfaServer,
    Id,
    String,
    String,
    mpsc::UnboundedReceiver<BidiStreamEvent>,
    mpsc::UnboundedReceiver<GatewayCommand>,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    user.enable_totp(&pool)
        .await
        .expect("failed to enable TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, event_rx, gateway_rx) = make_server(pool);
    let start = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect("start should succeed");
    let token = start.token;

    (
        server,
        location.id,
        device.wireguard_pubkey,
        token,
        event_rx,
        gateway_rx,
    )
}

fn assert_core_error_response(
    response: Option<CoreResponse>,
    request_id: u64,
    status: Code,
    message: &str,
) {
    let response = response.expect("parked waiter should receive a response");
    assert_eq!(response.id, request_id);
    let Some(super::Payload::CoreError(error)) = response.payload else {
        panic!("expected a CoreError response");
    };
    assert_eq!(error.status_code, status as i32);
    assert_eq!(error.message, message);
}

fn assert_superseded_response(response: Option<CoreResponse>, request_id: u64) {
    assert_core_error_response(
        response,
        request_id,
        Code::Aborted,
        "remote MFA wait superseded",
    );
}

#[test]
fn test_remote_waiters_are_scoped_by_contract_and_attempt() {
    let waiters: RemoteAuthWaiters = Arc::default();
    let (multi_signal_tx, _multi_signal_rx) = oneshot::channel();
    waiters.write().unwrap().insert(
        hash_token("multi-token"),
        super::RemoteAuthWaiter {
            waiter_identity: Arc::new(()),
            signal_tx: multi_signal_tx,
            kind: super::RemoteAuthWaiterKind::MultiStep {
                step_attempt_id: "current-attempt".to_owned(),
            },
        },
    );

    assert!(super::take_legacy_remote_mfa_waiter(&waiters, "multi-token").is_none());
    assert!(
        super::take_multi_step_remote_mfa_waiter(&waiters, "multi-token", "stale-attempt")
            .is_none()
    );
    assert!(
        super::take_multi_step_remote_mfa_waiter(&waiters, "multi-token", "current-attempt")
            .is_some()
    );

    let (legacy_signal_tx, _legacy_signal_rx) = oneshot::channel();
    waiters.write().unwrap().insert(
        hash_token("legacy-token"),
        super::RemoteAuthWaiter {
            waiter_identity: Arc::new(()),
            signal_tx: legacy_signal_tx,
            kind: super::RemoteAuthWaiterKind::Legacy {
                preshared_key: Arc::new(std::sync::Mutex::new(None)),
            },
        },
    );
    assert!(
        super::take_multi_step_remote_mfa_waiter(&waiters, "legacy-token", "current-attempt")
            .is_none()
    );
    assert!(super::take_legacy_remote_mfa_waiter(&waiters, "legacy-token").is_some());
}

#[test]
fn test_remove_remote_mfa_waiter_only_removes_matching_identity() {
    let waiters: RemoteAuthWaiters = Arc::default();
    let stale_waiter_identity = Arc::new(());
    let current_waiter_identity = Arc::new(());
    let (signal_tx, _signal_rx) = oneshot::channel();

    waiters.write().unwrap().insert(
        "test-hash".to_owned(),
        super::RemoteAuthWaiter {
            waiter_identity: current_waiter_identity.clone(),
            signal_tx,
            kind: super::RemoteAuthWaiterKind::Legacy {
                preshared_key: Arc::new(std::sync::Mutex::new(None)),
            },
        },
    );

    remove_remote_mfa_waiter(&waiters, "test-hash", &stale_waiter_identity);
    assert!(waiters.read().unwrap().contains_key("test-hash"));

    remove_remote_mfa_waiter(&waiters, "test-hash", &current_waiter_identity);
    assert!(!waiters.read().unwrap().contains_key("test-hash"));
}

#[sqlx::test]
async fn test_duplicate_remote_mfa_park_supersedes_old_waiter_and_preserves_newer(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, _location_id, _pubkey, token, _event_rx, _gateway_rx) =
        setup_totp_mfa_server(options).await;
    let hash = hash_token(&token);

    let (first_response_tx, mut first_response_rx) = mpsc::unbounded_channel();
    server
        .legacy_mfa_remote(
            AwaitRemoteMfaFinishRequest {
                token: token.clone(),
            },
            first_response_tx,
            1,
            device_info(),
        )
        .await
        .expect("first waiter should park");

    let (second_response_tx, mut second_response_rx) = mpsc::unbounded_channel();
    server
        .legacy_mfa_remote(
            AwaitRemoteMfaFinishRequest {
                token: token.clone(),
            },
            second_response_tx,
            2,
            device_info(),
        )
        .await
        .expect("second waiter should replace the first");

    let first_response = timeout(Duration::from_secs(1), first_response_rx.recv())
        .await
        .expect("old waiter should finish after replacement");
    let newer_waiter_registered = server
        .remote_mfa_responses
        .read()
        .expect("failed to read remote MFA waiters")
        .contains_key(&hash);

    server
        .remote_mfa_responses
        .write()
        .expect("failed to write remote MFA waiters")
        .remove(&hash);
    let second_response = timeout(Duration::from_secs(1), second_response_rx.recv())
        .await
        .expect("newer waiter cleanup should finish");

    assert_core_error_response(
        second_response,
        2,
        Code::Internal,
        "remote MFA signal channel closed",
    );
    assert!(
        newer_waiter_registered,
        "old waiter cleanup must not remove the newer waiter"
    );
    assert_superseded_response(first_response, 1);
}

#[sqlx::test]
async fn test_legacy_mfa_remote_timeout_sends_terminal_error(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, _location_id, _pubkey, token, _event_rx, _gateway_rx) =
        setup_totp_mfa_server(options).await;
    let (response_tx, mut response_rx) = mpsc::unbounded_channel();
    server
        .legacy_mfa_remote_with_timeout(
            AwaitRemoteMfaFinishRequest {
                token: token.clone(),
            },
            response_tx,
            3,
            Duration::from_millis(1),
        )
        .await
        .expect("remote waiter should park");

    let response = timeout(Duration::from_secs(1), response_rx.recv())
        .await
        .expect("timed-out legacy waiter should finish");
    assert_core_error_response(
        response,
        3,
        Code::DeadlineExceeded,
        "remote MFA wait timed out",
    );
    assert!(
        !server
            .remote_mfa_responses
            .read()
            .expect("failed to read remote MFA waiters")
            .contains_key(&hash_token(&token)),
        "timeout should remove the waiter"
    );
}

#[sqlx::test]
async fn test_legacy_mfa_start_supersedes_parked_waiter_with_defined_result(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, location_id, pubkey, token, _event_rx, _gateway_rx) =
        setup_totp_mfa_server(options).await;
    let (response_tx, mut response_rx) = mpsc::unbounded_channel();
    server
        .legacy_mfa_remote(
            AwaitRemoteMfaFinishRequest {
                token: token.clone(),
            },
            response_tx,
            1,
            device_info(),
        )
        .await
        .expect("waiter should park");
    assert!(
        server
            .remote_mfa_responses
            .read()
            .expect("failed to read remote MFA waiters")
            .contains_key(&hash_token(&token)),
        "waiter should be registered before the replacement start"
    );

    let replacement = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id,
                pubkey,
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect("replacement start should succeed");
    assert_ne!(replacement.token, "");

    let response = timeout(Duration::from_secs(1), response_rx.recv())
        .await
        .expect("superseded waiter should finish after replacement start");
    assert_superseded_response(response, 1);
}

#[sqlx::test]
async fn test_legacy_mfa_finish_totp_authorizes_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    let secret = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    user.totp_secret = Some(secret.clone());
    user.totp_enabled = true;
    user.save(&pool).await.expect("failed to configure TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, mut event_rx, _gateway_rx) = make_server(pool.clone());

    let start = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect("start should succeed");
    let token = start.token;

    let timestamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let code = totp_custom::<Sha1>(
        TOTP_CODE_VALIDITY_PERIOD,
        TOTP_CODE_DIGITS,
        &secret,
        timestamp,
    );

    let response = server
        .legacy_mfa_finish(
            ClientMfaFinishRequest {
                token: token.clone(),
                code: Some(code),
                auth_pub_key: None,
            },
            device_info(),
        )
        .await
        .expect("finish should succeed");
    assert_ne!(response.preshared_key, "");

    // The successful finish is audited.
    let event = event_rx
        .try_recv()
        .expect("expected desktop client MFA success event");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::Success {
                attribution:
                    MfaAttribution {
                        snapshot,
                        flow_name,
                    },
                ..
            } => {
                assert_eq!(flow_name.as_deref(), Some("Default Internal MFA"));
                assert_eq!(snapshot.steps.len(), 1);
                assert_eq!(snapshot.steps[0].satisfied, Some(VpnClientMfaMethod::Totp));
                assert!(
                    snapshot.steps[0]
                        .methods
                        .contains(&VpnClientMfaMethod::Totp)
                );
            }
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }

    // The authorized session records only that MFA was used.
    let sessions =
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location.id, device.id)
            .await
            .expect("failed to fetch active sessions");
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].is_mfa_session);

    // The in-progress session is gone.
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test]
async fn test_legacy_mfa_finish_failure_cap_deletes_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    let secret = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    user.totp_secret = Some(secret);
    user.totp_enabled = true;
    user.save(&pool).await.expect("failed to configure TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, mut event_rx, _gateway_rx) = make_server(pool.clone());

    let start = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect("start should succeed");
    let token = start.token;

    // Repeating a wrong code trips the per-step cap and deletes the session.
    for _ in 0..MFA_FAILED_ATTEMPT_CAP {
        let result = server
            .legacy_mfa_finish(
                ClientMfaFinishRequest {
                    token: token.clone(),
                    code: Some("000000".to_owned()),
                    auth_pub_key: None,
                },
                device_info(),
            )
            .await;
        assert!(result.is_err());
    }

    // The session is deleted once the cap is reached.
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
            .await
            .unwrap()
            .is_none()
    );

    // Each rejected proof is audited.
    for _ in 0..MFA_FAILED_ATTEMPT_CAP {
        let event = event_rx
            .try_recv()
            .expect("expected desktop client MFA failed event");
        match event.event {
            BidiStreamEventType::DesktopClientMfa(event) => match *event {
                DesktopClientMfaEvent::Failed { .. } => {}
                other => panic!("unexpected bidi event: {other:?}"),
            },
            other => panic!("unexpected bidi stream event type: {other:?}"),
        }
    }
}

async fn start_mfa_session_direct(pool: &PgPool, ttl: Duration) -> String {
    let location = create_mfa_location(pool).await;
    let user = create_user(pool).await;
    let device = create_device(pool, user.id).await;
    let mut tx = pool.begin().await.unwrap();
    let (_, outcome) = VpnClientMfaSession::<Id>::start(
        &mut tx,
        location.id,
        device.id,
        user.id,
        1,
        vec![vec![VpnClientMfaMethod::Totp]],
        VpnMfaFlowKind::Legacy,
        VpnClientMfaMethod::Totp,
        None,
        ttl,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    outcome.token
}

#[sqlx::test]
async fn test_validate_mfa_token(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (server, _event_rx, _gateway_rx) = make_server(pool.clone());

    // Unknown token.
    let resp = server
        .validate_mfa_token(ClientMfaTokenValidationRequest {
            token: "nonexistent".to_owned(),
        })
        .await
        .unwrap();
    assert!(!resp.token_valid);

    // Expired token.
    let expired = start_mfa_session_direct(&pool, Duration::ZERO).await;
    let resp = server
        .validate_mfa_token(ClientMfaTokenValidationRequest { token: expired })
        .await
        .unwrap();
    assert!(!resp.token_valid);

    // Active token.
    let active = start_mfa_session_direct(&pool, VPN_MFA_SESSION_TIMEOUT).await;
    let resp = server
        .validate_mfa_token(ClientMfaTokenValidationRequest { token: active })
        .await
        .unwrap();
    assert!(resp.token_valid);
}

#[sqlx::test]
async fn test_mfa_flow_remote_wakes_matching_attempt_and_delivers_psk(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, auth_pub_key, signing_key, _event_rx, _gateway_rx) =
        setup_mobile_mfa_flow_server(options).await;
    let start = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey: pubkey.clone(),
                posture_data: None,
                selected_methods: vec![MfaMethod::MobileApprove as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should succeed");
    let response = start;
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("flow start should be accepted");
    };
    let first_step = accepted
        .first_step
        .expect("flow start must include an attempt");
    let challenge = match first_step
        .challenge
        .expect("MobileApprove must include a signature challenge")
    {
        mfa_step_started::Challenge::Signature(challenge) => challenge.challenge,
        other @ mfa_step_started::Challenge::Fido2(_) => panic!("unexpected challenge: {other:?}"),
    };
    let token = accepted.token;
    let step_attempt_id = first_step.step_attempt_id;
    let (response_tx, mut response_rx) = mpsc::unbounded_channel();
    server
        .mfa_flow_remote(
            MfaFlowRemoteRequest {
                token: token.clone(),
                step_attempt_id: step_attempt_id.clone(),
            },
            response_tx,
            42,
            device_info(),
        )
        .await
        .expect("remote waiter should park");
    assert!(
        server
            .remote_mfa_responses
            .read()
            .expect("failed to read remote MFA waiters")
            .contains_key(&hash_token(&token))
    );

    let stale_error = server
        .mfa_flow_approve(
            MfaFlowApproveRequest {
                token: token.clone(),
                step_attempt_id: "stale-attempt".to_owned(),
                proof: Some(MfaMobileApprovalProof {
                    signature: String::new(),
                    auth_pub_key: auth_pub_key.clone(),
                }),
            },
            device_info(),
        )
        .await
        .expect_err("a mismatched approval must be rejected");
    assert_eq!(stale_error.code(), Code::InvalidArgument);
    assert_eq!(stale_error.message(), "stale MFA attempt");
    assert!(response_rx.try_recv().is_err());
    assert!(
        server
            .remote_mfa_responses
            .read()
            .expect("failed to read remote MFA waiters")
            .contains_key(&hash_token(&token))
    );

    let signature = BASE64_STANDARD.encode(signing_key.sign(challenge.as_bytes()).to_bytes());
    server
        .mfa_flow_approve(
            MfaFlowApproveRequest {
                token: token.clone(),
                step_attempt_id,
                proof: Some(MfaMobileApprovalProof {
                    signature,
                    auth_pub_key,
                }),
            },
            device_info(),
        )
        .await
        .expect("matching approval should wake the remote waiter");

    let response = timeout(Duration::from_secs(2), response_rx.recv())
        .await
        .expect("remote waiter should finish after approval")
        .expect("remote response sender should remain available");
    let Some(super::Payload::MfaFlowRemote(response)) = response.payload else {
        panic!("expected a typed remote flow response");
    };
    let Some(mfa_flow_remote_response::Outcome::Result(result)) = response.outcome else {
        panic!("remote response must include a result");
    };
    let Some(mfa_step_result::Outcome::Completed(completed)) = result.outcome else {
        panic!("expected a completed remote result");
    };
    assert_ne!(completed.preshared_key, "");
    let remote_preshared_key = completed.preshared_key;
    assert!(
        server
            .remote_mfa_responses
            .read()
            .expect("failed to read remote MFA waiters")
            .is_empty()
    );
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
            .await
            .expect("session lookup should succeed")
            .is_none()
    );
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .expect("device lookup should succeed")
        .expect("device should exist");
    let sessions =
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location_id, device.id)
            .await
            .expect("VPN session lookup should succeed");
    assert_eq!(sessions.len(), 1);
    assert_eq!(
        Some(remote_preshared_key.as_str()),
        sessions[0]
            .preshared_key
            .as_ref()
            .map(SecretStringWrapper::expose_secret)
    );
}

#[sqlx::test]
async fn test_mfa_flow_remote_observes_approval_before_registration(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, auth_pub_key, signing_key, _event_rx, _gateway_rx) =
        setup_mobile_mfa_flow_server(options).await;
    let start = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey: pubkey.clone(),
                posture_data: None,
                selected_methods: vec![MfaMethod::MobileApprove as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should succeed");
    let response = start;
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("flow start should be accepted");
    };
    let first_step = accepted
        .first_step
        .expect("flow start must include an attempt");
    let challenge = match first_step
        .challenge
        .expect("MobileApprove must include a signature challenge")
    {
        mfa_step_started::Challenge::Signature(challenge) => challenge.challenge,
        other @ mfa_step_started::Challenge::Fido2(_) => panic!("unexpected challenge: {other:?}"),
    };
    let token = accepted.token;
    let step_attempt_id = first_step.step_attempt_id;
    let signature = BASE64_STANDARD.encode(signing_key.sign(challenge.as_bytes()).to_bytes());

    server
        .mfa_flow_approve(
            MfaFlowApproveRequest {
                token: token.clone(),
                step_attempt_id: step_attempt_id.clone(),
                proof: Some(MfaMobileApprovalProof {
                    signature,
                    auth_pub_key,
                }),
            },
            device_info(),
        )
        .await
        .expect("approval should be marked before remote waiting starts");
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
            .await
            .expect("session lookup should succeed")
            .is_some()
    );
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .expect("device lookup should succeed")
        .expect("device should exist");
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(
            &pool,
            location_id,
            device.id,
        )
        .await
        .expect("VPN session lookup should succeed")
        .is_empty()
    );

    let (response_tx, mut response_rx) = mpsc::unbounded_channel();
    server
        .mfa_flow_remote(
            MfaFlowRemoteRequest {
                token: token.clone(),
                step_attempt_id,
            },
            response_tx,
            43,
            device_info(),
        )
        .await
        .expect("remote waiter should observe the durable approval");
    let response = timeout(Duration::from_secs(2), response_rx.recv())
        .await
        .expect("remote waiter should finish")
        .expect("remote response sender should remain available");
    let Some(super::Payload::MfaFlowRemote(response)) = response.payload else {
        panic!("expected a typed remote flow response");
    };
    let Some(mfa_flow_remote_response::Outcome::Result(result)) = response.outcome else {
        panic!("remote response must include a result");
    };
    let Some(mfa_step_result::Outcome::Completed(completed)) = result.outcome else {
        panic!("expected a completed remote result");
    };
    assert_ne!(completed.preshared_key, "");
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
            .await
            .expect("session lookup should succeed")
            .is_none()
    );
}

#[sqlx::test]
async fn test_mfa_flow_remote_timeout_cleans_its_waiter(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, _auth_pub_key, _signing_key, _event_rx, _gateway_rx) =
        setup_mobile_mfa_flow_server(options).await;
    let start = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey: pubkey.clone(),
                posture_data: None,
                selected_methods: vec![MfaMethod::MobileApprove as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should succeed");
    let response = start;
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("flow start should be accepted");
    };
    let step_attempt_id = accepted
        .first_step
        .expect("flow start must include an attempt")
        .step_attempt_id;
    let token = accepted.token;
    let (response_tx, mut response_rx) = mpsc::unbounded_channel();
    server
        .mfa_flow_remote_with_timeout(
            MfaFlowRemoteRequest {
                token: token.clone(),
                step_attempt_id: step_attempt_id.clone(),
            },
            response_tx,
            44,
            device_info(),
            Duration::from_millis(1),
        )
        .await
        .expect("remote waiter should park");

    timeout(Duration::from_secs(1), async {
        loop {
            if server
                .remote_mfa_responses
                .read()
                .expect("failed to read remote MFA waiters")
                .is_empty()
            {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("timeout cleanup should remove the owning waiter");
    let response = timeout(Duration::from_secs(1), response_rx.recv())
        .await
        .expect("timed-out remote waiter should send a response");
    assert_core_error_response(
        response,
        44,
        Code::DeadlineExceeded,
        "remote MFA wait timed out",
    );

    let (response_tx, mut response_rx) = mpsc::unbounded_channel();
    server
        .mfa_flow_remote_with_timeout(
            MfaFlowRemoteRequest {
                token: token.clone(),
                step_attempt_id,
            },
            response_tx,
            45,
            device_info(),
            Duration::from_secs(5),
        )
        .await
        .expect("remote waiter should park");
    let waiter = server
        .remote_mfa_responses
        .write()
        .expect("failed to write remote MFA waiters")
        .remove(&hash_token(&token))
        .expect("parked waiter should be registered");
    drop(waiter);
    let response = timeout(Duration::from_secs(1), response_rx.recv())
        .await
        .expect("closed signal receiver should send a response");
    assert_core_error_response(
        response,
        45,
        Code::Internal,
        "remote MFA signal channel closed",
    );
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
            .await
            .expect("session lookup should succeed")
            .is_some()
    );
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .expect("device lookup should succeed")
        .expect("device should exist");
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(
            &pool,
            location_id,
            device.id,
        )
        .await
        .expect("VPN session lookup should succeed")
        .is_empty()
    );
}

#[sqlx::test]
async fn test_mfa_flow_start_returns_initial_attempt(_: PgPoolOptions, options: PgConnectOptions) {
    let (server, pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let outcome = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey,
                posture_data: None,
                selected_methods: vec![MfaMethod::Totp as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should succeed");
    let response = outcome;
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("flow start should return an accepted outcome");
    };
    let first_step = accepted
        .first_step
        .expect("accepted flow start must include the first step");
    assert_ne!(accepted.token, "");
    assert_ne!(first_step.step_attempt_id, "");
    assert!(first_step.challenge.is_none());

    let session = VpnClientMfaSession::<Id>::find_active_by_token(&pool, &accepted.token)
        .await
        .expect("session lookup should succeed")
        .expect("flow start must persist a session");
    assert_eq!(session.flow_kind, VpnMfaFlowKind::MultiStep);
    assert_eq!(
        first_step.step_attempt_id,
        session
            .ephemeral_state
            .as_ref()
            .expect("flow start must persist an attempt")
            .0
            .step_attempt_id
    );
}

#[sqlx::test]
async fn test_mfa_flow_start_rejection_does_not_create_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let outcome = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey,
                posture_data: None,
                selected_methods: vec![MfaMethod::Fido2 as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should return a typed rejection");
    let response = outcome;
    let Some(mfa_flow_start_response::Outcome::Rejected(rejected)) = response.outcome else {
        panic!("flow start should return a rejected outcome");
    };
    assert_eq!(rejected.rejections.len(), 1);
    assert_eq!(rejected.rejections[0].step, 0);
    assert_eq!(
        rejected.rejections[0].reason,
        MfaStartRejectionReason::MfaStartRejectionMethodNotInStep as i32
    );
    let session_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM vpn_client_mfa_session WHERE location_id = $1")
            .bind(location_id)
            .fetch_one(&pool)
            .await
            .expect("session count should succeed");
    assert_eq!(session_count, 0);
}

#[sqlx::test]
async fn test_mfa_flow_step_start_returns_typed_attempt(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let start = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey,
                posture_data: None,
                selected_methods: vec![MfaMethod::Totp as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should succeed");
    let response = start;
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("flow start should return an accepted outcome");
    };
    let initial_attempt = accepted
        .first_step
        .expect("accepted flow start must include the first step")
        .step_attempt_id;

    let step = server
        .mfa_flow_step_start(MfaFlowStepStartRequest {
            token: accepted.token.clone(),
            method: MfaMethod::MobileApprove as i32,
        })
        .await
        .expect("flow step start should succeed");
    let started = step.started.expect("step start must include its result");
    assert_ne!(started.step_attempt_id, "");
    assert_ne!(started.step_attempt_id, initial_attempt);
    let Some(mfa_step_started::Challenge::Signature(challenge)) = started.challenge else {
        panic!("mobile-approve step start should return a signature challenge");
    };
    assert_ne!(challenge.challenge, "");

    let session = VpnClientMfaSession::<Id>::find_active_by_token(&pool, &accepted.token)
        .await
        .expect("session lookup should succeed")
        .expect("flow step start must preserve the session");
    assert_eq!(
        started.step_attempt_id,
        session
            .ephemeral_state
            .as_ref()
            .expect("flow step start must persist an attempt")
            .0
            .step_attempt_id
    );
}

#[test]
fn test_encode_step_started_uses_typed_challenge_arms() {
    let signature = super::encode_step_started(
        VpnClientMfaMethod::MobileApprove,
        "signature-attempt".to_owned(),
        Some("signature-challenge".to_owned()),
        Vec::new(),
    )
    .expect("signature challenge should be well formed");
    assert!(matches!(
        signature.challenge,
        Some(mfa_step_started::Challenge::Signature(challenge))
            if challenge.challenge == "signature-challenge"
    ));

    let fido2 = super::encode_step_started(
        VpnClientMfaMethod::Fido2,
        "fido2-attempt".to_owned(),
        Some("fido2-challenge".to_owned()),
        vec!["credential".to_owned()],
    )
    .expect("FIDO2 challenge should be well formed");
    assert!(matches!(
        fido2.challenge,
        Some(mfa_step_started::Challenge::Fido2(challenge))
            if challenge.challenge == "fido2-challenge"
                && challenge.credential_ids == ["credential"]
    ));
}

#[sqlx::test]
async fn test_mfa_flow_step_finish_rejects_untyped_totp_submission(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, _pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let start = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey,
                posture_data: None,
                selected_methods: vec![MfaMethod::Totp as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should succeed");
    let response = start;
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("flow start should be accepted");
    };
    let attempt_id = accepted
        .first_step
        .expect("flow start must include an attempt")
        .step_attempt_id;
    let error = server
        .mfa_flow_step_finish(
            MfaFlowStepFinishRequest {
                token: accepted.token,
                step_attempt_id: attempt_id,
                submission: None,
            },
            device_info(),
        )
        .await;
    let Err(error) = error else {
        panic!("a TOTP step must reject an empty typed submission");
    };
    assert_eq!(error.code(), Code::InvalidArgument);
    assert_eq!(
        error.message(),
        "MFA credential does not match the selected method"
    );
}

#[test]
fn test_flow_step_finish_converts_typed_code_submission() {
    let (token, proof) = super::into_step_proof(MfaFlowStepFinishRequest {
        token: "token".to_owned(),
        step_attempt_id: "attempt".to_owned(),
        submission: Some(mfa_flow_step_finish_request::Submission::Code(
            MfaCodeCredential {
                code: "123456".to_owned(),
            },
        )),
    });
    assert_eq!(token, "token");
    assert_eq!(proof.step_attempt_id, "attempt");
    assert_eq!(
        proof.credential,
        Some(StepCredential::Code("123456".to_owned()))
    );
}

#[sqlx::test]
async fn test_mfa_flow_remote_rejects_non_mobile_step(_: PgPoolOptions, options: PgConnectOptions) {
    let (server, _pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let start = server
        .mfa_flow_start(
            MfaFlowStartRequest {
                possession_challenge_solution: None,
                location_id,
                pubkey,
                posture_data: None,
                selected_methods: vec![MfaMethod::Totp as i32],
            },
            device_info(),
        )
        .await
        .expect("flow start should succeed");
    let response = start;
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("flow start should be accepted");
    };
    let attempt_id = accepted
        .first_step
        .expect("flow start must include an attempt")
        .step_attempt_id;
    let (response_tx, _response_rx) = mpsc::unbounded_channel();
    let error = server
        .mfa_flow_remote(
            MfaFlowRemoteRequest {
                token: accepted.token,
                step_attempt_id: attempt_id,
            },
            response_tx,
            1,
            device_info(),
        )
        .await
        .expect_err("remote waiting must reject a non-MobileApprove step");
    assert_eq!(error.code(), Code::InvalidArgument);
    assert_eq!(error.message(), "MFA method is not MobileApprove");
}

#[sqlx::test]
async fn test_legacy_mfa_start_supersedes_existing_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    user.enable_totp(&pool)
        .await
        .expect("failed to enable TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, mut event_rx, _gateway_rx) = make_server(pool.clone());

    let request = || ClientMfaStartRequest {
        location_id: location.id,
        pubkey: device.wireguard_pubkey.clone(),
        method: MfaMethod::Totp as i32,
        posture_data: None,
    };

    let first = server
        .legacy_mfa_start(request(), device_info())
        .await
        .expect("first start should succeed");
    let first_token = first.token;
    let first_session = VpnClientMfaSession::<Id>::find_active_by_token(&pool, &first_token)
        .await
        .unwrap()
        .expect("legacy start must persist a session");
    assert_eq!(first_session.flow_kind, VpnMfaFlowKind::Legacy);

    let second = server
        .legacy_mfa_start(request(), device_info())
        .await
        .expect("second start should succeed");
    let second_token = second.token;

    // The first token no longer validates; the second one does.
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &first_token)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &second_token)
            .await
            .unwrap()
            .is_some()
    );

    let event = event_rx
        .try_recv()
        .expect("expected an audit event for the superseded login");
    match event.event {
        BidiStreamEventType::DesktopClientMfa(event) => match *event {
            DesktopClientMfaEvent::MfaLoginSuperseded {
                location: event_location,
                device: event_device,
            } => {
                assert_eq!(event_location.id, location.id);
                assert_eq!(event_device.id, device.id);
            }
            other => panic!("unexpected bidi event: {other:?}"),
        },
        other => panic!("unexpected bidi stream event type: {other:?}"),
    }
}

/// Malformed device info is rejected before anything is written. Were it parsed after the
/// session was persisted, the failing request would leave a live orphan row behind and,
/// worse, would already have superseded the caller's previous session.
#[sqlx::test]
async fn test_legacy_mfa_start_rejects_bad_device_info_without_persisting(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    user.enable_totp(&pool)
        .await
        .expect("failed to enable TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, _event_rx, _gateway_rx) = make_server(pool.clone());

    let request = || ClientMfaStartRequest {
        location_id: location.id,
        pubkey: device.wireguard_pubkey.clone(),
        method: MfaMethod::Totp as i32,
        posture_data: None,
    };

    let established = server
        .legacy_mfa_start(request(), device_info())
        .await
        .expect("first start should succeed");
    let established_token = established.token;

    // A start carrying no device info must fail.
    assert!(
        server.legacy_mfa_start(request(), None).await.is_err(),
        "start without device info should be rejected"
    );

    // The established session is untouched, and no orphan row was left behind.
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &established_token)
            .await
            .unwrap()
            .is_some()
    );
    let rows = sqlx::query_scalar!(
        "SELECT count(*) FROM vpn_client_mfa_session WHERE location_id = $1 AND device_id = $2",
        location.id,
        device.id,
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, Some(1));
}

#[sqlx::test]
async fn test_finish_survives_server_restart(_: PgPoolOptions, options: PgConnectOptions) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    let secret = vec![1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    user.totp_secret = Some(secret.clone());
    user.totp_enabled = true;
    user.save(&pool).await.expect("failed to configure TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    // Start the login on one server instance.
    let (server_a, _event_rx, _gateway_rx) = make_server(pool.clone());
    let start = server_a
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect("start should succeed");
    let token = start.token;

    // A "restart" is a fresh server instance with a fresh in-memory waiter map over the
    // same database. The durable session must survive it.
    let (server_b, _event_rx, _gateway_rx) = make_server(pool.clone());

    let timestamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let code = totp_custom::<Sha1>(
        TOTP_CODE_VALIDITY_PERIOD,
        TOTP_CODE_DIGITS,
        &secret,
        timestamp,
    );

    let response = server_b
        .legacy_mfa_finish(
            ClientMfaFinishRequest {
                token: token.clone(),
                code: Some(code),
                auth_pub_key: None,
            },
            device_info(),
        )
        .await
        .expect("finish should succeed after restart");
    assert_ne!(response.preshared_key, "");
}

#[sqlx::test]
async fn test_auth_mfa_session_with_oidc_rejects_non_oidc_method(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    user.enable_totp(&pool)
        .await
        .expect("failed to enable TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, _event_rx, _gateway_rx) = make_server(pool.clone());
    let start = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect("start should succeed");
    let token = start.token;

    // Build a state that encodes the token and the session's step_attempt_id, as the
    // OIDC redirect does for the MFA flow.
    let session = VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
        .await
        .unwrap()
        .expect("expected an active session");
    let attempt_id = session
        .ephemeral_state
        .as_ref()
        .expect("expected an attempt in progress")
        .step_attempt_id
        .clone();
    let state = build_state(Some(format!("{token}.{attempt_id}")));
    let status = server
        .auth_mfa_session_with_oidc(
            ClientMfaOidcAuthenticateRequest {
                code: "dummy".to_owned(),
                state: state.secret().to_owned(),
                nonce: "dummy".to_owned(),
            },
            device_info(),
        )
        .await
        .expect_err("a non-OIDC session must be rejected");
    assert_eq!(status.status_code, Code::InvalidArgument as i32);
    assert_eq!(status.message, "invalid MFA method");

    // The mismatched session is deleted.
    assert!(
        VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test]
async fn test_auth_mfa_session_with_oidc_rejects_invalid_state_without_mutating_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool)
        .await
        .expect("failed to init settings");
    let location = create_mfa_location(&pool).await;
    create_and_assign_mfa_flow(&pool, location.id).await;
    let mut user = create_user(&pool).await;
    user.enable_totp(&pool)
        .await
        .expect("failed to enable TOTP");
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;

    let (server, _event_rx, _gateway_rx) = make_server(pool.clone());
    let start = server
        .legacy_mfa_start(
            ClientMfaStartRequest {
                location_id: location.id,
                pubkey: device.wireguard_pubkey.clone(),
                method: MfaMethod::Totp as i32,
                posture_data: None,
            },
            device_info(),
        )
        .await
        .expect("start should succeed");
    let token = start.token;

    let before = VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
        .await
        .expect("failed to find MFA session")
        .expect("expected an active MFA session");
    let before_attempt_id = before
        .ephemeral_state
        .as_ref()
        .expect("expected an attempt in progress")
        .step_attempt_id
        .clone();
    let before_step = before.current_step;

    // Valid OIDC state missing the required attempt ID.
    let state = build_state(Some(token.clone())).secret().to_owned();
    let status = server
        .auth_mfa_session_with_oidc(
            ClientMfaOidcAuthenticateRequest {
                code: "dummy".to_owned(),
                state,
                nonce: "dummy".to_owned(),
            },
            device_info(),
        )
        .await
        .expect_err("state without an attempt id must be rejected");
    assert_eq!(status.status_code, Code::InvalidArgument as i32);
    assert_eq!(status.message, "invalid state data");

    let malformed_status = server
        .auth_mfa_session_with_oidc(
            ClientMfaOidcAuthenticateRequest {
                code: "dummy".to_owned(),
                state: "not-base64".to_owned(),
                nonce: "dummy".to_owned(),
            },
            device_info(),
        )
        .await
        .expect_err("malformed state must be rejected");
    assert_eq!(malformed_status.status_code, Code::InvalidArgument as i32);
    assert_eq!(malformed_status.message, "invalid state data");

    let session = VpnClientMfaSession::<Id>::find_active_by_token(&pool, &token)
        .await
        .expect("failed to find MFA session")
        .expect("invalid state must not delete the session");
    let after_ephemeral = session
        .ephemeral_state
        .as_ref()
        .expect("expected an attempt in progress");
    assert_eq!(session.current_step, before_step);
    assert_eq!(after_ephemeral.step_attempt_id, before_attempt_id);
    assert!(!after_ephemeral.openid_auth_completed);
}

fn set_enterprise_license() {
    let license = License::new(
        "test".to_owned(),
        true,
        Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
        Some(LicenseLimits {
            users: 100,
            devices: 100,
            locations: 100,
            network_devices: Some(100),
        }),
        None,
        LicenseTier::Enterprise,
        SupportType::Basic,
        Vec::new(),
    );
    set_cached_license(Some(license));
    set_counts(Counts::new(1, 1, 1, 1));
}

fn passing_linux_posture_data() -> DevicePostureData {
    DevicePostureData {
        defguard_client_version: "1.6.0".to_owned(),
        os_type: "linux".to_owned(),
        disk_encryption: Some(BoolCheck {
            result: Some(bool_check::Result::Value(true)),
        }),
        ..Default::default()
    }
}

async fn save_linux_posture_policy(pool: &PgPool, location_id: Id) {
    save_posture_policy_with_identity_requirements(pool, location_id, OsType::Linux, false, false)
        .await;
}

async fn save_posture_policy_with_identity_requirements(
    pool: &PgPool,
    location_id: Id,
    os_type: OsType,
    attestation: bool,
    verification: bool,
) {
    let mobile = matches!(os_type, OsType::Ios | OsType::Android);
    let policy = DevicePosture {
        id: defguard_common::db::NoId,
        name: "client-mfa-test-posture".to_owned(),
        description: None,
        min_desktop_client_version: None,
        min_mobile_client_version: None,
        allow_prerelease_client: true,
        desktop_attestation: !mobile && attestation,
        desktop_verification: !mobile && verification,
        mobile_attestation: mobile && attestation,
        mobile_verification: mobile && verification,
    }
    .save(pool)
    .await
    .expect("failed to save posture policy");

    DevicePostureOsRule {
        id: defguard_common::db::NoId,
        posture_id: policy.id,
        os_type,
        min_os_version: None,
        disk_encryption_required: Some(true),
        antivirus_required: None,
        ad_domain_joined_required: None,
        windows_security_update_max_age: None,
        min_kernel_version: None,
        device_integrity_required: None,
        android_security_patch_level_max_age: None,
    }
    .save(pool)
    .await
    .expect("failed to save posture OS rule");

    DevicePostureLocation::set_for_location(
        &mut pool.acquire().await.expect("failed to acquire connection"),
        location_id,
        &[policy.id],
    )
    .await
    .expect("failed to assign posture policy to location");
}

struct PostureProofFixture {
    pool: PgPool,
    server: ClientMfaServer,
    gateway_rx: mpsc::UnboundedReceiver<GatewayCommand>,
    _event_rx: mpsc::UnboundedReceiver<BidiStreamEvent>,
    request: DevicePostureCheckRequest,
    device_id: Id,
}

async fn setup_posture_proof(options: PgConnectOptions, verification: bool) -> PostureProofFixture {
    setup_posture_proof_with_data(options, verification, passing_linux_posture_data()).await
}

async fn setup_posture_proof_with_data(
    options: PgConnectOptions,
    verification: bool,
    posture: DevicePostureData,
) -> PostureProofFixture {
    set_enterprise_license();
    let pool = setup_pool(options).await;
    initialize_current_settings(&pool).await.unwrap();
    let location = create_non_mfa_location(&pool).await;
    save_posture_policy_with_identity_requirements(
        &pool,
        location.id,
        OsType::parse(&posture.os_type).expect("test posture must name a supported OS"),
        true,
        verification,
    )
    .await;
    let user = create_user(&pool).await;
    let device = create_device(&pool, user.id).await;
    attach_device_to_location(&pool, location.id, device.id).await;
    let token = create_polling_token(&pool, device.id).await;
    let (server, _event_rx, gateway_rx) = make_server(pool.clone());

    let request = DevicePostureCheckRequest {
        location_id: location.id,
        pubkey: device.wireguard_pubkey.clone(),
        device_posture_data: Some(posture),
        token: Some(token),
        possession_challenge_solution: None,
    };
    PostureProofFixture {
        pool,
        server,
        gateway_rx,
        _event_rx,
        request,
        device_id: device.id,
    }
}

async fn enroll_posture_identity(pool: &PgPool, device_id: Id) -> PKey<Private> {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let key = PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap();
    DeviceIdentity {
        device_id,
        backend: DeviceIdentityBackend::Tpm,
        public_key_der: key.public_key_to_der().unwrap(),
        apple_sign_count: None,
        tpm_ek_public: Some(vec![1]),
        tpm_ek_certificate_chain_der: Some(vec![vec![1]]),
        apple_key_id: None,
    }
    .save_verified(
        &mut pool.acquire().await.unwrap(),
        DeviceAttestationStatus::Attested,
        now_utc(),
    )
    .await
    .unwrap();

    key
}

fn sign_posture_challenge(
    key: &PKey<Private>,
    device_id: Id,
    challenge: PossessionChallenge,
) -> PossessionChallengeSolution {
    let mut signer = OpenSslSigner::new(MessageDigest::sha256(), key).unwrap();
    signer.update(&challenge.data).unwrap();
    PossessionChallengeSolution {
        identity_id: device_id.to_string(),
        challenge_id: challenge.challenge_id,
        result: Some(possession_challenge_solution::Result::Signature(
            Signature {
                algorithm: SignatureAlgorithm::EcdsaSha256 as i32,
                signature: signer.sign_to_vec().unwrap(),
            },
        )),
    }
}

async fn request_posture_challenge(
    server: &ClientMfaServer,
    request: &DevicePostureCheckRequest,
) -> PossessionChallenge {
    let PostureCheckOutcome::ChallengeRequired { challenge } = server
        .handle_posture_check(request.clone(), device_info())
        .await
        .unwrap()
    else {
        panic!("expected a challenge instead of a VPN session")
    };
    challenge
}

#[sqlx::test]
async fn test_posture_connection_requires_a_fresh_proof_for_the_same_posture(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let PostureProofFixture {
        pool,
        server,
        mut gateway_rx,
        mut request,
        device_id,
        ..
    } = setup_posture_proof(options, false).await;
    assert!(matches!(
        server.handle_posture_check(request.clone(), device_info()).await.unwrap(),
        PostureCheckOutcome::Rejected { failed_checks }
            if failed_checks == ["device attestation is required"]
    ));
    assert!(matches!(
        gateway_rx.try_recv().expect("expected deauthorization after posture rejection"),
        GatewayCommand::VpnSessionDeauthorized(location_id, rejected_device)
            if location_id == request.location_id && rejected_device.id == device_id
    ));

    let key = enroll_posture_identity(&pool, device_id).await;
    let challenge = request_posture_challenge(&server, &request).await;
    assert!(gateway_rx.try_recv().is_err());
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(
            &pool,
            request.location_id,
            device_id
        )
        .await
        .unwrap()
        .is_empty()
    );

    request.possession_challenge_solution =
        Some(sign_posture_challenge(&key, device_id, challenge));
    let mut changed_posture = request.clone();
    changed_posture
        .device_posture_data
        .as_mut()
        .unwrap()
        .defguard_client_version = "10.0.0".into();
    assert!(matches!(
        server.handle_posture_check(changed_posture, device_info()).await,
        Err(status) if status.code() == Code::PermissionDenied
    ));
    assert!(gateway_rx.try_recv().is_err());
    assert!(matches!(
        server.handle_posture_check(request.clone(), device_info()).await.unwrap(),
        PostureCheckOutcome::Approved { preshared_key } if !preshared_key.is_empty()
    ));
    assert!(
        matches!(gateway_rx.try_recv().unwrap(), GatewayCommand::VpnSessionAuthorized(id, device, _) if id == request.location_id && device.wireguard_pubkey == request.pubkey)
    );
    assert!(matches!(
        server.handle_posture_check(request, device_info()).await,
        Err(status) if status.code() == Code::PermissionDenied
    ));
    assert!(gateway_rx.try_recv().is_err());
}

#[sqlx::test]
async fn test_posture_rejects_attested_device_without_required_ownership_verification(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let PostureProofFixture {
        pool,
        server,
        request,
        device_id,
        ..
    } = setup_posture_proof(options, true).await;
    enroll_posture_identity(&pool, device_id).await;

    assert!(matches!(
        server.handle_posture_check(request, device_info()).await.unwrap(),
        PostureCheckOutcome::Rejected { failed_checks }
            if failed_checks == ["device ownership verification is required"]
    ));
}

#[sqlx::test]
async fn test_posture_rejects_proof_signed_with_another_key(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let PostureProofFixture {
        pool,
        server,
        mut gateway_rx,
        mut request,
        device_id,
        ..
    } = setup_posture_proof(options, false).await;
    enroll_posture_identity(&pool, device_id).await;
    let challenge = request_posture_challenge(&server, &request).await;
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let wrong_key = PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap();
    request.possession_challenge_solution =
        Some(sign_posture_challenge(&wrong_key, device_id, challenge));
    let location_id = request.location_id;

    assert!(
        matches!(server.handle_posture_check(request, device_info()).await,
        Err(status) if status.code() == Code::PermissionDenied)
    );
    assert!(gateway_rx.try_recv().is_err());
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location_id, device_id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test]
async fn test_posture_can_reuse_proof_after_session_write_rolls_back(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let PostureProofFixture {
        pool,
        server,
        mut gateway_rx,
        mut request,
        device_id,
        ..
    } = setup_posture_proof(options, false).await;
    let key = enroll_posture_identity(&pool, device_id).await;
    let challenge = request_posture_challenge(&server, &request).await;
    request.possession_challenge_solution =
        Some(sign_posture_challenge(&key, device_id, challenge));

    // Force the insert to fail after proof verification. The retry uses the exact same proof.
    sqlx::query("ALTER TABLE vpn_client_session ADD CONSTRAINT reject_session_write CHECK (false) NOT VALID")
        .execute(&pool).await.unwrap();
    assert!(
        matches!(server.handle_posture_check(request.clone(), device_info()).await,
        Err(status) if status.code() == Code::Internal)
    );
    assert!(gateway_rx.try_recv().is_err());
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(
            &pool,
            request.location_id,
            device_id
        )
        .await
        .unwrap()
        .is_empty()
    );

    sqlx::query("ALTER TABLE vpn_client_session DROP CONSTRAINT reject_session_write")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        matches!(server.handle_posture_check(request, device_info()).await.unwrap(),
        PostureCheckOutcome::Approved { preshared_key } if !preshared_key.is_empty())
    );
}

#[sqlx::test]
async fn test_mfa_start_requires_proof_before_replacing_a_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, mut event_rx) = setup_mfa_flow_server(options).await;
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .unwrap()
        .unwrap();
    let mut request = MfaFlowStartRequest {
        location_id,
        pubkey,
        posture_data: Some(passing_linux_posture_data()),
        selected_methods: vec![MfaMethod::Totp as i32],
        possession_challenge_solution: None,
    };
    let previous = server
        .mfa_flow_start(request.clone(), device_info())
        .await
        .unwrap();
    let Some(mfa_flow_start_response::Outcome::Accepted(previous)) = previous.outcome else {
        panic!("expected a session before attaching the policy");
    };
    save_posture_policy_with_identity_requirements(&pool, location_id, OsType::Linux, true, false)
        .await;
    assert!(matches!(
        server.mfa_flow_start(request.clone(), device_info()).await,
        Err(MfaStartRejection::PostureFailed { failed_checks })
            if failed_checks == ["device attestation is required"]
    ));
    let key = enroll_posture_identity(&pool, device.id).await;
    let mut transaction = pool.begin().await.unwrap();
    let (flow, _) = MfaFlow::create(
        &mut transaction,
        "Two-step posture MFA".into(),
        vec![
            vec![VpnClientMfaMethod::Totp],
            vec![VpnClientMfaMethod::MobileApprove],
        ],
    )
    .await
    .unwrap();
    MfaFlow::assign_to_location(
        &mut transaction,
        location_id,
        &[LocationMfaFlowAssignment {
            flow_id: flow.id,
            is_default: true,
            group_ids: Vec::new(),
        }],
    )
    .await
    .unwrap();
    transaction.commit().await.unwrap();
    request
        .selected_methods
        .push(MfaMethod::MobileApprove as i32);

    let response = server
        .mfa_flow_start(request.clone(), device_info())
        .await
        .unwrap();
    let Some(mfa_flow_start_response::Outcome::PossessionChallenge(challenge)) = response.outcome
    else {
        panic!("expected a proof request before starting MFA");
    };
    assert!(
        VpnClientMfaSession::find_active_by_token(&pool, &previous.token)
            .await
            .unwrap()
            .is_some()
    );

    request.possession_challenge_solution =
        Some(sign_posture_challenge(&key, device.id, challenge));
    let mut changed_methods = request.clone();
    changed_methods.selected_methods.reverse();
    let mut changed_posture = request.clone();
    changed_posture
        .posture_data
        .as_mut()
        .unwrap()
        .defguard_client_version = "10.0.0".into();
    for changed in [changed_methods, changed_posture] {
        assert!(
            matches!(server.mfa_flow_start(changed, device_info()).await,
            Err(MfaStartRejection::Status(status)) if status.code() == Code::PermissionDenied)
        );
    }
    assert!(
        VpnClientMfaSession::find_active_by_token(&pool, &previous.token)
            .await
            .unwrap()
            .is_some()
    );

    let response = server
        .mfa_flow_start(request.clone(), device_info())
        .await
        .unwrap();
    let Some(mfa_flow_start_response::Outcome::Accepted(accepted)) = response.outcome else {
        panic!("expected MFA to start after proof verification");
    };
    assert!(accepted.first_step.is_some());
    let mut superseded = 0;
    while let Ok(event) = event_rx.try_recv() {
        if let BidiStreamEventType::DesktopClientMfa(event) = event.event
            && let DesktopClientMfaEvent::MfaLoginSuperseded {
                device: superseded_device,
                location: superseded_location,
            } = *event
        {
            assert_eq!(superseded_device.id, device.id);
            assert_eq!(superseded_location.id, location_id);
            superseded += 1;
        }
    }
    assert_eq!(superseded, 1);
    assert!(
        VpnClientMfaSession::find_active_by_token(&pool, &previous.token)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        VpnClientSession::get_all_active_device_sessions_in_location(&pool, location_id, device.id)
            .await
            .unwrap()
            .is_empty()
    );

    assert!(
        matches!(server.mfa_flow_start(request, device_info()).await,
        Err(MfaStartRejection::Status(status)) if status.code() == Code::PermissionDenied)
    );
    assert!(
        VpnClientMfaSession::find_active_by_token(&pool, &accepted.token)
            .await
            .unwrap()
            .is_some()
    );
}

#[sqlx::test]
async fn test_legacy_mfa_start_rejects_a_location_requiring_proof(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .unwrap()
        .unwrap();
    save_posture_policy_with_identity_requirements(&pool, location_id, OsType::Linux, true, false)
        .await;
    enroll_posture_identity(&pool, device.id).await;

    assert!(matches!(server.legacy_mfa_start(ClientMfaStartRequest {
        location_id, pubkey, method: MfaMethod::Totp as i32,
        posture_data: Some(passing_linux_posture_data()),
    }, device_info()).await, Err(MfaStartRejection::PostureFailed { failed_checks })
        if failed_checks == ["device identity proof requires multi-step MFA"]));
}

#[sqlx::test]
async fn test_mfa_start_consumes_proof_even_when_session_write_fails(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .unwrap()
        .unwrap();
    save_posture_policy_with_identity_requirements(&pool, location_id, OsType::Linux, true, false)
        .await;
    let key = enroll_posture_identity(&pool, device.id).await;
    let mut request = MfaFlowStartRequest {
        location_id,
        pubkey,
        posture_data: Some(passing_linux_posture_data()),
        selected_methods: vec![MfaMethod::Totp as i32],
        possession_challenge_solution: None,
    };
    let response = server
        .mfa_flow_start(request.clone(), device_info())
        .await
        .unwrap();
    let Some(mfa_flow_start_response::Outcome::PossessionChallenge(challenge)) = response.outcome
    else {
        panic!("expected a challenge before starting MFA");
    };
    request.possession_challenge_solution =
        Some(sign_posture_challenge(&key, device.id, challenge));

    // Fail the session insert after proof consumption has committed.
    sqlx::query("ALTER TABLE vpn_client_mfa_session ADD CONSTRAINT reject_mfa_session_write CHECK (false) NOT VALID")
        .execute(&pool).await.unwrap();
    assert!(
        matches!(server.mfa_flow_start(request.clone(), device_info()).await,
        Err(MfaStartRejection::Status(status)) if status.code() == Code::Internal)
    );
    sqlx::query("ALTER TABLE vpn_client_mfa_session DROP CONSTRAINT reject_mfa_session_write")
        .execute(&pool)
        .await
        .unwrap();

    assert!(
        matches!(server.mfa_flow_start(request, device_info()).await,
        Err(MfaStartRejection::Status(status)) if status.code() == Code::PermissionDenied)
    );
}
