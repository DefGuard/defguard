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
