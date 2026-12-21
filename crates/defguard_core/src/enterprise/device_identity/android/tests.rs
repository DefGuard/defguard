use openssl::x509::X509;

use super::ATTESTATION_ROOTS_PEM;

#[test]
fn test_embedded_android_roots() {
    let roots = X509::stack_from_pem(ATTESTATION_ROOTS_PEM).unwrap();
    let mut fingerprints = roots
        .iter()
        .map(|root| sha256::digest(root.to_der().unwrap()))
        .collect::<Vec<_>>();
    fingerprints.sort_unstable();
    assert_eq!(
        fingerprints,
        [
            "6d9db4ce6c5c0b293166d08986e05774a8776ceb525d9e4329520de12ba4bcc0",
            "cedb1cb6dc896ae5ec797348bce9286753c2b38ee71ce0fbe34a9a1248800dfc",
        ]
    );
}

#[test]
fn test_accepts_only_an_android_key_attested_for_the_issued_challenge() {
    use super::{
        test_support::{evidence, roots_pem},
        verify_attestation,
    };

    let data = b"issued Android challenge";
    let (chain, public_key_der) = evidence(data);
    assert_eq!(
        verify_attestation(data, &chain, roots_pem()).unwrap(),
        public_key_der
    );
    assert!(matches!(
        verify_attestation(b"different challenge", &chain, roots_pem()),
        Err(super::AndroidError::InvalidEvidence(
            "Android attestation challenge mismatch"
        ))
    ));
    // The test root is in the request, but Core must not treat it as trusted.
    assert!(matches!(
        verify_attestation(data, &chain, ATTESTATION_ROOTS_PEM),
        Err(super::AndroidError::InvalidEvidence(
            "untrusted or invalid Android certificate chain"
        ))
    ));
}

#[test]
fn test_rejects_software_or_imported_android_keys_and_keys_without_sign_purpose() {
    use super::{
        test_support::{evidence_with_description, key_description, roots_pem},
        verify_attestation,
    };

    let data = b"issued Android challenge";
    for (attestation_level, key_level, origin, purpose) in
        [(0, 1, 0, 2), (1, 0, 0, 2), (1, 1, 2, 2), (1, 1, 0, 3)]
    {
        let (chain, _) = evidence_with_description(key_description(
            data,
            attestation_level,
            key_level,
            origin,
            purpose,
        ));
        assert!(matches!(
            verify_attestation(data, &chain, roots_pem()),
            Err(super::AndroidError::InvalidEvidence(_))
        ));
    }
}

#[test]
fn test_uses_the_key_from_the_attestation_nearest_the_root() {
    use super::{
        test_support::{evidence_with_two_attestations, roots_pem},
        verify_attestation,
    };

    let data = b"issued Android challenge";
    let (chain, attested_public_key) = evidence_with_two_attestations(data);
    assert_eq!(
        verify_attestation(data, &chain, roots_pem()).unwrap(),
        attested_public_key
    );
    assert!(matches!(
        verify_attestation(b"different challenge", &chain, roots_pem()),
        Err(super::AndroidError::InvalidEvidence(
            "Android attestation challenge mismatch"
        ))
    ));
}

#[test]
fn test_requires_a_locked_bootloader_and_verified_boot() {
    use super::{
        test_support::{
            description_with_boot, evidence_with_description, root_of_trust, roots_pem,
        },
        verify_attestation,
    };

    let data = b"issued Android challenge";
    for boot in [
        vec![],
        root_of_trust(0, 0),    // Unlocked even though the state claims Verified.
        root_of_trust(0xff, 1), // SelfSigned.
        root_of_trust(0xff, 2), // Unverified.
        root_of_trust(0xff, 3), // Failed.
        root_of_trust(0xff, 4), // Unknown state.
    ] {
        let (chain, _) = evidence_with_description(description_with_boot(data, 1, 1, 0, 2, &boot));
        assert!(matches!(
            verify_attestation(data, &chain, roots_pem()),
            Err(super::AndroidError::InvalidEvidence(_))
        ));
    }
}
