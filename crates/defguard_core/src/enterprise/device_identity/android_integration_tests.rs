use defguard_common::db::{models::Device, setup_pool};
use defguard_proto::enterprise::attestation::{
    AndroidKeyAttestationEvidence, AttestationChallengeSolution, AttestationIdentity,
    attestation_challenge, attestation_challenge_solution, attestation_identity,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tonic::Code;

use super::{generate_attestation_challenge, integration_tests::session, verify_attestation};
use crate::enterprise::db::models::device_identity::{
    DeviceAttestationChallenge, DeviceAttestationState, DeviceIdentity,
};

#[sqlx::test]
async fn test_android_start_persists_the_issued_challenge_without_registering_identity(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (token, device) = session(&pool, "android-start").await;
    let identity = AttestationIdentity {
        backend: Some(attestation_identity::Backend::AndroidKeystore(())),
    };
    let challenge = generate_attestation_challenge(&pool, &token, &device, &identity)
        .await
        .unwrap();
    assert_eq!(
        challenge.challenge,
        Some(attestation_challenge::Challenge::AndroidKeystore(()))
    );
    assert!(!challenge.data.is_empty());

    let pending = DeviceAttestationState::find_for_device(&pool, &token.id, device.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.challenge_id, challenge.session_id);
    assert_eq!(pending.wireguard_key, device.wireguard_pubkey);
    assert_eq!(
        pending.expires_at.assume_utc().unix_timestamp(),
        challenge.expires_at
    );
    assert_eq!(pending.payload.data, challenge.data);
    assert!(matches!(
        pending.payload.backend,
        DeviceAttestationChallenge::AndroidKeystore
    ));
    assert!(
        DeviceIdentity::find_by_device_id(&pool, device.id)
            .await
            .unwrap()
            .is_none()
    );
    let saved = Device::find_by_id(&pool, device.id).await.unwrap().unwrap();
    assert_eq!(saved.attestation_status, device.attestation_status);
    assert_eq!(saved.attested_at, device.attested_at);
}

#[sqlx::test]
async fn test_android_finish_is_unavailable_without_consuming_the_challenge(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (token, device) = session(&pool, "android-finish-unavailable").await;
    let challenge = generate_attestation_challenge(
        &pool,
        &token,
        &device,
        &AttestationIdentity {
            backend: Some(attestation_identity::Backend::AndroidKeystore(())),
        },
    )
    .await
    .unwrap();
    let solution = AttestationChallengeSolution {
        session_id: challenge.session_id,
        result: Some(attestation_challenge_solution::Result::AndroidKeystore(
            AndroidKeyAttestationEvidence::default(),
        )),
    };
    let error = verify_attestation(&pool, &token, &device, &solution)
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::Unimplemented);
    let pending = DeviceAttestationState::find_for_device(&pool, &token.id, device.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.challenge_id, solution.session_id);
    assert!(
        DeviceIdentity::find_by_device_id(&pool, device.id)
            .await
            .unwrap()
            .is_none()
    );
}
