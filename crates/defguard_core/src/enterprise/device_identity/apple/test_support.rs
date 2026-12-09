//! App Attest fixtures with a test certificate chain.

use std::{collections::BTreeMap, sync::LazyLock};

use base64::{Engine, prelude::BASE64_STANDARD};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, CustomExtension, DnType, IsCa, KeyPair,
    PublicKeyData, SigningKey,
};
use serde_cbor::Value;
use sha2::{Digest, Sha256};

use super::{
    ACL_BLOB_OID, ACL_BLOB_PREFIX, APP_ID, FULL_SECURITY_ACL_BLOB, NONCE_OID, NONCE_PREFIX,
    PRODUCTION_AAGUID, Trust,
};

struct Authority {
    root_pem: Vec<u8>,
    intermediate: CertifiedIssuer<'static, KeyPair>,
}

static AUTHORITY: LazyLock<Authority> = LazyLock::new(|| {
    let root = CertifiedIssuer::self_signed(ca_params("Test Attestation Root"), key()).unwrap();
    let intermediate =
        CertifiedIssuer::signed_by(ca_params("Test Attestation CA"), key(), &root).unwrap();
    Authority {
        root_pem: root.pem().into_bytes(),
        intermediate,
    }
});

/// Uses the fixture root and the production App ID.
pub fn trust() -> Trust {
    Trust {
        root_pem: &AUTHORITY.root_pem,
        app_id: APP_ID,
    }
}

fn key() -> KeyPair {
    KeyPair::generate().unwrap()
}

fn oid(dotted: &str) -> Vec<u64> {
    dotted.split('.').map(|arc| arc.parse().unwrap()).collect()
}

fn ca_params(name: &str) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name.push(DnType::CommonName, name);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
}

pub struct Evidence {
    pub key_id: String,
    pub public_key_der: Vec<u8>,
    /// The credential certificate's key access policy, omitted when `None`.
    pub acl_blob: Option<Vec<u8>>,
    /// The signing category extension (6 for Developer ID), omitted when `None`.
    pub category: Option<u32>,
    key: KeyPair,
}

impl Evidence {
    pub fn new() -> Self {
        // App Attest keys are P-256; rcgen's default curve is P-384.
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        Self {
            key_id: BASE64_STANDARD.encode(Sha256::digest(key.public_key_raw())),
            public_key_der: key.subject_public_key_info(),
            acl_blob: Some(BASE64_STANDARD.decode(FULL_SECURITY_ACL_BLOB).unwrap()),
            category: Some(6),
            key,
        }
    }

    /// Matches the extensions of a real Developer ID build with the default category.
    fn extensions(&self) -> Vec<u8> {
        let mut extensions = BTreeMap::from([(
            Value::Text("apple_bundle_version_01".into()),
            Value::Text("359".into()),
        )]);
        if let Some(category) = self.category {
            extensions.insert(
                Value::Text("apple_validation_category_01".into()),
                Value::Bytes(category.to_le_bytes().into()),
            );
        }
        serde_cbor::to_vec(&Value::Map(extensions)).unwrap()
    }

    /// Applies `edit` before hashing the authenticator data into the nonce.
    pub fn attest(&self, data: &[u8], edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let key_id = BASE64_STANDARD.decode(&self.key_id).unwrap();
        let int = |value: i128| Value::Integer(value);
        let text = |value: &str| Value::Text(value.into());
        let cose = Value::Map(BTreeMap::from([(int(1), int(2)), (int(3), int(-7))]));
        let mut auth_data = [
            &Sha256::digest(APP_ID)[..],
            &[0xc0, 0, 0, 0, 0],
            PRODUCTION_AAGUID,
            &[0, 32],
            &key_id,
            &serde_cbor::to_vec(&cose).unwrap(),
            &self.extensions(),
        ]
        .concat();
        edit(&mut auth_data);
        let nonce = Sha256::digest([auth_data.as_slice(), &Sha256::digest(data)[..]].concat());
        let mut leaf = CertificateParams::default();
        leaf.custom_extensions = vec![CustomExtension::from_oid_content(
            &oid(NONCE_OID),
            [&NONCE_PREFIX[..], &nonce].concat(),
        )];
        if let Some(acl_blob) = &self.acl_blob {
            leaf.custom_extensions
                .push(CustomExtension::from_oid_content(
                    &oid(ACL_BLOB_OID),
                    [&ACL_BLOB_PREFIX[..], acl_blob].concat(),
                ));
        }
        let leaf = leaf.signed_by(&self.key, &AUTHORITY.intermediate).unwrap();
        let chain = [leaf.der(), AUTHORITY.intermediate.der()];
        let statement = BTreeMap::from([
            (
                text("x5c"),
                Value::Array(chain.map(|der| Value::Bytes(der.to_vec())).into()),
            ),
            (text("receipt"), Value::Bytes(vec![1])),
        ]);
        serde_cbor::to_vec(&Value::Map(BTreeMap::from([
            (text("fmt"), text("apple-appattest")),
            (text("attStmt"), Value::Map(statement)),
            (text("authData"), Value::Bytes(auth_data)),
        ])))
        .unwrap()
    }

    /// Signs like `generateAssertion`, applying `edit` to the authenticator data first.
    pub fn assert(&self, data: &[u8], counter: u32, edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut auth_data = [
            &Sha256::digest(APP_ID)[..],
            &[0xc0],
            &counter.to_be_bytes(),
            &self.extensions(),
        ]
        .concat();
        edit(&mut auth_data);
        let nonce = Sha256::digest([auth_data.as_slice(), &Sha256::digest(data)[..]].concat());
        let text = |value: &str| Value::Text(value.into());
        serde_cbor::to_vec(&Value::Map(BTreeMap::from([
            (
                text("signature"),
                Value::Bytes(self.key.sign(&nonce).unwrap()),
            ),
            (text("authenticatorData"), Value::Bytes(auth_data)),
        ])))
        .unwrap()
    }
}
