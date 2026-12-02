//! Validates EK certificate provenance separately from the TPM proof.

use std::cmp::Ordering;

use openssl::{
    asn1::Asn1Time,
    stack::Stack,
    x509::{X509, X509StoreContext, store::X509StoreBuilder},
};

use super::{
    Result, TpmError, VerifiedIdentity,
    public::{EndorsementKey, endorsement_key},
};
use crate::enterprise::tpm::trust_bundle::tpm_trust_bundle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::enterprise::device_identity) enum EkTrust {
    MissingCertificate,
    Unrecognized,
    Trusted,
}

pub(in crate::enterprise::device_identity) fn verify(
    identity: &VerifiedIdentity,
) -> Result<EkTrust> {
    let bundle = tpm_trust_bundle();
    verify_with_cas(
        identity,
        bundle.roots().map(|entry| entry.der.as_slice()),
        bundle.intermediates().map(|entry| entry.der.as_slice()),
    )
}

fn verify_with_cas<'a>(
    identity: &VerifiedIdentity,
    roots: impl Iterator<Item = &'a [u8]>,
    intermediates: impl Iterator<Item = &'a [u8]>,
) -> Result<EkTrust> {
    let Some((leaf, supplied_intermediates)) = identity.ek_certificate_chain_der.split_first()
    else {
        return Ok(EkTrust::MissingCertificate);
    };
    let leaf = parse_supplied_certificate(leaf)?;
    let certificate_key = leaf
        .public_key()
        .map_err(|_| TpmError::InvalidEvidence("invalid public key in EK certificate"))?;
    let ek = match endorsement_key(&identity.ek_public)? {
        EndorsementKey::Rsa(key) | EndorsementKey::Ecc { key, .. } => key,
    };
    // A trusted certificate only establishes provenance for the EK used in ActivateCredential.
    if !certificate_key.public_eq(&ek) {
        return Err(TpmError::InvalidEvidence("EK certificate key mismatch"));
    }
    // OpenSSL can stop at an unknown issuer before checking validity. Check the leaf
    // first so an expired or not-yet-valid EK certificate does not become Unrecognized.
    let now = Asn1Time::days_from_now(0)?;
    let invalid_dates = |_| TpmError::InvalidEvidence("invalid EK certificate validity dates");
    if leaf.not_before().compare(&now).map_err(invalid_dates)? == Ordering::Greater
        || leaf.not_after().compare(&now).map_err(invalid_dates)? != Ordering::Greater
    {
        return Err(TpmError::InvalidEvidence(
            "EK certificate is not currently valid",
        ));
    }

    // Only bundled roots establish trust. Client and bundled intermediates can
    // fill gaps in the path but cannot terminate it as trusted anchors.
    let mut store = X509StoreBuilder::new()?;
    for der in roots {
        store.add_cert(X509::from_der(der)?)?;
    }
    let store = store.build();
    let mut candidates = Stack::new()?;
    for der in intermediates {
        // Some bundled intermediates have legacy encodings OpenSSL rejects.
        // An unusable candidate must not prevent OpenSSL from trying another path.
        match X509::from_der(der) {
            Ok(certificate) => candidates.push(certificate)?,
            Err(error) => tracing::debug!(
                ca_sha256 = %sha256::digest(der),
                %error,
                "Skipping bundled EK intermediate that OpenSSL cannot parse"
            ),
        }
    }
    for der in supplied_intermediates {
        // Client intermediates are optional candidates. An unreadable one must
        // not block a path through an issuer that Core already has.
        match parse_supplied_certificate(der) {
            Ok(certificate) => candidates.push(certificate)?,
            Err(error) => tracing::debug!(
                ca_sha256 = %sha256::digest(der),
                %error,
                "Skipping unreadable client-supplied EK intermediate"
            ),
        }
    }

    X509StoreContext::new()?.init(&store, &leaf, &candidates, |context| {
        if context.verify_cert()? {
            // Read OpenSSL's selected path before the store context is cleared.
            if tracing::enabled!(tracing::Level::DEBUG)
                && let Some(chain) = context.chain()
            {
                let fingerprints = chain
                    .iter()
                    .map(|certificate| {
                        certificate
                            .to_der()
                            .map(sha256::digest)
                            .unwrap_or_else(|_| "unavailable".into())
                    })
                    .collect::<Vec<_>>();
                tracing::debug!(
                    ek_sha256 = fingerprints.first().map(String::as_str).unwrap_or("unavailable"),
                    trust_anchor_sha256 = fingerprints.last().map(String::as_str).unwrap_or("unavailable"),
                    chain_sha256 = ?fingerprints,
                    "Verified EK certificate chain"
                );
            }
            return Ok(Ok(EkTrust::Trusted));
        }
        // OpenSSL's X509_V_ERR codes for a missing issuer, an untrusted self-signed
        // certificate, or a leaf whose signature cannot be checked without its issuer.
        let result = match context.error().as_raw() {
            2 | 18 | 19 | 20 | 21 => Ok(EkTrust::Unrecognized),
            _ => Err(TpmError::InvalidEvidence("invalid EK certificate chain")),
        };
        Ok(result)
    })?
}

