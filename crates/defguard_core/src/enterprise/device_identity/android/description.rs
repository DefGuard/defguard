use x509_parser::asn1_rs::{Any, CheckDerConstraints, Class, FromDer, Tag};

use super::{AndroidError, Result};
use crate::enterprise::db::models::device_identity::android::{
    AttestationApplicationId, AttestationPackageInfo, RootOfTrust, VerifiedBootState,
};

const PURPOSE: Tag = Tag(1);
const ORIGIN: Tag = Tag(702);
const ROOT_OF_TRUST: Tag = Tag(704);
const APPLICATION_ID: Tag = Tag(709);
const GENERATED: u8 = 0;
const SIGN: u8 = 2;

/// Fields used from the [Android KeyDescription schema].
///
/// [Android KeyDescription schema]: https://source.android.com/docs/security/features/keystore/attestation#schema
pub(super) struct KeyDescription<'a> {
    pub challenge: &'a [u8],
    attestation_security_level: &'a [u8],
    keymint_security_level: &'a [u8],
    attestation_version: &'a [u8],
    software_enforced: &'a [u8],
    hardware_enforced: &'a [u8],
}

fn malformed() -> AndroidError {
    AndroidError::InvalidEvidence("malformed Android Key Attestation extension")
}

fn take<'a>(input: &mut &'a [u8], tag: Tag, constructed: bool) -> Result<&'a [u8]> {
    let (rest, field) = Any::from_der(input).map_err(|_| malformed())?;
    if field.class() != Class::Universal
        || field.tag() != tag
        || field.header.constructed() != constructed
    {
        return Err(malformed());
    }
    *input = rest;
    Ok(field.data)
}

// AuthorizationList uses explicit context-specific tags. The returned bytes still
// contain the inner DER object, unlike the contents returned by take().
fn authorization<'a>(fields: &mut &'a [u8]) -> Result<(Tag, &'a [u8])> {
    let (rest, field) = Any::from_der(fields).map_err(|_| malformed())?;
    if field.class() != Class::ContextSpecific || !field.header.constructed() {
        return Err(malformed());
    }
    *fields = rest;
    Ok((field.tag(), field.data))
}

fn parse_root_of_trust(mut fields: &[u8], attestation_version: &[u8]) -> Result<RootOfTrust> {
    // Record the boot state at key generation. A fresh signature does not refresh these fields.
    let verified_boot_key = take(&mut fields, Tag::OctetString, false)?;
    let device_locked = match take(&mut fields, Tag::Boolean, false)? {
        [0] => false,
        [0xff] => true,
        _ => return Err(malformed()),
    };
    let verified_boot_state = match take(&mut fields, Tag::Enumerated, false)? {
        [0] => VerifiedBootState::Verified,
        [1] => VerifiedBootState::SelfSigned,
        [2] => VerifiedBootState::Unverified,
        [3] => VerifiedBootState::Failed,
        _ => return Err(malformed()),
    };
    // Android added verifiedBootHash in attestation version 3.
    if !matches!(attestation_version, [1] | [2]) {
        take(&mut fields, Tag::OctetString, false)?;
    }
    if !fields.is_empty() || verified_boot_key.is_empty() {
        return Err(malformed());
    }
    Ok(RootOfTrust {
        device_locked,
        verified_boot_state,
        verified_boot_key: verified_boot_key.to_vec(),
    })
}

fn parse_application_id(mut value: &[u8]) -> Result<AttestationApplicationId> {
    // Android wraps a second DER document in the OCTET STRING at tag 709.
    // Reject extra bytes at either boundary rather than accepting a valid prefix.
    let mut encoded = take(&mut value, Tag::OctetString, false)?;
    let mut fields = take(&mut encoded, Tag::Sequence, true)?;
    let mut names = take(&mut fields, Tag::Set, true)?;
    let mut digests = take(&mut fields, Tag::Set, true)?;
    if !value.is_empty() || !encoded.is_empty() || !fields.is_empty() {
        return Err(malformed());
    }

    // Both sets describe the UID as a whole. Their entries are not paired by index.
    let mut packages = Vec::new();
    while !names.is_empty() {
        let mut package = take(&mut names, Tag::Sequence, true)?;
        let name = take(&mut package, Tag::OctetString, false)?;
        let package_name = str::from_utf8(name).map_err(|_| malformed())?;
        let (rest, integer) = Any::from_der(package).map_err(|_| malformed())?;
        if integer.class() != Class::Universal {
            return Err(malformed());
        }
        i64::check_constraints(&integer).map_err(|_| malformed())?;
        let version = i64::try_from(integer).map_err(|_| malformed())?;
        if !rest.is_empty() || version < 0 || package_name.is_empty() || package_name.contains('\0')
        {
            return Err(malformed());
        }
        packages.push(AttestationPackageInfo {
            package_name: package_name.to_owned(),
            version,
        });
    }
    let mut signing_certificate_digests = Vec::new();
    while !digests.is_empty() {
        let digest = take(&mut digests, Tag::OctetString, false)?;
        signing_certificate_digests.push(digest.try_into().map_err(|_| malformed())?);
    }
    Ok(AttestationApplicationId {
        packages,
        signing_certificate_digests,
    })
}

