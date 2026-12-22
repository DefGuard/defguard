use defguard_common::{
    datetime::now_utc,
    db::{Id, models::device_identity::DeviceAttestationStatus},
};
use defguard_proto::enterprise::attestation::{
    AppleAssertion, PossessionChallengeSolution, possession_challenge_solution::Result as Proof,
};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tonic::Code;

use super::{
    Device, DevicePostureData, MfaFlowStartRequest, MfaMethod, MfaStartRejection, OsType,
    PostureCheckOutcome, PostureProofFixture, device_info, mfa_flow_start_response,
    request_posture_challenge, save_posture_policy_with_identity_requirements,
    setup_mfa_flow_server, setup_posture_proof,
};
use crate::enterprise::{
    db::models::device_identity::{DeviceIdentity, DeviceIdentityBackend},
    device_identity::AppleEvidence,
};

async fn save_app_attest_identity(pool: &PgPool, device_id: Id) -> AppleEvidence {
    let evidence = AppleEvidence::new();
    DeviceIdentity {
        device_id,
        backend: DeviceIdentityBackend::AppleAppAttest,
        public_key_der: evidence.public_key_der.clone(),
        apple_sign_count: Some(0),
        tpm_ek_public: None,
        tpm_ek_certificate_chain_der: None,
        android_attestation: None,
        apple_key_id: Some(evidence.key_id.clone()),
    }
    .save_verified(
        &mut pool.acquire().await.unwrap(),
        DeviceAttestationStatus::Attested,
        now_utc(),
    )
    .await
    .unwrap();
    evidence
}

/// A failed session write must roll back both the challenge consumption and the App Attest
/// counter, so the client can retry with the same assertion.
#[sqlx::test]
async fn test_app_attest_posture_can_reuse_proof_after_session_write_rolls_back(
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
    let evidence = save_app_attest_identity(&pool, device_id).await;
    let counter = async || {
        DeviceIdentity::find_by_device_id(&pool, device_id)
            .await
            .unwrap()
            .unwrap()
            .apple_sign_count
    };
    let challenge = request_posture_challenge(&server, &request).await;
    request.possession_challenge_solution = Some(PossessionChallengeSolution {
        identity_id: device_id.to_string(),
        result: Some(Proof::AppleAppAttest(AppleAssertion {
            assertion_object: evidence.assert(&challenge.data, 1, |_| {}),
        })),
        challenge_id: challenge.challenge_id,
    });

    sqlx::query(
        "ALTER TABLE vpn_client_session ADD CONSTRAINT reject_session_write CHECK (false) NOT VALID",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(matches!(
        server.handle_posture_check(request.clone(), device_info()).await,
        Err(status) if status.code() == Code::Internal
    ));
    assert!(gateway_rx.try_recv().is_err());
    assert_eq!(counter().await, Some(0));

    sqlx::query("ALTER TABLE vpn_client_session DROP CONSTRAINT reject_session_write")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        server.handle_posture_check(request, device_info()).await.unwrap(),
        PostureCheckOutcome::Approved { preshared_key } if !preshared_key.is_empty()
    ));
    assert_eq!(counter().await, Some(1));
}

#[sqlx::test]
async fn test_app_attest_mfa_start_accepts_proof_once(_: PgPoolOptions, options: PgConnectOptions) {
    let (server, pool, location_id, pubkey, _event_rx) = setup_mfa_flow_server(options).await;
    let device = Device::find_by_pubkey(&pool, &pubkey)
        .await
        .unwrap()
        .unwrap();
    save_posture_policy_with_identity_requirements(&pool, location_id, OsType::Macos, true, false)
        .await;
    let evidence = save_app_attest_identity(&pool, device.id).await;
    let mut request = MfaFlowStartRequest {
        location_id,
        pubkey,
        posture_data: Some(DevicePostureData {
            os_type: "macos".into(),
            ..super::passing_linux_posture_data()
        }),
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
    request.possession_challenge_solution = Some(PossessionChallengeSolution {
        identity_id: device.id.to_string(),
        result: Some(Proof::AppleAppAttest(AppleAssertion {
            assertion_object: evidence.assert(&challenge.data, 1, |_| {}),
        })),
        challenge_id: challenge.challenge_id,
    });
    let response = server
        .mfa_flow_start(request.clone(), device_info())
        .await
        .unwrap();
    assert!(
        matches!(response.outcome, Some(mfa_flow_start_response::Outcome::Accepted(accepted))
        if !accepted.token.is_empty() && accepted.first_step.is_some())
    );
    let identity = DeviceIdentity::find_by_device_id(&pool, device.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(identity.apple_sign_count, Some(1));
    assert!(
        matches!(server.mfa_flow_start(request, device_info()).await,
        Err(MfaStartRejection::Status(status)) if status.code() == Code::PermissionDenied)
    );
}
