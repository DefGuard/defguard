use defguard_common::db::{
    models::{Device, device_identity::DeviceAttestationStatus},
    setup_pool,
};
use defguard_proto::enterprise::attestation::{
    AndroidKeyAttestationEvidence, AttestationChallengeSolution, AttestationIdentity,
    AttestationStatus, attestation_challenge, attestation_challenge_solution, attestation_identity,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tonic::Code;

use super::{
    android::test_support::{evidence, roots_pem},
    apple,
    finish::finish_attestation,
    generate_attestation_challenge,
    integration_tests::{assert_attestation_failed, session},
    tpm::ek_trust,
};
use crate::enterprise::db::models::device_identity::{
    DeviceAttestationChallenge, DeviceAttestationState, DeviceIdentity, DeviceIdentityBackend,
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
async fn test_android_finish_registers_only_the_key_for_the_pending_challenge(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    for valid in [false, true] {
        let label = if valid {
            "android-finish-valid"
        } else {
            "android-finish-wrong-challenge"
        };
        let (token, device) = session(&pool, label).await;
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
        let data = if valid {
            &challenge.data[..]
        } else {
            b"another challenge"
        };
        let (certificate_chain_der, expected_key) = evidence(data);
        let solution = AttestationChallengeSolution {
            session_id: challenge.session_id,
            result: Some(attestation_challenge_solution::Result::AndroidKeystore(
                AndroidKeyAttestationEvidence {
                    certificate_chain_der,
                },
            )),
        };
        let result = finish_attestation(
            &pool,
            &token,
            &device,
            &solution,
            ek_trust::verify,
            apple::Trust::PRODUCTION,
            roots_pem(),
        )
        .await;
        let identity = DeviceIdentity::find_by_device_id(&pool, device.id)
            .await
            .unwrap();
        if valid {
            let response = result.unwrap();
            assert_eq!(
                response.attestation_status,
                i32::from(AttestationStatus::Attested)
            );
            let identity = identity.unwrap();
            assert_eq!(identity.backend, DeviceIdentityBackend::AndroidKeystore);
            assert_eq!(identity.public_key_der, expected_key);
            // Read back through SQLx so both the versioned JSONB and the key must survive Finish.
            assert_eq!(
                serde_json::to_value(identity.android_attestation.unwrap().0).unwrap(),
                serde_json::json!({
                    "version": "v1",
                    "root_of_trust": {
                        "device_locked": true,
                        "verified_boot_state": "verified",
                        "verified_boot_key": "01".repeat(32),
                    },
                    "application_id": {
                        "packages": [{"package_name": "net.defguard.mobile", "version": 128}],
                        "signing_certificate_digests": ["ab".repeat(32)],
                    },
                })
            );
            let saved = Device::find_by_id(&pool, device.id).await.unwrap().unwrap();
            assert_eq!(saved.attestation_status, DeviceAttestationStatus::Attested);
        } else {
            assert_eq!(result.unwrap_err().code(), Code::InvalidArgument);
            assert!(identity.is_none());
            assert_attestation_failed(&pool, &device).await;
        }
        assert!(
            DeviceAttestationState::find_for_device(&pool, &token.id, device.id)
                .await
                .unwrap()
                .is_none()
        );
    }
}
