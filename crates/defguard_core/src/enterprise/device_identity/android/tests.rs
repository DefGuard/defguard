use sha2::{Digest, Sha256};

use super::description::KeyDescription;
use crate::enterprise::db::models::device_identity::android::{
    AndroidAttestation, AndroidAttestationV1,
};

#[test]
fn test_rejects_software_or_imported_android_keys_and_keys_without_sign_purpose() {
    use super::test_support::key_description;

    let data = b"issued Android challenge";
    for (attestation_level, key_level, origin, purpose) in
        [(0, 1, 0, 2), (1, 0, 0, 2), (1, 1, 2, 2), (1, 1, 0, 3)]
    {
        let encoded = key_description(data, attestation_level, key_level, origin, purpose);
        let description = KeyDescription::parse(&encoded).unwrap();
        assert!(matches!(
            description.verify_hardware_key(),
            Err(super::AndroidError::InvalidEvidence(_))
        ));
    }
}

fn verify_claims(boot: &[u8], software: &[u8]) -> super::Result<AndroidAttestation> {
    use super::test_support::description_with_claims;

    let data = b"issued Android challenge";
    let encoded = description_with_claims(data, 1, 1, 0, 2, boot, software);
    let description = KeyDescription::parse(&encoded)?;
    assert_eq!(description.challenge, &Sha256::digest(data)[..]);
    Ok(AndroidAttestation::V1(AndroidAttestationV1 {
        root_of_trust: description.verify_hardware_key()?,
        application_id: description.application_id()?,
    }))
}

#[test]
fn test_records_boot_state_without_enforcing_device_policy() {
    use super::test_support::root_of_trust;
    use crate::enterprise::db::models::device_identity::android::VerifiedBootState;

    for (locked, state, expected) in [
        (0xff, 0, VerifiedBootState::Verified),
        (0xff, 1, VerifiedBootState::SelfSigned),
        (0, 2, VerifiedBootState::Unverified),
        (0, 3, VerifiedBootState::Failed),
    ] {
        let identity = verify_claims(&root_of_trust(locked, state), &[]).unwrap();
        let AndroidAttestation::V1(metadata) = identity;
        let root = metadata.root_of_trust.unwrap();
        assert_eq!(root.device_locked, locked == 0xff);
        assert_eq!(root.verified_boot_state, expected);
        assert_eq!(root.verified_boot_key, [1; 32]);
        assert!(metadata.application_id.is_none());
    }
    let identity = verify_claims(&[], &[]).unwrap();
    assert_eq!(
        serde_json::to_value(identity).unwrap(),
        serde_json::json!({
            "version": "v1", "root_of_trust": null, "application_id": null
        })
    );
}

#[test]
fn test_collects_all_packages_and_signers_for_a_shared_uid() {
    use super::test_support::application_id_field;
    // Two package sequences followed by a separate set of SHA-256 digests.
    let mut fields = vec![
        0x31, 16, 0x30, 6, 4, 1, b'a', 2, 1, 1, 0x30, 6, 4, 1, b'b', 2, 1, 2, 0x31, 68,
    ];
    for byte in [0xab, 0xcd] {
        fields.extend([4, 32]);
        fields.extend([byte; 32]);
    }
    let identity = verify_claims(&[], &application_id_field(&fields)).unwrap();
    let AndroidAttestation::V1(metadata) = identity;
    let app = metadata.application_id.unwrap();
    assert!(metadata.root_of_trust.is_none());
    assert_eq!(app.packages.len(), 2);
    assert_eq!(app.packages[0].package_name, "a");
    assert_eq!(app.packages[1].package_name, "b");
    assert_eq!(app.packages[1].version, 2);
    assert_eq!(app.signing_certificate_digests, [[0xab; 32], [0xcd; 32]]);
}

#[test]
fn test_rejects_malformed_or_ambiguous_android_claims() {
    use super::test_support::{application_id, application_id_field, root_of_trust};
    let app = application_id(&[0; 32]);
    let boot = root_of_trust(0xff, 0);
    for (hardware, software) in [
        (root_of_trust(1, 0), vec![]),
        (root_of_trust(0xff, 4), vec![]),
        (boot.repeat(2), vec![]),
        (vec![], app.repeat(2)),
        (vec![], application_id(&[0; 31])),
        (vec![], application_id_field(&[0x31, 0, 0x31, 0, 0x05, 0])),
        (
            vec![],
            application_id_field(&[0x31, 8, 0x30, 6, 4, 1, 0xff, 2, 1, 1, 0x31, 0]),
        ),
    ] {
        assert!(matches!(
            verify_claims(&hardware, &software),
            Err(super::AndroidError::InvalidEvidence(_))
        ));
    }
}
