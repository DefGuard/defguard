use std::sync::LazyLock;

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, CustomExtension, DnType, IsCa, KeyPair,
    PKCS_ECDSA_P256_SHA256, PublicKeyData,
};
use sha2::{Digest, Sha256};

static AUTHORITY: LazyLock<CertifiedIssuer<'static, KeyPair>> = LazyLock::new(|| {
    let mut params = CertificateParams::default();
    params
        .distinguished_name
        .push(DnType::CommonName, "Test Android Root");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap()
});
static ROOT_PEM: LazyLock<String> = LazyLock::new(|| AUTHORITY.pem());

pub(in crate::enterprise::device_identity) fn roots_pem() -> &'static [u8] {
    ROOT_PEM.as_bytes()
}

/// Encodes the Android schema fields used by the verifier. Values are one-byte DER integers.
pub(super) fn key_description(
    data: &[u8],
    attestation_level: u8,
    key_level: u8,
    origin: u8,
    purpose: u8,
) -> Vec<u8> {
    description_with_boot(
        data,
        attestation_level,
        key_level,
        origin,
        purpose,
        &root_of_trust(0xff, 0),
    )
}

pub(super) fn root_of_trust(locked: u8, state: u8) -> Vec<u8> {
    // [704] EXPLICIT RootOfTrust with a 32-byte boot key digest and boot hash.
    let mut root = vec![0xbf, 0x85, 0x40, 76, 0x30, 74, 0x04, 32];
    root.extend([1; 32]);
    root.extend([0x01, 1, locked, 0x0a, 1, state, 0x04, 32]);
    root.extend([2; 32]);
    root
}

pub(super) fn description_with_boot(
    data: &[u8],
    attestation_level: u8,
    key_level: u8,
    origin: u8,
    purpose: u8,
    boot: &[u8],
) -> Vec<u8> {
    let mut fields = vec![
        0x02,
        1,
        4,
        0x0a,
        1,
        attestation_level,
        0x02,
        1,
        4,
        0x0a,
        1,
        key_level,
        0x04,
        32,
    ];
    fields.extend_from_slice(&Sha256::digest(data));
    fields.extend_from_slice(&[
        0x04,
        0, // Unique ID.
        0x30,
        0, // Software-enforced list.
        0x30,
        u8::try_from(14 + boot.len()).unwrap(), // Hardware-enforced list.
        0xa1,
        5,
        0x31,
        3,
        0x02,
        1,
        purpose, // [1] EXPLICIT SET OF INTEGER.
        0xbf,
        0x85,
        0x3e,
        3,
        0x02,
        1,
        origin, // [702] EXPLICIT INTEGER.
    ]);
    fields.extend_from_slice(boot);
    let mut sequence = vec![0x30];
    if fields.len() >= 128 {
        sequence.push(0x81);
    }
    sequence.push(u8::try_from(fields.len()).unwrap());
    sequence.extend(fields);
    sequence
}

fn attested_params(name: &str, description: Vec<u8>) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name.push(DnType::CommonName, name);
    params
        .custom_extensions
        .push(CustomExtension::from_oid_content(
            &[1, 3, 6, 1, 4, 1, 11129, 2, 1, 17],
            description,
        ));
    params
}

pub(super) fn evidence_with_description(description: Vec<u8>) -> (Vec<Vec<u8>>, Vec<u8>) {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
    let params = attested_params("Test Android Identity", description);
    let cert = params.signed_by(&key, &*AUTHORITY).unwrap();
    (
        vec![cert.der().to_vec(), AUTHORITY.der().to_vec()],
        key.subject_public_key_info(),
    )
}

pub(in crate::enterprise::device_identity) fn evidence(data: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    evidence_with_description(key_description(data, 1, 1, 0, 2))
}

/// Supplies a distinct attestation extension lower in the path than the first one.
pub(super) fn evidence_with_two_attestations(data: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
    let attested_public_key = key.subject_public_key_info();
    let mut params = attested_params(
        "Test Android Attested Key",
        key_description(data, 2, 2, 0, 2),
    );
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let attested = CertifiedIssuer::signed_by(params, key, &*AUTHORITY).unwrap();

    let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
    let leaf = attested_params(
        "Test Android Leaf",
        key_description(b"different challenge", 2, 2, 0, 2),
    )
    .signed_by(&leaf_key, &attested)
    .unwrap();
    (
        vec![leaf.der().to_vec(), attested.der().to_vec()],
        attested_public_key,
    )
}
