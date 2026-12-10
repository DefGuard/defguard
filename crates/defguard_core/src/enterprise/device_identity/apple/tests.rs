use base64::{Engine, prelude::BASE64_STANDARD};
use openssl::x509::X509;

use super::{
    ACL_BLOB_PREFIX, AppleError, FULL_SECURITY_ACL_BLOB, Trust, challenge,
    test_support::{Evidence, trust},
    verify_attestation,
};

const DATA: &[u8] = b"core challenge bytes";

fn rejection(evidence: &Evidence, data: &[u8], object: &[u8], trust: Trust) -> &'static str {
    match verify_attestation(&evidence.key_id, data, object, trust) {
        Err(AppleError::InvalidEvidence(message)) => message,
        other => panic!("expected invalid evidence, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn test_embedded_root_is_apples_app_attestation_root() {
    let root = X509::from_pem(Trust::PRODUCTION.root_pem).unwrap();
    assert_eq!(
        sha256::digest(root.to_der().unwrap()),
        "1cb9823ba28ba6ad2d33a006941de2ae4f513ef1d4e831b9f7e0fa7b6242c932"
    );
}

#[test]
fn test_start_accepts_only_base64_sha256_key_ids() {
    let evidence = Evidence::new();
    assert!(challenge(&evidence.key_id).is_ok());
    for key_id in ["not base64", &BASE64_STANDARD.encode([1; 31]), ""] {
        assert!(matches!(
            challenge(key_id),
            Err(AppleError::InvalidEvidence(_))
        ));
    }
}

#[test]
fn test_valid_attestation_returns_the_attested_public_key() {
    let evidence = Evidence::new();
    let object = evidence.attest(DATA, |_| {});
    let public_key_der = verify_attestation(&evidence.key_id, DATA, &object, trust()).unwrap();
    assert_eq!(public_key_der, evidence.public_key_der);
}

#[test]
fn test_attestation_is_rejected_when_any_apple_check_fails() {
    let evidence = Evidence::new();
    let valid = evidence.attest(DATA, |_| {});
    assert_eq!(
        rejection(&evidence, b"other challenge", &valid, trust()),
        "App Attest nonce does not match the challenge"
    );
    assert_eq!(
        rejection(&evidence, DATA, &valid, Trust::PRODUCTION),
        "App Attest certificate chain is not trusted"
    );
    assert_eq!(
        rejection(&Evidence::new(), DATA, &valid, trust()),
        "App Attest key ID does not match the certificate"
    );
    assert_eq!(
        rejection(&evidence, DATA, b"not cbor", trust()),
        "malformed App Attest attestation object"
    );
    for (edit, expected) in [
        (
            (|data: &mut Vec<u8>| data[0] ^= 1) as fn(&mut Vec<u8>),
            "App Attest key belongs to another app",
        ),
        (|data| data[32] = 0, "missing App Attest credential data"),
        (|data| data[36] = 1, "App Attest counter must start at zero"),
        (
            |data| data[37..53].copy_from_slice(b"appattestdevelop"),
            "App Attest key is not from the production environment",
        ),
        (
            |data| data[55] ^= 1,
            "App Attest credential ID does not match the key ID",
        ),
        (
            |data| data.truncate(54),
            "truncated App Attest authenticator data",
        ),
        (
            |data| data.push(0),
            "malformed App Attest authenticator data",
        ),
    ] {
        let object = evidence.attest(DATA, edit);
        assert_eq!(rejection(&evidence, DATA, &object, trust()), expected);
    }
}

#[test]
fn test_attestation_accepts_only_testflight_app_store_and_developer_id_builds() {
    let mut evidence = Evidence::new();
    for category in [2, 4, 6] {
        evidence.category = Some(category);
        let object = evidence.attest(DATA, |_| {});
        let result = verify_attestation(&evidence.key_id, DATA, &object, trust());
        assert!(result.is_ok(), "category {category}");
    }
    for category in [None, Some(0), Some(3), Some(7), Some(8), Some(10)] {
        evidence.category = category;
        let object = evidence.attest(DATA, |_| {});
        assert_eq!(
            rejection(&evidence, DATA, &object, trust()),
            "App Attest key is not from a TestFlight, App Store or Developer ID build",
            "category {category:?}"
        );
    }
}

#[test]
fn test_macos_key_is_rejected_without_the_sip_and_full_security_access_policy() {
    let mut evidence = Evidence::new();
    let mut other_policy = evidence.acl_blob.clone().unwrap();
    other_policy[65] ^= 1;
    for acl_blob in [None, Some(other_policy)] {
        evidence.acl_blob = acl_blob;
        let object = evidence.attest(DATA, |_| {});
        assert_eq!(
            rejection(&evidence, DATA, &object, trust()),
            "App Attest key needs SIP and Full Security"
        );
    }
}

#[test]
fn test_full_security_acl_blob_matches_a_real_mac_attestation() {
    // The aclBlob extension value from a real attestation on a Mac with Full Security.
    let real = "MEajRARCMEAMAjExMDowCQwCb2uhAwEB/zAJDAJvYaEDAQH/MAsMBG9kZWyhAwEB/zAVDARvc2duoAYMBHJzZWMwBaYDAgEB";
    let blob = BASE64_STANDARD.decode(FULL_SECURITY_ACL_BLOB).unwrap();
    assert_eq!(
        BASE64_STANDARD.encode([&ACL_BLOB_PREFIX[..], &blob].concat()),
        real
    );
}
