//! RSA private key decoding for stored or user-supplied keys; use instead of rsa's `Decode*` traits.
//!
//! rsa 0.10 decoders reject two-prime keys with a prime wider than half the modulus, and keys
//! accepted by earlier releases may have one. Always import with wide primes rather than retrying
//! on failure, so the policy does not depend on secret prime sizes.

use std::fs;

use rsa::{
    BoxedUint, PrivateKey,
    pkcs1::{self, RsaPrivateKeyRef},
    pkcs8::{
        self, PrivateKeyInfoRef, SecretDocument,
        der::{
            Decode,
            asn1::{Null, UintRef},
            pem::PemLabel,
        },
    },
};

pub fn rsa_private_key_from_pkcs8_der(der: &[u8]) -> Result<PrivateKey, pkcs8::Error> {
    let info = PrivateKeyInfoRef::from_der(der)?;
    info.algorithm.assert_algorithm_oid(pkcs1::ALGORITHM_OID)?;
    if info.algorithm.parameters_any()? != Null.into() {
        return Err(malformed());
    }
    rsa_private_key_from_pkcs1_der(info.private_key.as_bytes())
}

pub fn rsa_private_key_from_pkcs1_der(der: &[u8]) -> Result<PrivateKey, pkcs8::Error> {
    let key = RsaPrivateKeyRef::from_der(der)?;
    if key.version() != pkcs1::Version::TwoPrime {
        return Err(malformed());
    }
    let byte_bits = |value: &UintRef| {
        u32::try_from(value.as_bytes().len())
            .map(|len| len * 8)
            .map_err(|_| malformed())
    };
    let uint = |value: &UintRef, bits: u32| {
        BoxedUint::from_be_slice(value.as_bytes(), bits).map_err(|_| malformed())
    };

    let bits = byte_bits(&key.modulus)?;
    let n = uint(&key.modulus, bits)?;
    let e = uint(&key.public_exponent, byte_bits(&key.public_exponent)?)?;
    let d = uint(&key.private_exponent, bits)?;
    let p = uint(&key.prime1, bits)?;
    let q = uint(&key.prime2, bits)?;

    PrivateKey::from_components_with_wide_primes(n, e, d, vec![p, q]).map_err(|_| malformed())
}

/// Accepts PKCS#1 and PKCS#8 PEM.
pub fn rsa_private_key_from_pem(pem: &str) -> Result<PrivateKey, pkcs8::Error> {
    let (label, doc) = SecretDocument::from_pem(pem)?;
    match label {
        RsaPrivateKeyRef::PEM_LABEL => rsa_private_key_from_pkcs1_der(doc.as_bytes()),
        PrivateKeyInfoRef::PEM_LABEL => rsa_private_key_from_pkcs8_der(doc.as_bytes()),
        _ => Err(malformed()),
    }
}

pub fn read_rsa_private_key_pem_file(path: &str) -> Result<PrivateKey, pkcs8::Error> {
    let pem = fs::read_to_string(path).map_err(pkcs8::der::Error::from)?;
    rsa_private_key_from_pem(&pem)
}

fn malformed() -> pkcs8::Error {
    pkcs8::KeyError::Invalid.into()
}

/// PKCS#8 DER of a 2048-bit key with 1040- and 1008-bit primes.
#[cfg(test)]
pub(crate) fn unbalanced_pkcs8_der() -> Vec<u8> {
    let pem = include_str!("../testdata/unbalanced_rsa_key.pem");
    SecretDocument::from_pem(pem).unwrap().1.as_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use rsa::{
        pkcs1::{DecodeRsaPrivateKey, EncodeRsaPrivateKey},
        pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding},
        traits::PublicKeyParts,
    };

    use super::*;
    use crate::rsa_jwk_thumbprint;

    const TESTDATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata");

    // Fails once rsa accepts unbalanced keys again, at which point this module can go.
    #[test]
    fn test_unbalanced_key_is_rejected_by_default_decoder() {
        assert!(PrivateKey::from_pkcs8_der(&unbalanced_pkcs8_der()).is_err());
        assert!(
            PrivateKey::read_pkcs1_pem_file(format!("{TESTDATA}/unbalanced_rsa_key_pkcs1.pem"))
                .is_err()
        );
    }

    #[test]
    fn test_unbalanced_key_reads_from_pkcs8_and_pkcs1_pem() {
        let pkcs8 =
            read_rsa_private_key_pem_file(&format!("{TESTDATA}/unbalanced_rsa_key.pem")).unwrap();
        let pkcs1 =
            read_rsa_private_key_pem_file(&format!("{TESTDATA}/unbalanced_rsa_key_pkcs1.pem"))
                .unwrap();
        assert_eq!(pkcs8.n().bit_width(), 2048);
        assert_eq!(pkcs8, pkcs1);
    }

    #[test]
    fn test_unbalanced_key_roundtrips() {
        let key = rsa_private_key_from_pkcs8_der(&unbalanced_pkcs8_der()).unwrap();
        let der = key.to_pkcs8_der().unwrap();
        assert_eq!(rsa_private_key_from_pkcs8_der(der.as_bytes()).unwrap(), key);
        assert!(key.to_pkcs1_pem(LineEnding::LF).is_ok());
    }

    #[test]
    fn test_balanced_key_decodes() {
        let key = PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap();
        let der = key.to_pkcs8_der().unwrap();
        let decoded = rsa_private_key_from_pkcs8_der(der.as_bytes()).unwrap();
        assert_eq!(rsa_jwk_thumbprint(&key), rsa_jwk_thumbprint(&decoded));
    }

    #[test]
    fn test_rejects_garbage() {
        assert!(rsa_private_key_from_pkcs8_der(b"not a key").is_err());
        assert!(rsa_private_key_from_pkcs1_der(b"not a key").is_err());
        assert!(rsa_private_key_from_pem("not a key").is_err());
    }
}
