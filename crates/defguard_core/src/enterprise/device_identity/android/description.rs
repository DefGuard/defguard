use x509_parser::asn1_rs::{Any, Class, FromDer, Tag};

use super::{AndroidError, Result};

const PURPOSE: Tag = Tag(1);
const ORIGIN: Tag = Tag(702);
const ROOT_OF_TRUST: Tag = Tag(704);
const VERIFIED: u8 = 0;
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

fn verify_boot(mut fields: &[u8], attestation_version: &[u8]) -> Result<()> {
    // RootOfTrust is ordered. Only a locked bootloader with the manufacturer's
    // Verified state is trusted; SelfSigned requires a separate boot key policy.
    let boot_key = take(&mut fields, Tag::OctetString, false)?;
    let locked = take(&mut fields, Tag::Boolean, false)?;
    let state = take(&mut fields, Tag::Enumerated, false)?;
    // Android added verifiedBootHash in attestation version 3.
    if !matches!(attestation_version, [1] | [2]) {
        take(&mut fields, Tag::OctetString, false)?;
    }
    if !fields.is_empty() || boot_key.is_empty() {
        return Err(malformed());
    }
    if locked != [0xff] || state != [VERIFIED] {
        return Err(AndroidError::InvalidEvidence(
            "Android requires a locked bootloader and Verified boot state",
        ));
    }
    Ok(())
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
        // TODO: Check the package and signing certificate digest in the
        // software-enforced AttestationApplicationId.
        take(&mut fields, Tag::Sequence, true)?;
        let hardware_enforced = take(&mut fields, Tag::Sequence, true)?;
        if !extension.is_empty() || !fields.is_empty() {
            return Err(malformed());
        }
        Ok(Self {
            challenge,
            attestation_security_level,
            keymint_security_level,
            attestation_version,
            hardware_enforced,
        })
    }

    pub fn verify_hardware_key_and_boot(&self) -> Result<()> {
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
            let (rest, field) = Any::from_der(fields).map_err(|_| malformed())?;
            if field.class() != Class::ContextSpecific || !field.header.constructed() {
                return Err(malformed());
            }
            fields = rest;
            let mut value = field.data;
            match field.tag() {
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
        let root_of_trust = root_of_trust.ok_or(AndroidError::InvalidEvidence(
            "missing hardware-enforced Android RootOfTrust",
        ))?;
        verify_boot(root_of_trust, self.attestation_version)
    }
}
