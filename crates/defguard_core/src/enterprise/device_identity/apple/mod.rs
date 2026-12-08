//! Apple App Attest key attestation, following Apple's "Validating apps that connect to
//! your server".

use base64::{Engine, prelude::BASE64_STANDARD};
use openssl::{
    error::ErrorStack,
    stack::Stack,
    x509::{X509, X509StoreContext, store::X509StoreBuilder},
};
use serde_cbor::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;
use x509_parser::parse_x509_certificate;

use crate::enterprise::db::models::device_identity::DeviceAttestationChallenge;

/// Apple App Attestation Root CA from https://www.apple.com/certificateauthority/Apple_App_Attestation_Root_CA.pem.
const APP_ATTEST_ROOT_CA: &[u8] = include_bytes!("app_attest_root_ca.pem");
/// Ad hoc builds omit the team ID prefix and fail this App ID check.
const APP_ID: &str = "82GZ7KN29J.net.defguard";
const PRODUCTION_AAGUID: &[u8; 16] = b"appattest\0\0\0\0\0\0\0";
const NONCE_OID: &str = "1.2.840.113635.100.8.2";
/// DER prefix for a SEQUENCE containing a [1] EXPLICIT 32-byte OCTET STRING.
/// The fixed lengths let the verifier compare the extension byte for byte.
const NONCE_PREFIX: [u8; 6] = [0x30, 0x24, 0xa1, 0x22, 0x04, 0x20];
const ACL_BLOB_OID: &str = "1.2.840.113635.100.8.6";
/// DER prefix for a SEQUENCE containing a [3] EXPLICIT 66-byte OCTET STRING.
const ACL_BLOB_PREFIX: [u8; 6] = [0x30, 0x46, 0xa3, 0x44, 0x04, 0x42];
/// Access policy hash of a macOS key with SIP and Full Security, the same on every macOS version.
const FULL_SECURITY_ACL_BLOB: &str =
    "MEAMAjExMDowCQwCb2uhAwEB/zAJDAJvYaEDAQH/MAsMBG9kZWyhAwEB/zAVDARvc2duoAYMBHJzZWMwBaYDAgEB";
const ATTESTED_CREDENTIAL_DATA: u8 = 0x40;

