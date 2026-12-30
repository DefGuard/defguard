use defguard_common::{
    db::{
        Id,
        models::{
            Device, DeviceState, DeviceVerificationStatus,
            device_client_info::{DeviceClientInfo, OsType},
            group::Group,
            polling_token::PollingToken,
        },
    },
    testing::fixtures::create_user,
};
use defguard_core::{
    device_access::join_device_to_all_networks,
    enterprise::{
        db::models::{
            enterprise_settings::ClientTrafficPolicy,
            group_client_traffic_policy::GroupClientTrafficPolicy,
        },
        license::{
            LicenseTier,
            test_support::{clear_test_license, set_test_license},
        },
    },
    grpc::utils::build_device_config_response,
};
use defguard_proto::{
    client_types,
    enterprise::attestation::{
        PossessionChallengeSolution, Signature, SignatureAlgorithm, possession_challenge_solution,
    },
    proxy::{CoreRequest, DeviceInfo, core_request, core_response},
};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

use super::support::{
    assert_error_response, complete_proxy_handshake, create_device_for_user, create_network,
    create_network_device, create_polling_token, create_user_with_device, make_client_device_info,
};
use crate::tests::common::HandlerTestContext;

async fn poll_with_device_info(
    context: &mut HandlerTestContext,
    token: &str,
    device_info: Option<DeviceInfo>,
) {
    context.mock_proxy().send_request(CoreRequest {
        id: 30,
        device_info,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token.to_owned(),
                possession_challenge_solution: None,
            },
        )),
    });
    let response = context.mock_proxy_mut().recv_outbound().await;
    assert!(
        matches!(
            response.payload,
            Some(core_response::Payload::InstanceInfo(_))
        ),
        "poll should return InstanceInfo"
    );
}

async fn stored_client_info(pool: &PgPool, device_id: Id) -> Option<DeviceClientInfo> {
    DeviceClientInfo::find_by_device_id(pool, device_id)
        .await
        .expect("failed to read stored client info")
}

async fn poll_client_traffic_policy(context: &mut HandlerTestContext, token: &str) -> i32 {
    context.mock_proxy().send_request(CoreRequest {
        id: 20,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token.to_owned(),
                possession_challenge_solution: None,
            },
        )),
    });

    let response = context.mock_proxy_mut().recv_outbound().await;
    match response.payload {
        Some(core_response::Payload::InstanceInfo(info)) => info
            .device_config
            .and_then(|config| config.instance)
            .and_then(|instance| instance.client_traffic_policy)
            .expect("InstanceInfo should contain a client traffic policy"),
        other => panic!(
            "expected InstanceInfo response, got: {:?}",
            other.as_ref().map(std::mem::discriminant)
        ),
    }
}

async fn poll_instance_info(
    context: &mut HandlerTestContext,
    token: &str,
) -> client_types::InstanceInfo {
    context.mock_proxy().send_request(CoreRequest {
        id: 40,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token.to_owned(),
                possession_challenge_solution: None,
            },
        )),
    });

    let response = context.mock_proxy_mut().recv_outbound().await;
    match response.payload {
        Some(core_response::Payload::InstanceInfo(info)) => info
            .device_config
            .and_then(|config| config.instance)
            .expect("InstanceInfo should contain instance info"),
        other => panic!(
            "expected InstanceInfo response, got: {:?}",
            other.as_ref().map(std::mem::discriminant)
        ),
    }
}

async fn set_global_client_traffic_policy(pool: &PgPool, policy: &str) {
    sqlx::query(
        "UPDATE \"enterprisesettings\" SET client_traffic_policy = $1::client_traffic_policy WHERE id = 1",
    )
    .bind(policy)
    .execute(pool)
    .await
    .expect("failed to update global client traffic policy");
}

