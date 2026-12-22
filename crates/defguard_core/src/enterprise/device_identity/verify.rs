use defguard_common::db::Id;
use defguard_proto::enterprise::attestation::attestation_challenge_solution;
use tonic::Status;

use super::{
    android::{self, AndroidError},
    apple::{self, AppleError},
    apple_error, crypto_error,
    tpm::{self, TpmError, VerifiedIdentity, ek_trust::EkTrust},
};
use crate::enterprise::db::models::device_identity::{
    DeviceAttestationChallenge, DeviceAttestationPayload, DeviceIdentity, DeviceIdentityBackend,
};

pub(super) struct Verified {
    pub identity: DeviceIdentity,
    pub trust: EkTrust,
}

/// A verification failure. Only invalid evidence consumes the challenge on failure.
pub(super) struct Rejection {
    pub status: Status,
    pub invalid_evidence: bool,
}

impl From<TpmError> for Rejection {
    fn from(error: TpmError) -> Self {
        let invalid_evidence = match &error {
            TpmError::InvalidPublic(_) | TpmError::InvalidEvidence(_) => true,
            TpmError::UnsupportedProfile(_) | TpmError::Crypto(_) => false,
        };
        Self {
            status: crypto_error(error),
            invalid_evidence,
        }
    }
}

impl From<AppleError> for Rejection {
    fn from(error: AppleError) -> Self {
        let invalid_evidence = match &error {
            AppleError::InvalidEvidence(_) => true,
            AppleError::Crypto(_) => false,
        };
        Self {
            status: apple_error(error),
            invalid_evidence,
        }
    }
}

impl From<AndroidError> for Rejection {
    fn from(error: AndroidError) -> Self {
        let (status, invalid_evidence) = match error {
            AndroidError::InvalidEvidence(message) => (Status::invalid_argument(message), true),
            AndroidError::Crypto(_) | AndroidError::MissingTrustAnchors => (
                Status::internal("Android Key Attestation verification failed"),
                false,
            ),
        };
        Self {
            status,
            invalid_evidence,
        }
    }
}

pub(super) fn verify(
    device_id: Id,
    payload: DeviceAttestationPayload,
    result: attestation_challenge_solution::Result,
    verify_ek: fn(&VerifiedIdentity) -> Result<EkTrust, TpmError>,
    apple_trust: apple::Trust,
    android_roots_pem: &[u8],
) -> Result<Verified, Rejection> {
    match (&payload.backend, result) {
        (
            DeviceAttestationChallenge::Tpm { .. },
            attestation_challenge_solution::Result::Tpm(response),
        ) => {
            let verified = tpm::verify_attestation(&payload.backend, &payload.data, &response)?;
            let trust = verify_ek(&verified)?;
            Ok(Verified {
                identity: DeviceIdentity {
                    device_id,
                    backend: DeviceIdentityBackend::Tpm,
                    public_key_der: verified.public_key_der,
                    apple_sign_count: None,
                    tpm_ek_public: Some(verified.ek_public),
                    tpm_ek_certificate_chain_der: Some(verified.ek_certificate_chain_der),
                    android_attestation: None,
                    apple_key_id: None,
                },
                trust,
            })
        }
        (
            DeviceAttestationChallenge::AppleAppAttest { key_id },
            attestation_challenge_solution::Result::AppleAppAttest(evidence),
        ) => {
            let public_key_der = apple::verify_attestation(
                key_id,
                &payload.data,
                &evidence.attestation_object,
                apple_trust,
            )?;
            // App Attest verification already requires a chain to the configured root.
            Ok(Verified {
                identity: DeviceIdentity {
                    device_id,
                    backend: DeviceIdentityBackend::AppleAppAttest,
                    public_key_der,
                    apple_sign_count: Some(0),
                    tpm_ek_public: None,
                    tpm_ek_certificate_chain_der: None,
                    android_attestation: None,
                    apple_key_id: Some(key_id.clone()),
                },
                trust: EkTrust::Trusted,
            })
        }
        (
            DeviceAttestationChallenge::AndroidKeystore,
            attestation_challenge_solution::Result::AndroidKeystore(evidence),
        ) => {
            let verified = android::verify_attestation(
                &payload.data,
                &evidence.certificate_chain_der,
                android_roots_pem,
            )
            .inspect_err(|error| match error {
                AndroidError::InvalidEvidence(reason) => {
                    warn!(
                        device_id,
                        reason, "Rejected Android Key Attestation evidence"
                    );
                }
                AndroidError::Crypto(_) | AndroidError::MissingTrustAnchors => {
                    error!(device_id, %error, "Android Key Attestation verification failed");
                }
            })?;
            Ok(Verified {
                identity: DeviceIdentity {
                    device_id,
                    backend: DeviceIdentityBackend::AndroidKeystore,
                    public_key_der: verified.public_key_der,
                    apple_sign_count: None,
                    tpm_ek_public: None,
                    tpm_ek_certificate_chain_der: None,
                    android_attestation: Some(sqlx::types::Json(verified.attestation)),
                    apple_key_id: None,
                },
                trust: EkTrust::Trusted,
            })
        }
        _ => Err(Rejection {
            status: Status::invalid_argument("attestation backend does not match challenge"),
            invalid_evidence: false,
        }),
    }
}
