//! Checks the authenticator data of App Attest attestations and assertions.

use serde_cbor::{Deserializer, Value};
use sha2::{Digest, Sha256};

use super::{ATTESTED_CREDENTIAL_DATA, PRODUCTION_AAGUID, Result, invalid};

const CATEGORY_KEY: &str = "apple_validation_category_01";
/// Code signing categories from `cs_blobs.h` for released builds: TestFlight (2), App Store (4)
/// and Developer ID (6).
const RELEASE_CATEGORIES: [u32; 3] = [2, 4, 6];

/// Reads the RP ID hash (32 bytes), flags (1), counter (4), AAGUID (16), credential ID length
/// (2), credential ID, COSE key and extensions.
pub(super) fn check_auth_data(auth_data: &[u8], key_id: &[u8; 32], app_id: &str) -> Result<()> {
    let Some((header, rest)) = auth_data.split_first_chunk::<55>() else {
        return Err(invalid("truncated App Attest authenticator data"));
    };
    if header[..32] != Sha256::digest(app_id)[..] {
        return Err(invalid("App Attest key belongs to another app"));
    }
    if header[32] & ATTESTED_CREDENTIAL_DATA == 0 {
        return Err(invalid("missing App Attest credential data"));
    }
    if header[33..37] != [0; 4] {
        return Err(invalid("App Attest counter must start at zero"));
    }
    if header[37..53] != PRODUCTION_AAGUID[..] {
        return Err(invalid(
            "App Attest key is not from the production environment",
        ));
    }
    if header[53..55] != [0, 32] || rest.get(..32) != Some(&key_id[..]) {
        return Err(invalid(
            "App Attest credential ID does not match the key ID",
        ));
    }
    check_signing_category(&rest[32..], 1)
}

/// Requires a release signing category in the extension map, which must be the last CBOR value
/// in `cbor` and follow exactly `preceding` other values, such as an attestation's COSE key.
pub(super) fn check_signing_category(cbor: &[u8], preceding: usize) -> Result<()> {
    let values: Vec<Value> = Deserializer::from_slice(cbor)
        .into_iter()
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| invalid("malformed App Attest authenticator data"))?;
    let extensions = match values.as_slice() {
        [before @ .., Value::Map(extensions)] if before.len() == preceding => extensions,
        _ => return Err(invalid("malformed App Attest authenticator data")),
    };
    let category = match extensions.get(&Value::Text(CATEGORY_KEY.into())) {
        Some(Value::Bytes(bytes)) => bytes.as_slice().try_into().ok().map(u32::from_le_bytes),
        _ => None,
    };
    if !category.is_some_and(|category| RELEASE_CATEGORIES.contains(&category)) {
        return Err(invalid(
            "App Attest key is not from a TestFlight, App Store or Developer ID build",
        ));
    }
    Ok(())
}
