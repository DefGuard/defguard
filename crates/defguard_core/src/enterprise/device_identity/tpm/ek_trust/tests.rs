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
