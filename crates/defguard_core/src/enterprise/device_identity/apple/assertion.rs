//! Follows "Verify the assertion" in Apple's "Validating apps that connect to your server".

use openssl::{hash::MessageDigest, pkey::PKey, sign::Verifier};
use serde_cbor::Value;
use sha2::{Digest, Sha256};

use super::{Result, auth_data::check_signing_category, invalid};

/// Returns the assertion counter; the caller must require it to exceed the stored one.
pub fn verify_assertion(
    public_key_der: &[u8],
    data: &[u8],
    object: &[u8],
    app_id: &str,
) -> Result<u32> {
    let Ok(Value::Map(mut object)) = serde_cbor::from_slice(object) else {
        return Err(invalid("malformed App Attest assertion"));
    };
    let mut field = |name: &str| match object.remove(&Value::Text(name.into())) {
        Some(Value::Bytes(bytes)) => Ok(bytes),
        _ => Err(invalid("malformed App Attest assertion")),
    };
    let signature = field("signature")?;
    let auth_data = field("authenticatorData")?;
    // RP ID hash (32 bytes), flags (1), counter (4), extensions. macOS sets AT without credential data.
    let Some((header, extensions)) = auth_data.split_first_chunk::<37>() else {
        return Err(invalid("truncated App Attest authenticator data"));
    };
    if header[..32] != Sha256::digest(app_id)[..] {
        return Err(invalid("App Attest key belongs to another app"));
    }
    check_signing_category(extensions, 0)?;
    // The key signs the nonce with ECDSA-SHA256, so the verifier hashes the nonce once more.
    let nonce = Sha256::digest([auth_data.as_slice(), &Sha256::digest(data)[..]].concat());
    let key = PKey::public_key_from_der(public_key_der)?;
    let mut verifier = Verifier::new(MessageDigest::sha256(), &key)?;
    verifier.update(&nonce)?;
    if !verifier.verify(&signature).unwrap_or(false) {
        return Err(invalid(
            "App Attest assertion signature does not match the key",
        ));
    }
    Ok(u32::from_be_bytes([
        header[33], header[34], header[35], header[36],
    ]))
}

#[cfg(test)]
mod tests {
    use super::{
        super::{APP_ID, test_support::Evidence},
        *,
    };

    #[test]
    fn test_assertion_returns_the_counter_and_rejects_other_keys_apps_or_data() {
        let evidence = Evidence::new();
        let verify = |object: &[u8]| {
            verify_assertion(&evidence.public_key_der, b"challenge", object, APP_ID)
                .map_err(|error| error.to_string())
        };
        assert_eq!(verify(&evidence.assert(b"challenge", 7, |_| {})), Ok(7));
        assert_eq!(
            verify(&evidence.assert(b"other", 7, |_| {})),
            Err(
                "Invalid App Attest evidence: App Attest assertion signature does not match \
                 the key"
                    .into()
            )
        );
        assert_eq!(
            verify(&Evidence::new().assert(b"challenge", 7, |_| {})),
            Err(
                "Invalid App Attest evidence: App Attest assertion signature does not match \
                 the key"
                    .into()
            )
        );
        let other_app = evidence.assert(b"challenge", 7, |auth_data| {
            auth_data[..32].copy_from_slice(&Sha256::digest("82GZ7KN29J.net.other"));
        });
        assert_eq!(
            verify(&other_app),
            Err("Invalid App Attest evidence: App Attest key belongs to another app".into())
        );
        let changed_counter = evidence.assert(b"challenge", 7, |_| {});
        let mut map: std::collections::BTreeMap<Value, Value> =
            serde_cbor::from_slice(&changed_counter).unwrap();
        if let Some(Value::Bytes(auth_data)) = map.get_mut(&Value::Text("authenticatorData".into()))
        {
            auth_data[36] = 8;
        }
        assert!(
            verify(&serde_cbor::to_vec(&map).unwrap()).is_err(),
            "counter changed after signing"
        );
        let truncated = evidence.assert(b"challenge", 7, |auth_data| auth_data.truncate(36));
        assert_eq!(
            verify(&truncated),
            Err("Invalid App Attest evidence: truncated App Attest authenticator data".into())
        );
        assert_eq!(
            verify(b"not cbor"),
            Err("Invalid App Attest evidence: malformed App Attest assertion".into())
        );
        let trailing = evidence.assert(b"challenge", 7, |auth_data| auth_data.push(0));
        assert_eq!(
            verify(&trailing),
            Err("Invalid App Attest evidence: malformed App Attest authenticator data".into())
        );
    }

    #[test]
    fn test_assertion_accepts_only_testflight_app_store_and_developer_id_builds() {
        let mut evidence = Evidence::new();
        for (category, expected) in [
            (Some(2), Ok(1)),
            (Some(4), Ok(1)),
            (Some(6), Ok(1)),
            (None, Err(())),
            (Some(0), Err(())),
            (Some(3), Err(())),
            (Some(7), Err(())),
            (Some(8), Err(())),
            (Some(10), Err(())),
        ] {
            evidence.category = category;
            let object = evidence.assert(b"challenge", 1, |_| {});
            let result = verify_assertion(&evidence.public_key_der, b"challenge", &object, APP_ID)
                .map_err(|error| error.to_string());
            let expected = expected.map_err(|()| {
                "Invalid App Attest evidence: App Attest key is not from a TestFlight, App Store \
                 or Developer ID build"
                    .to_owned()
            });
            assert_eq!(result, expected, "category {category:?}");
        }
    }
}
