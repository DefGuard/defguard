use defguard_common::db::{
    Id,
    models::{Device, device_identity::DeviceAttestationStatus},
    setup_pool,
};
use defguard_proto::enterprise::attestation::{
    AppleAttestationIdentity, AppleEvidence, AttestationChallenge, AttestationChallengeSolution,
    AttestationIdentity, AttestationStatus, IdentityState, attestation_challenge,
    attestation_challenge_solution, attestation_identity,
};
use sha2::{Digest, Sha256};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tonic::{Code, Status};

use super::{
    apple::test_support::{Evidence, trust},
    finish::finish_attestation,
    generate_attestation_challenge,
    integration_tests::{
        assert_attestation_failed, assert_not_attested, pending, session, start as start_tpm,
    },
    tpm::{ek_trust, test_support::Fixture},
};
use crate::{
    db::models::enrollment::Token,
    enterprise::db::models::device_identity::{
        DeviceAttestationState, DeviceIdentity, DeviceIdentityBackend,
    },
};

async fn start(
    pool: &PgPool,
    token: &Token,
    device: &Device<Id>,
    evidence: &Evidence,
) -> AttestationChallenge {
    let identity = AttestationIdentity {
        backend: Some(attestation_identity::Backend::AppleAppAttest(
            AppleAttestationIdentity {
                key_id: evidence.key_id.clone(),
            },
        )),
    };
    generate_attestation_challenge(pool, token, device, &identity)
        .await
        .unwrap()
}

async fn finish(
    pool: &PgPool,
    token: &Token,
    device: &Device<Id>,
    challenge: &AttestationChallenge,
    attestation_object: Vec<u8>,
) -> Result<IdentityState, Status> {
    let solution = AttestationChallengeSolution {
        session_id: challenge.session_id.clone(),
        result: Some(attestation_challenge_solution::Result::AppleAppAttest(
            AppleEvidence { attestation_object },
        )),
    };
    finish_attestation(
        pool,
        token,
        device,
        &solution,
        ek_trust::verify,
        trust(),
        super::android::ATTESTATION_ROOTS_PEM,
    )
    .await
}

#[sqlx::test]
async fn test_app_attest_registers_the_attested_key(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (token, device) = session(&pool, "app-attest-registered").await;
    let evidence = Evidence::new();
    let challenge = start(&pool, &token, &device, &evidence).await;
    assert_eq!(
        challenge.challenge,
        Some(attestation_challenge::Challenge::AppleAppAttest(()))
    );
    let object = evidence.attest(&challenge.data, |_| {});
    let state = finish(&pool, &token, &device, &challenge, object)
        .await
        .unwrap();

    assert_eq!(state.identity_id, device.id.to_string());
    assert_eq!(
        state.attestation_status,
        i32::from(AttestationStatus::Attested)
    );
    assert_eq!(
        state.key_fingerprint,
        Sha256::digest(&evidence.public_key_der).to_vec()
    );
    let identity = DeviceIdentity::find_by_device_id(&pool, device.id)
        .await
        .unwrap()
        .unwrap();
    assert!(identity.backend == DeviceIdentityBackend::AppleAppAttest);
    assert_eq!(identity.public_key_der, evidence.public_key_der);
    assert_eq!(identity.apple_key_id, Some(evidence.key_id));
    assert_eq!(identity.apple_sign_count, Some(0));
    let saved = Device::find_by_id(&pool, device.id).await.unwrap().unwrap();
    assert_eq!(saved.attestation_status, DeviceAttestationStatus::Attested);
    assert!(saved.attested_at.is_some());
    assert!(
        DeviceAttestationState::find_for_device(&pool, &token.id, device.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test]
async fn test_app_attest_for_other_data_fails_and_consumes_the_challenge(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (token, device) = session(&pool, "app-attest-replayed").await;
    let evidence = Evidence::new();
    let challenge = start(&pool, &token, &device, &evidence).await;
    let object = evidence.attest(b"an earlier challenge", |_| {});
    let error = finish(&pool, &token, &device, &challenge, object)
        .await
        .unwrap_err();

    assert_eq!(error.code(), Code::InvalidArgument);
    assert_attestation_failed(&pool, &device).await;
    assert!(
        DeviceAttestationState::find_for_device(&pool, &token.id, device.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test]
async fn test_app_attest_solution_for_a_tpm_challenge_keeps_the_challenge(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (token, device) = session(&pool, "app-attest-wrong-backend").await;
    let fixture = Fixture::new(false);
    let challenge = start_tpm(&pool, &token, &device, &fixture).await;
    let issued = pending(&pool, &token, &device).await;
    let object = Evidence::new().attest(&challenge.data, |_| {});
    let error = finish(&pool, &token, &device, &challenge, object)
        .await
        .unwrap_err();

    assert_eq!(error.code(), Code::InvalidArgument);
    assert!(pending(&pool, &token, &device).await == issued);
    assert_not_attested(&pool, &device).await;
}
