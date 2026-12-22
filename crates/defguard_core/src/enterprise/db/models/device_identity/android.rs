use serde::{Deserialize, Serialize};
use serde_with::{hex::Hex, serde_as};

/// Enrollment evidence, not a live measurement of the device at VPN connection time.
/// The format version belongs to Defguard, independently of Android's attestationVersion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "version", rename_all = "lowercase")]
pub enum AndroidAttestation {
    V1(AndroidAttestationV1),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AndroidAttestationV1 {
    pub root_of_trust: Option<RootOfTrust>,
    /// Android supplies this claim in software. Trusting it requires a trusted OS.
    pub application_id: Option<AttestationApplicationId>,
}

#[serde_as]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootOfTrust {
    pub device_locked: bool,
    pub verified_boot_state: VerifiedBootState,
    #[serde_as(as = "Hex")]
    pub verified_boot_key: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifiedBootState {
    Verified,
    SelfSigned,
    Unverified,
    /// Android makes no guarantees about the other RootOfTrust fields in this state.
    Failed,
}

#[serde_as]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestationApplicationId {
    /// Multiple packages can share the UID that owns the key.
    pub packages: Vec<AttestationPackageInfo>,
    #[serde_as(as = "Vec<Hex>")]
    pub signing_certificate_digests: Vec<[u8; 32]>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestationPackageInfo {
    pub package_name: String,
    pub version: i64,
}
