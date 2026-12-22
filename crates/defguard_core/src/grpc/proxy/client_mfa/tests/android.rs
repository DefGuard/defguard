use defguard_common::{
    datetime::now_utc,
    db::{Id, models::device_identity::DeviceAttestationStatus},
};
use openssl::{
    ec::{EcGroup, EcKey},
    nid::Nid,
    pkey::{PKey, Private},
};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tonic::Code;

use super::{
    Device, DevicePostureData, GatewayCommand, MfaFlowStartRequest, MfaMethod, MfaStartRejection,
    OsType, PostureCheckOutcome, PostureProofFixture, device_info, mfa_flow_start_response,
    passing_linux_posture_data, request_posture_challenge,
    save_posture_policy_with_identity_requirements, setup_mfa_flow_server,
    setup_posture_proof_with_data, sign_posture_challenge,
};
use crate::enterprise::db::models::device_identity::{DeviceIdentity, DeviceIdentityBackend};

fn android_posture() -> DevicePostureData {
    DevicePostureData {
        os_type: "android".into(),
        ..passing_linux_posture_data()
    }
}

fn signing_key() -> PKey<Private> {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
}

async fn register_android_identity(pool: &PgPool, device_id: Id) -> PKey<Private> {
    let key = signing_key();
    DeviceIdentity {
        device_id,
        backend: DeviceIdentityBackend::AndroidKeystore,
        public_key_der: key.public_key_to_der().unwrap(),
        apple_sign_count: None,
        tpm_ek_public: None,
        tpm_ek_certificate_chain_der: None,
        android_attestation: None,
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

#[sqlx::test]
async fn test_android_posture_authorizes_only_a_fresh_proof_with_the_registered_key(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let PostureProofFixture {
        pool,
        server,
        mut gateway_rx,
        _event_rx,
        mut request,
        device_id,
    } = setup_posture_proof_with_data(options, false, android_posture()).await;
    let key = register_android_identity(&pool, device_id).await;
    let challenge = request_posture_challenge(&server, &request).await;
    assert!(gateway_rx.try_recv().is_err());

    request.possession_challenge_solution = Some(sign_posture_challenge(
        &signing_key(),
        device_id,
        challenge.clone(),
    ));
    assert!(matches!(
        server.handle_posture_check(request.clone(), device_info()).await,
        Err(status) if status.code() == Code::PermissionDenied
    ));
    assert!(gateway_rx.try_recv().is_err());

    request.possession_challenge_solution =
        Some(sign_posture_challenge(&key, device_id, challenge));
    assert!(matches!(
        server.handle_posture_check(request.clone(), device_info()).await.unwrap(),
        PostureCheckOutcome::Approved { preshared_key } if !preshared_key.is_empty()
    ));
    assert!(matches!(
        gateway_rx.try_recv().unwrap(),
        GatewayCommand::VpnSessionAuthorized(location_id, device, _)
            if location_id == request.location_id && device.id == device_id
    ));
    assert!(matches!(
        server.handle_posture_check(request, device_info()).await,
        Err(status) if status.code() == Code::PermissionDenied
    ));
    assert!(gateway_rx.try_recv().is_err());
}

#[sqlx::test]
async fn test_android_mfa_start_accepts_a_proof_from_the_registered_key_only_once(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let (server, pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .unwrap()
        .unwrap();
    save_posture_policy_with_identity_requirements(
        &pool,
        location_id,
        OsType::Android,
        true,
        false,
    )
    .await;
    let key = register_android_identity(&pool, device.id).await;
    let mut request = MfaFlowStartRequest {
        location_id,
        pubkey,
        posture_data: Some(android_posture()),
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

    request.possession_challenge_solution = Some(sign_posture_challenge(
        &signing_key(),
        device.id,
        challenge.clone(),
    ));
    assert!(matches!(
        server.mfa_flow_start(request.clone(), device_info()).await,
        Err(MfaStartRejection::Status(status)) if status.code() == Code::PermissionDenied
    ));

    request.possession_challenge_solution =
        Some(sign_posture_challenge(&key, device.id, challenge));
    let response = server
        .mfa_flow_start(request.clone(), device_info())
        .await
        .unwrap();
    assert!(matches!(
        response.outcome,
        Some(mfa_flow_start_response::Outcome::Accepted(accepted))
            if !accepted.token.is_empty() && accepted.first_step.is_some()
    ));
    assert!(matches!(
        server.mfa_flow_start(request, device_info()).await,
        Err(MfaStartRejection::Status(status)) if status.code() == Code::PermissionDenied
    ));
}
