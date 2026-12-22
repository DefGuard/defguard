use sha2::{Digest, Sha256};

/// Builds a hardware and app claim for the same key and challenge.
pub(super) fn key_description(
    data: &[u8],
    attestation_level: u8,
    key_level: u8,
    origin: u8,
    purpose: u8,
) -> Vec<u8> {
    description_with_claims(
        data,
        attestation_level,
        key_level,
        origin,
        purpose,
        &root_of_trust(0xff, 0),
        &application_id(&[0xab; 32]),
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

// Fixture values fit in one length octet or the short 0x81 form.
fn der(tag: &[u8], contents: &[u8]) -> Vec<u8> {
    let mut encoded = tag.to_vec();
    if contents.len() >= 128 {
        encoded.push(0x81);
    }
    encoded.push(u8::try_from(contents.len()).unwrap());
    encoded.extend_from_slice(contents);
    encoded
}

pub(super) fn application_id(digest: &[u8]) -> Vec<u8> {
    let name = der(&[0x04], b"net.defguard.mobile");
    let package = der(&[0x30], &[name, vec![0x02, 2, 0, 0x80]].concat());
    let packages = der(&[0x31], &package);
    let digests = der(&[0x31], &der(&[0x04], digest));
    application_id_field(&[packages, digests].concat())
}

pub(super) fn application_id_field(fields: &[u8]) -> Vec<u8> {
    // [709] EXPLICIT OCTET STRING containing a DER-encoded AttestationApplicationId.
    der(&[0xbf, 0x85, 0x45], &der(&[0x04], &der(&[0x30], fields)))
}

pub(super) fn description_with_claims(
    data: &[u8],
    attestation_level: u8,
    key_level: u8,
    origin: u8,
    purpose: u8,
    boot: &[u8],
    software: &[u8],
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
    fields.extend([0x04, 0]); // Unique ID.
    fields.extend(der(&[0x30], software));
    let mut hardware = vec![
        0xa1, 5, 0x31, 3, 0x02, 1, purpose, // [1] EXPLICIT SET OF INTEGER.
        0xbf, 0x85, 0x3e, 3, 0x02, 1, origin, // [702] EXPLICIT INTEGER.
    ];
    hardware.extend_from_slice(boot);
    fields.extend(der(&[0x30], &hardware));
    der(&[0x30], &fields)
}