#[sqlx::test]
async fn test_client_traffic_policy_is_resolved_for_instance_info(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    set_test_license(LicenseTier::Business);

    let _network = create_network(&context.pool).await;
    let (user, device) = create_user_with_device(&context.pool).await;
    let token = create_polling_token(&context.pool, device.id).await;
    let force_group = Group::new("force-policy")
        .save(&context.pool)
        .await
        .unwrap();
    let disable_group = Group::new("disable-policy")
        .save(&context.pool)
        .await
        .unwrap();

    set_global_client_traffic_policy(&context.pool, "disable_all_traffic").await;
    assert_eq!(
        poll_client_traffic_policy(&mut context, &token).await,
        client_types::ClientTrafficPolicy::DisableAllTraffic as i32
    );

    user.add_to_group(&context.pool, &force_group)
        .await
        .unwrap();
    GroupClientTrafficPolicy::upsert(
        &context.pool,
        force_group.id,
        ClientTrafficPolicy::ForceAllTraffic,
    )
    .await
    .unwrap();
    assert_eq!(
        poll_client_traffic_policy(&mut context, &token).await,
        client_types::ClientTrafficPolicy::ForceAllTraffic as i32
    );

    GroupClientTrafficPolicy::upsert(&context.pool, force_group.id, ClientTrafficPolicy::None)
        .await
        .unwrap();
    assert_eq!(
        poll_client_traffic_policy(&mut context, &token).await,
        client_types::ClientTrafficPolicy::None as i32
    );

    user.add_to_group(&context.pool, &disable_group)
        .await
        .unwrap();
    GroupClientTrafficPolicy::upsert(
        &context.pool,
        disable_group.id,
        ClientTrafficPolicy::DisableAllTraffic,
    )
    .await
    .unwrap();
    assert_eq!(
        poll_client_traffic_policy(&mut context, &token).await,
        client_types::ClientTrafficPolicy::DisableAllTraffic as i32
    );

    clear_test_license();
    let response = build_device_config_response(&context.pool, device, None, None)
        .await
        .expect("failed to build device config without a license");
    assert_eq!(
        response
            .instance
            .expect("device config should contain instance info")
            .client_traffic_policy,
        Some(client_types::ClientTrafficPolicy::None as i32)
    );

    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_returns_updated_device_config(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;

    // Polling requires a Business (or Enterprise) license.
    set_test_license(LicenseTier::Business);

    let _network = create_network(&context.pool).await;
    let (mut user, device) = create_user_with_device(&context.pool).await;
    user.totp_enabled = true;
    user.save(&context.pool)
        .await
        .expect("failed to enable TOTP for test user");
    let token_str = create_polling_token(&context.pool, device.id).await;

    context.mock_proxy().send_request(CoreRequest {
        id: 10,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token_str.clone(),
                possession_challenge_solution: None,
            },
        )),
    });

    let response = context.mock_proxy_mut().recv_outbound().await;
    match &response.payload {
        Some(core_response::Payload::InstanceInfo(info)) => {
            let device_config = info
                .device_config
                .as_ref()
                .expect("InstanceInfoResponse should contain a DeviceConfigResponse");
            let instance = device_config
                .instance
                .as_ref()
                .expect("DeviceConfigResponse should contain instance info");
            assert_eq!(
                instance
                    .mfa_user_state
                    .as_ref()
                    .expect("InstanceInfo should contain MFA user state")
                    .configured_methods,
                vec![client_types::MfaMethod::Totp as i32]
            );
            assert!(
                instance.mfa_capabilities.is_some(),
                "InstanceInfo should contain MFA capabilities"
            );
        }
        other => panic!(
            "expected InstanceInfo response, got: {:?}",
            other.as_ref().map(std::mem::discriminant)
        ),
    }

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

async fn poll_network_device_preshared_key(
    context: &mut HandlerTestContext,
    token: &str,
) -> Option<String> {
    context.mock_proxy().send_request(CoreRequest {
        id: 11,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token.to_owned(),
                possession_challenge_solution: None,
            },
        )),
    });
    let response = context.mock_proxy_mut().recv_outbound().await;
    let Some(core_response::Payload::InstanceInfo(info)) = response.payload else {
        panic!("expected InstanceInfo response");
    };
    let mut configs = info
        .device_config
        .expect("InstanceInfoResponse should contain a DeviceConfigResponse")
        .configs;
    assert_eq!(configs.len(), 1);
    configs.remove(0).preshared_key
}