#[derive(Debug, Error)]
pub enum AppleError {
    #[error("Invalid App Attest evidence: {0}")]
    InvalidEvidence(&'static str),
    #[error("App Attest cryptography failed: {0}")]
    Crypto(#[from] ErrorStack),
}

type Result<T> = std::result::Result<T, AppleError>;

fn invalid(message: &'static str) -> AppleError {
    AppleError::InvalidEvidence(message)
}

#[derive(Clone, Copy)]
pub struct Trust {
    pub root_pem: &'static [u8],
    pub app_id: &'static str,
}

impl Trust {
    pub const PRODUCTION: Self = Self {
        root_pem: APP_ATTEST_ROOT_CA,
        app_id: APP_ID,
    };
}

/// Validates the key ID at Start so Finish can check the evidence against it.
pub fn challenge(key_id: &str) -> Result<DeviceAttestationChallenge> {
    decode_key_id(key_id)?;
    Ok(DeviceAttestationChallenge::AppleAppAttest {
        key_id: key_id.into(),
    })
}

fn decode_key_id(key_id: &str) -> Result<[u8; 32]> {
    BASE64_STANDARD
        .decode(key_id)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(invalid("App Attest key ID must be a Base64 SHA-256 digest"))
}

/// Verifies an attestation object for the key ID and exact challenge bytes issued at Start.
/// Returns the attested public key as SubjectPublicKeyInfo DER.
pub fn verify_attestation(
    key_id: &str,
    data: &[u8],
    object: &[u8],
    trust: Trust,
) -> Result<Vec<u8>> {
    let key_id = decode_key_id(key_id)?;
    let Ok(Value::Map(mut object)) = serde_cbor::from_slice(object) else {
        return Err(invalid("malformed App Attest attestation object"));
    };
    let mut field = |name: &str| object.remove(&Value::Text(name.into()));
    if field("fmt") != Some(Value::Text("apple-appattest".into())) {
        return Err(invalid("unexpected attestation format"));
    }
    let Some(Value::Bytes(auth_data)) = field("authData") else {
        return Err(invalid("missing App Attest authenticator data"));
    };
    let Some(Value::Map(mut statement)) = field("attStmt") else {
        return Err(invalid("missing App Attest statement"));
    };
    let Some(Value::Array(chain)) = statement.remove(&Value::Text("x5c".into())) else {
        return Err(invalid("missing App Attest certificate chain"));
    };
    let chain = chain
        .into_iter()
        .map(|certificate| match certificate {
            Value::Bytes(der) => Ok(der),
            _ => Err(invalid("malformed App Attest certificate")),
        })
        .collect::<Result<Vec<_>>>()?;
    let [leaf, intermediates @ ..] = chain.as_slice() else {
        return Err(invalid("missing App Attest credential certificate"));
    };

    let (rest, certificate) =
        parse_x509_certificate(leaf).map_err(|_| invalid("malformed App Attest certificate"))?;
    if !rest.is_empty() {
        return Err(invalid("trailing App Attest certificate data"));
    }
    verify_chain(leaf, intermediates, trust.root_pem)?;

    let extension = |oid: &str| {
        certificate
            .extensions()
            .iter()
            .find(|extension| extension.oid.to_id_string() == oid)
            .map(|extension| extension.value)
    };
    let nonce = Sha256::digest([auth_data.as_slice(), &Sha256::digest(data)[..]].concat());
    let nonce_extension = extension(NONCE_OID).ok_or(invalid("missing App Attest nonce"))?;
    if nonce_extension.strip_prefix(&NONCE_PREFIX) != Some(&nonce[..]) {
        return Err(invalid("App Attest nonce does not match the challenge"));
    }
    let acl_blob = extension(ACL_BLOB_OID)
        .and_then(|value| value.strip_prefix(&ACL_BLOB_PREFIX))
        .map(|blob| BASE64_STANDARD.encode(blob));
    if acl_blob.as_deref() != Some(FULL_SECURITY_ACL_BLOB) {
        return Err(invalid("App Attest key needs SIP and Full Security"));
    }
    let public_key = certificate.public_key();
    if Sha256::digest(&public_key.subject_public_key.data)[..] != key_id {
        return Err(invalid("App Attest key ID does not match the certificate"));
    }
    check_auth_data(&auth_data, &key_id, trust.app_id)?;
    Ok(public_key.raw.to_vec())
}

fn verify_chain(leaf: &[u8], intermediates: &[Vec<u8>], root_pem: &[u8]) -> Result<()> {
    let parse =
        |der: &[u8]| X509::from_der(der).map_err(|_| invalid("malformed App Attest certificate"));
    let mut store = X509StoreBuilder::new()?;
    store.add_cert(X509::from_pem(root_pem)?)?;
    let store = store.build();
    let mut candidates = Stack::new()?;
    for der in intermediates {
        candidates.push(parse(der)?)?;
    }
    let leaf = parse(leaf)?;
    let verified = X509StoreContext::new()?
        .init(&store, &leaf, &candidates, |context| context.verify_cert())?;
    if !verified {
        return Err(invalid("App Attest certificate chain is not trusted"));
    }
    Ok(())
}

/// Reads the RP ID hash (32 bytes), flags (1), counter (4), AAGUID (16), credential ID length
/// (2), and credential ID. shortcut: the extensions (signing category, bundle version) are not
/// checked; add the check once a Developer ID attestation confirms Apple's category values.
fn check_auth_data(auth_data: &[u8], key_id: &[u8; 32], app_id: &str) -> Result<()> {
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
    Ok(())
}

pub mod assertion;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) mod test_support;