impl<'a> KeyDescription<'a> {
    pub fn parse(mut extension: &'a [u8]) -> Result<Self> {
        // KeyDescription is an ordered DER sequence. The two authorization lists
        // have the same type, so their positions determine who enforces them.
        let mut fields = take(&mut extension, Tag::Sequence, true)?;
        let attestation_version = take(&mut fields, Tag::Integer, false)?;
        let attestation_security_level = take(&mut fields, Tag::Enumerated, false)?;
        take(&mut fields, Tag::Integer, false)?;
        let keymint_security_level = take(&mut fields, Tag::Enumerated, false)?;
        let challenge = take(&mut fields, Tag::OctetString, false)?;
        take(&mut fields, Tag::OctetString, false)?;
        let software_enforced = take(&mut fields, Tag::Sequence, true)?;
        let hardware_enforced = take(&mut fields, Tag::Sequence, true)?;
        if !extension.is_empty() || !fields.is_empty() {
            return Err(malformed());
        }
        Ok(Self {
            challenge,
            attestation_security_level,
            keymint_security_level,
            attestation_version,
            software_enforced,
            hardware_enforced,
        })
    }

    pub fn application_id(&self) -> Result<Option<AttestationApplicationId>> {
        let mut fields = self.software_enforced;
        let mut application_id = None;
        while !fields.is_empty() {
            let (tag, value) = authorization(&mut fields)?;
            if tag == APPLICATION_ID {
                if application_id.is_some() {
                    return Err(malformed());
                }
                application_id = Some(parse_application_id(value)?);
            }
        }
        Ok(application_id)
    }

    /// Check the signing key and collect optional boot evidence in the same pass.
    pub fn verify_hardware_key(&self) -> Result<Option<RootOfTrust>> {
        // SecurityLevel 1 is TrustedEnvironment and 2 is StrongBox. Check both
        // the signer of the attestation and the component that protects the key.
        if !matches!(self.attestation_security_level, [1] | [2])
            || !matches!(self.keymint_security_level, [1] | [2])
        {
            return Err(AndroidError::InvalidEvidence(
                "Android attestation and key must be hardware-backed",
            ));
        }
        // Software-enforced claims cannot establish that secure hardware
        // generated the key or restricts it to the attested purposes.
        let mut fields = self.hardware_enforced;
        let mut generated = None;
        let mut signing = None;
        let mut root_of_trust = None;
        while !fields.is_empty() {
            let (tag, mut value) = authorization(&mut fields)?;
            match tag {
                PURPOSE if signing.is_none() => {
                    let mut purposes = take(&mut value, Tag::Set, true)?;
                    let mut has_sign = false;
                    while !purposes.is_empty() {
                        has_sign |= take(&mut purposes, Tag::Integer, false)? == [SIGN];
                    }
                    signing = Some(has_sign);
                }
                ORIGIN if generated.is_none() => {
                    generated = Some(take(&mut value, Tag::Integer, false)? == [GENERATED]);
                }
                ROOT_OF_TRUST if root_of_trust.is_none() => {
                    root_of_trust = Some(take(&mut value, Tag::Sequence, true)?);
                }
                PURPOSE | ORIGIN | ROOT_OF_TRUST => return Err(malformed()),
                _ => continue,
            }
            if !value.is_empty() {
                return Err(malformed());
            }
        }
        if generated != Some(true) || signing != Some(true) {
            return Err(AndroidError::InvalidEvidence(
                "Android key must be generated in secure hardware for signing",
            ));
        }
        root_of_trust
            .map(|fields| parse_root_of_trust(fields, self.attestation_version))
            .transpose()
    }
}