fn parse_supplied_certificate(der: &[u8]) -> Result<X509> {
    let (rest, _) = x509_parser::parse_x509_certificate(der)
        .map_err(|_| TpmError::InvalidEvidence("malformed EK certificate"))?;
    if !rest.is_empty() {
        return Err(TpmError::InvalidEvidence("trailing EK certificate data"));
    }
    X509::from_der(der).map_err(|_| TpmError::InvalidEvidence("malformed EK certificate"))
}

#[cfg(test)]
mod tests {
    use std::iter::{empty, once};

    use rcgen::{
        BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, SubjectPublicKeyInfo,
    };

    use super::*;
    use crate::enterprise::device_identity::tpm::test_support::Fixture;

    fn ca_params(name: &str) -> CertificateParams {
        let mut params = CertificateParams::default();
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
    }

    #[test]
    fn test_verifies_ek_binding_and_builds_to_a_configured_root() {
        let fixture = Fixture::new(false);
        let EndorsementKey::Ecc { key, .. } = endorsement_key(&fixture.metadata.ek_public).unwrap()
        else {
            panic!("expected an ECC fixture");
        };
        let spki = key.public_key_to_der().unwrap();
        let ek = SubjectPublicKeyInfo::from_der(&spki).unwrap();
        let root_params = ca_params("Test EK root");
        let root_key = KeyPair::generate().unwrap();
        let root = root_params.self_signed(&root_key).unwrap();
        let root_issuer = Issuer::from_params(&root_params, &root_key);
        let intermediate_params = ca_params("Test EK intermediate");
        let intermediate_key = KeyPair::generate().unwrap();
        let intermediate = intermediate_params
            .signed_by(&intermediate_key, &root_issuer)
            .unwrap();
        let issuer = Issuer::from_params(&intermediate_params, &intermediate_key);
        let leaf_params = CertificateParams::default();
        let leaf = leaf_params.signed_by(&ek, &issuer).unwrap();
        let roots = || once(root.der().as_ref());
        let mut identity = VerifiedIdentity {
            public_key_der: fixture.public_key_der(),
            ek_public: fixture.metadata.ek_public,
            ek_certificate_chain_der: vec![],
        };
        assert_eq!(
            verify_with_cas(&identity, roots(), empty()).unwrap(),
            EkTrust::MissingCertificate
        );

        identity.ek_certificate_chain_der.push(leaf.der().to_vec());
        assert_eq!(
            verify_with_cas(&identity, roots(), empty()).unwrap(),
            EkTrust::Unrecognized
        );
        assert_eq!(
            verify_with_cas(&identity, roots(), once(intermediate.der().as_ref())).unwrap(),
            EkTrust::Trusted
        );

        // An unreadable client candidate must not block a complete bundled path.
        identity.ek_certificate_chain_der.push(vec![0x30]);
        assert_eq!(
            verify_with_cas(&identity, roots(), once(intermediate.der().as_ref())).unwrap(),
            EkTrust::Trusted
        );
        identity.ek_certificate_chain_der.pop();

        // Client-supplied issuers can complete the path but cannot establish trust.
        identity
            .ek_certificate_chain_der
            .push(intermediate.der().to_vec());
        identity.ek_certificate_chain_der.push(root.der().to_vec());
        assert_eq!(
            verify_with_cas(&identity, empty(), empty()).unwrap(),
            EkTrust::Unrecognized
        );
        assert_eq!(
            verify_with_cas(&identity, roots(), empty()).unwrap(),
            EkTrust::Trusted
        );

        let wrong_key = KeyPair::generate().unwrap();
        let wrong_leaf = leaf_params.signed_by(&wrong_key, &issuer).unwrap();
        identity.ek_certificate_chain_der[0] = wrong_leaf.der().to_vec();
        assert!(matches!(
            verify_with_cas(&identity, roots(), empty()),
            Err(TpmError::InvalidEvidence("EK certificate key mismatch"))
        ));
    }
}