#[sqlx::test]
async fn test_polling_returns_network_device_preshared_key(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    const PRESHARED_KEY: &str = "oZFW7IISUedr8RLjI1On2ZoEg4RkCppwGu4BILPwj9Q=";

    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    set_test_license(LicenseTier::Business);

    let network = create_network(&context.pool).await;
    let user = create_user(&context.pool).await;
    let device = create_network_device(
        &context.pool,
        user.id,
        &network,
        "AA0aJzRBTltodYKPnKm2w9Dd6vcEER4rOEVSX2x5hpM=",
        true,
        Some(PRESHARED_KEY),
    )
    .await;
    let token = create_polling_token(&context.pool, device.id).await;

    assert_eq!(
        poll_network_device_preshared_key(&mut context, &token)
            .await
            .as_deref(),
        Some(PRESHARED_KEY)
    );

    device
        .set_preshared_key(&context.pool, None)
        .await
        .expect("failed to remove preshared key");
    assert_eq!(
        poll_network_device_preshared_key(&mut context, &token).await,
        None
    );

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_stores_reported_client_info(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    set_test_license(LicenseTier::Business);
    let (_user, device) = create_user_with_device(&context.pool).await;
    let token = create_polling_token(&context.pool, device.id).await;

    let mut platform = client_types::ClientPlatformInfo {
        os_family: "android".to_owned(),
        os_type: "Android".to_owned(),
        version: "15".to_owned(),
        ..Default::default()
    };
    poll_with_device_info(
        &mut context,
        &token,
        Some(make_client_device_info("2.3.0", &platform)),
    )
    .await;
    let stored = stored_client_info(&context.pool, device.id)
        .await
        .expect("client info should be stored");
    let mut expected = DeviceClientInfo {
        device_id: device.id,
        client_version: Some("2.3.0".to_owned()),
        os_type: OsType::Android,
        os_version: "15".to_owned(),
        os_edition: None,
        updated_at: stored.updated_at,
    };
    assert_eq!(stored, expected);

    platform.version = "16".to_owned();
    poll_with_device_info(
        &mut context,
        &token,
        Some(make_client_device_info("2.3.0", &platform)),
    )
    .await;
    let stored = stored_client_info(&context.pool, device.id)
        .await
        .expect("client info should be stored");
    assert!(stored.updated_at > expected.updated_at);
    expected.os_version = "16".to_owned();
    expected.updated_at = stored.updated_at;
    assert_eq!(stored, expected);

    poll_with_device_info(&mut context, &token, None).await;
    let unknown_os = client_types::ClientPlatformInfo {
        os_family: "unix".to_owned(),
        os_type: "freebsd".to_owned(),
        version: "14.1.0".to_owned(),
        ..Default::default()
    };
    poll_with_device_info(
        &mut context,
        &token,
        Some(make_client_device_info("2.3.0", &unknown_os)),
    )
    .await;
    assert_eq!(
        stored_client_info(&context.pool, device.id).await.as_ref(),
        Some(&expected)
    );

    let pre_2_1_desktop = client_types::ClientPlatformInfo {
        os_family: "linux".to_owned(),
        os_type: "Ubuntu".to_owned(),
        version: "24.4.0".to_owned(),
        codename: Some("noble".to_owned()),
        ..Default::default()
    };
    poll_with_device_info(
        &mut context,
        &token,
        Some(make_client_device_info("2.0.6", &pre_2_1_desktop)),
    )
    .await;
    let stored = stored_client_info(&context.pool, device.id)
        .await
        .expect("client info should be stored");
    assert_eq!(
        stored,
        DeviceClientInfo {
            device_id: device.id,
            client_version: Some("2.0.6".to_owned()),
            os_type: OsType::Linux,
            os_version: "24.4.0".to_owned(),
            os_edition: None,
            updated_at: stored.updated_at,
        }
    );

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_requires_business_license(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;

    // Explicitly clear any license - polling should be refused.
    clear_test_license();

    let (_user, device) = create_user_with_device(&context.pool).await;
    let token_str = create_polling_token(&context.pool, device.id).await;

    context.mock_proxy().send_request(CoreRequest {
        id: 11,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token_str,
                possession_challenge_solution: None,
            },
        )),
    });

    let response = context.mock_proxy_mut().recv_outbound().await;
    let code = assert_error_response(&response);
    assert_eq!(
        code,
        tonic::Code::FailedPrecondition,
        "polling without a business license should return FailedPrecondition"
    );

    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_invalid_token_returns_error(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;

    set_test_license(LicenseTier::Business);

    context.mock_proxy().send_request(CoreRequest {
        id: 12,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: "this-token-does-not-exist-00000000".to_owned(),
                possession_challenge_solution: None,
            },
        )),
    });

    let response = context.mock_proxy_mut().recv_outbound().await;
    let code = assert_error_response(&response);
    assert_eq!(
        code,
        tonic::Code::PermissionDenied,
        "invalid polling token should return PermissionDenied"
    );

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_inactive_user_returns_error(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;

    set_test_license(LicenseTier::Business);

    // Create an inactive user.
    let mut user = create_user(&context.pool).await;
    user.is_active = false;
    user.save(&context.pool)
        .await
        .expect("failed to deactivate test user");

    let device = create_device_for_user(&context.pool, user.id).await;
    let token_str = create_polling_token(&context.pool, device.id).await;

    context.mock_proxy().send_request(CoreRequest {
        id: 13,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token_str,
                possession_challenge_solution: None,
            },
        )),
    });

    let response = context.mock_proxy_mut().recv_outbound().await;
    let code = assert_error_response(&response);
    assert_eq!(
        code,
        tonic::Code::PermissionDenied,
        "polling for inactive user should return PermissionDenied"
    );

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_reflects_network_changes(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;

    set_test_license(LicenseTier::Business);

    let _network = create_network(&context.pool).await;
    let (user, device) = create_user_with_device(&context.pool).await;
    let token_str = create_polling_token(&context.pool, device.id).await;

    // First poll.
    context.mock_proxy().send_request(CoreRequest {
        id: 14,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token_str.clone(),
                possession_challenge_solution: None,
            },
        )),
    });
    let first_response = context.mock_proxy_mut().recv_outbound().await;
    let first_info = match &first_response.payload {
        Some(core_response::Payload::InstanceInfo(info)) => info.clone(),
        _ => panic!("expected InstanceInfo on first poll"),
    };

    // Add a second network to expand the set of configs the device should see.
    let _network2 = create_network(&context.pool).await;
    // Re-run add_to_all_networks so the device gets a WireguardNetworkDevice
    // row for the newly created network (required for config-building).
    let mut conn = context.pool.acquire().await.expect("acquire connection");
    join_device_to_all_networks(&mut conn, &device, &user)
        .await
        .expect("add device to all networks");

    // Second poll with the same token.
    context.mock_proxy().send_request(CoreRequest {
        id: 15,
        device_info: None,
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token_str.clone(),
                possession_challenge_solution: None,
            },
        )),
    });
    let second_response = context.mock_proxy_mut().recv_outbound().await;
    let second_info = match &second_response.payload {
        Some(core_response::Payload::InstanceInfo(info)) => info.clone(),
        _ => panic!("expected InstanceInfo on second poll"),
    };

    // The second response should contain more network configs than the first.
    let first_cfg_count = first_info
        .device_config
        .as_ref()
        .map_or(0, |c| c.configs.len());
    let second_cfg_count = second_info
        .device_config
        .as_ref()
        .map_or(0, |c| c.configs.len());

    assert!(
        second_cfg_count > first_cfg_count,
        "second poll should reflect the new network; got first={first_cfg_count}, second={second_cfg_count}"
    );

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_reports_device_status(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    set_test_license(LicenseTier::Business);

    let _network = create_network(&context.pool).await;
    let (_user, mut device) = create_user_with_device(&context.pool).await;
    let token = create_polling_token(&context.pool, device.id).await;

    assert_eq!(
        poll_instance_info(&mut context, &token).await.device_status,
        Some(client_types::DeviceStatus::Unverified as i32)
    );

    device.verification = DeviceVerificationStatus::Pending;
    device.save(&context.pool).await.unwrap();
    assert_eq!(
        poll_instance_info(&mut context, &token).await.device_status,
        Some(client_types::DeviceStatus::Unverified as i32)
    );

    device.verification = DeviceVerificationStatus::Verified;
    device.save(&context.pool).await.unwrap();
    assert_eq!(
        poll_instance_info(&mut context, &token).await.device_status,
        Some(client_types::DeviceStatus::Verified as i32)
    );

    device.state = DeviceState::Blocked;
    device.save(&context.pool).await.unwrap();
    assert_eq!(
        poll_instance_info(&mut context, &token).await.device_status,
        Some(client_types::DeviceStatus::Blocked as i32)
    );

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_reports_license_info(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    let (_user, device) = create_user_with_device(&context.pool).await;
    let token = create_polling_token(&context.pool, device.id).await;

    set_test_license(LicenseTier::Business);
    let license_info = poll_instance_info(&mut context, &token)
        .await
        .license_info
        .expect("InstanceInfo should contain license info");
    assert_eq!(license_info.tier(), client_types::LicenseTier::Business);
    assert_eq!(license_info.features, [] as [i32; 0]);

    set_test_license(LicenseTier::Enterprise);
    let license_info = poll_instance_info(&mut context, &token)
        .await
        .license_info
        .expect("InstanceInfo should contain license info");
    assert_eq!(license_info.tier(), client_types::LicenseTier::Enterprise);
    assert!(
        license_info
            .features()
            .any(|feature| feature == client_types::LicenseFeature::DevicePosture)
    );

    clear_test_license();
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_polling_possession_stub_withholds_config_and_client_info(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    set_test_license(LicenseTier::Business);
    create_network(&context.pool).await;
    let (_, device) = create_user_with_device(&context.pool).await;
    let token = create_polling_token(&context.pool, device.id).await;
    let platform = client_types::ClientPlatformInfo {
        os_family: "linux".into(),
        os_type: "linux".into(),
        version: "6.12".into(),
        ..Default::default()
    };
    let device_info = make_client_device_info("2.3.0", &platform);
    context.mock_proxy().send_request(CoreRequest {
        id: 1,
        device_info: Some(device_info.clone()),
        payload: Some(core_request::Payload::InstanceInfo(
            client_types::InstanceInfoRequest {
                token: token.clone(),
                possession_challenge_solution: Some(PossessionChallengeSolution {
                    identity_id: "unverified-identity".into(),
                    challenge_id: "unverified-challenge".into(),
                    result: Some(possession_challenge_solution::Result::Signature(
                        Signature {
                            algorithm: SignatureAlgorithm::EcdsaSha256.into(),
                            signature: vec![0x30, 0],
                        },
                    )),
                }),
            },
        )),
    });
    let response = context.mock_proxy_mut().recv_outbound().await;
    assert_eq!(response.id, 1);
    assert_eq!(assert_error_response(&response), tonic::Code::Unimplemented);
    assert!(stored_client_info(&context.pool, device.id).await.is_none());
    assert_eq!(
        Device::find_by_id(&context.pool, device.id).await.unwrap(),
        Some(device.clone()),
    );
    assert!(
        PollingToken::find(&context.pool, &token)
            .await
            .unwrap()
            .is_some()
    );

    poll_with_device_info(&mut context, &token, Some(device_info)).await;
    assert!(stored_client_info(&context.pool, device.id).await.is_some());
    clear_test_license();
    context.finish().await.expect_server_finished().await;
}
