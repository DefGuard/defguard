//! Verifies Android Key Attestation enrollment evidence.

mod description;

use openssl::{
    error::ErrorStack,
    nid::Nid,
    stack::{Stack, StackRef},
    x509::{X509, X509Ref, X509StoreContext, store::X509StoreBuilder},
};
use sha2::{Digest, Sha256};
use x509_parser::{asn1_rs::oid, parse_x509_certificate};

use self::description::KeyDescription;
use crate::enterprise::db::models::device_identity::android::{
    AndroidAttestation, AndroidAttestationV1,
};

/// The RSA and ECDSA roots published at https://android.googleapis.com/attestation/root,
/// retrieved on 2026-12-18. The PQC root is omitted because it attests PQC keys and
/// the Android client generates P-256 keys.
pub(super) const ATTESTATION_ROOTS_PEM: &[u8] = include_bytes!("attestation_roots.pem");

const MAX_CHAIN_LEN: usize = 8;
const MAX_CERTIFICATE_BYTES: usize = 32 * 1024;
const MAX_CHAIN_BYTES: usize = 128 * 1024;

#[derive(Debug, thiserror::Error)]
pub(super) enum AndroidError {
    #[error("Invalid Android Key Attestation evidence: {0}")]
    InvalidEvidence(&'static str),
    #[error("Android Key Attestation cryptography failed: {0}")]
    Crypto(#[from] ErrorStack),
    #[error("Android Key Attestation trust store is empty")]
    MissingTrustAnchors,
}

type Result<T> = std::result::Result<T, AndroidError>;

pub(super) struct VerifiedAndroidIdentity {
    pub public_key_der: Vec<u8>,
    pub attestation: AndroidAttestation,
}

pub(super) fn verify_attestation(
    data: &[u8],
    chain_der: &[Vec<u8>],
    roots_pem: &[u8],
) -> Result<VerifiedAndroidIdentity> {
    // Bound the client-controlled input before parsing or building the chain.
    let Some((leaf, intermediates)) = chain_der.split_first() else {
        return Err(AndroidError::InvalidEvidence(
            "missing Android certificate chain",
        ));
    };
    if chain_der.len() > MAX_CHAIN_LEN
        || chain_der
            .iter()
            .any(|cert| cert.len() > MAX_CERTIFICATE_BYTES)
        || chain_der.iter().map(Vec::len).sum::<usize>() > MAX_CHAIN_BYTES
    {
        return Err(AndroidError::InvalidEvidence(
            "invalid Android certificate chain size",
        ));
    }
    let leaf = parse_certificate(leaf)?;
    let mut candidates = Stack::new()?;
    for certificate in intermediates {
        candidates.push(parse_certificate(certificate)?)?;
    }

    // Only the configured Android roots can terminate a trusted path. Certificates
    // from the request are issuer candidates, even when they are self-signed.
    let roots = X509::stack_from_pem(roots_pem)?;
    if roots.is_empty() {
        return Err(AndroidError::MissingTrustAnchors);
    }
    let mut store = X509StoreBuilder::new()?;
    for root in roots {
        store.add_cert(root)?;
    }
    let store = store.build();
    X509StoreContext::new()?.init(&store, &leaf, &candidates, |context| {
        if !context.verify_cert()? {
            return Ok(Err(AndroidError::InvalidEvidence(
                "untrusted or invalid Android certificate chain",
            )));
        }
        Ok(context.chain().map_or_else(
            || {
                Err(AndroidError::InvalidEvidence(
                    "missing verified Android certificate chain",
                ))
            },
            |chain| verify_key_description(chain, data),
        ))
    })?
}

fn parse_certificate(der: &[u8]) -> Result<X509> {
    let invalid = |_| AndroidError::InvalidEvidence("malformed Android certificate");
    let (rest, _) = parse_x509_certificate(der).map_err(invalid)?;
    if !rest.is_empty() {
        return Err(AndroidError::InvalidEvidence(
            "trailing Android certificate data",
        ));
    }
    X509::from_der(der).map_err(|_| AndroidError::InvalidEvidence("malformed Android certificate"))
}

fn verify_key_description(chain: &StackRef<X509>, data: &[u8]) -> Result<VerifiedAndroidIdentity> {
    // These are the key attestation and provisioning information extensions
    // defined by the Android Key Attestation certificate schema.
    let attestation_oid = oid!(1.3.6.1.4.1.11129.2.1.17);
    let provisioning_oid = oid!(1.3.6.1.4.1.11129.2.1.30);
    let mut follows_provisioning = false;

    // Google requires the first attestation extension from the root, since an
    // extension nearer the leaf can be added by a holder of the attested key.
    for index in (0..chain.len()).rev() {
        let cert = &chain[index];
        let der = cert.to_der()?;
        let (_, parsed) = parse_x509_certificate(&der)
            .map_err(|_| AndroidError::InvalidEvidence("malformed Android certificate"))?;
        let duplicate =
            |_| AndroidError::InvalidEvidence("duplicate Android certificate extension");
        let provisioning = parsed
            .get_extension_unique(&provisioning_oid)
            .map_err(duplicate)?;
        let evidence = parsed
            .get_extension_unique(&attestation_oid)
            .map_err(duplicate)?;
        // A provisioning extension identifies the issuer of the attested key.
        // Its immediate child must contain the attestation extension.
        if follows_provisioning && evidence.is_none() {
            return Err(AndroidError::InvalidEvidence(
                "Android provisioning certificate is not followed by key attestation",
            ));
        }
        if let Some(evidence) = evidence {
            if provisioning.is_some() {
                return Err(AndroidError::InvalidEvidence(
                    "Android provisioning and key attestation must be on separate certificates",
                ));
            }
            let description = KeyDescription::parse(evidence.value)?;
            // Keystore attests the digest of the original bytes Core issued at Start.
            if description.challenge != &Sha256::digest(data)[..] {
                return Err(AndroidError::InvalidEvidence(
                    "Android attestation challenge mismatch",
                ));
            }
            // Enrollment establishes hardware key provenance. Store the OS and app
            // claims from the same certificate without treating them as policy decisions.
            let root_of_trust = description.verify_hardware_key()?;
            let application_id = description.application_id()?;
            // The extension describes the key in this certificate, which can
            // differ from the leaf that OpenSSL used to start the path.
            return Ok(VerifiedAndroidIdentity {
                public_key_der: signing_key_der(cert)?,
                attestation: AndroidAttestation::V1(AndroidAttestationV1 {
                    root_of_trust,
                    application_id,
                }),
            });
        }
        follows_provisioning = provisioning.is_some();
    }
    Err(AndroidError::InvalidEvidence(
        "missing Android Key Attestation extension",
    ))
}

fn signing_key_der(cert: &X509Ref) -> Result<Vec<u8>> {
    let invalid_key = |_| AndroidError::InvalidEvidence("Android identity key must be EC P-256");
    let key = cert.public_key().map_err(invalid_key)?;
    let ec = key.ec_key().map_err(invalid_key)?;
    if ec.group().curve_name() != Some(Nid::X9_62_PRIME256V1) {
        return Err(AndroidError::InvalidEvidence(
            "Android identity key must be EC P-256",
        ));
    }
    ec.check_key().map_err(invalid_key)?;
    Ok(key.public_key_to_der()?)
}

#[cfg(test)]
pub(super) mod test_support;
#[cfg(test)]
mod tests;
