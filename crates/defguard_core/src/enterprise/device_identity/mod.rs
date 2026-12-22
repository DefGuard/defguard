//! Enrollment registers a device identity after Core verifies its attestation evidence.

mod android;
mod apple;
mod challenge_data;
mod finish;
pub(crate) mod possession;
mod session;
mod start;
pub mod tpm;
mod verify;

pub use challenge_data::{AttestationData, qualifying_data};
pub use finish::verify_attestation;
pub use start::generate_attestation_challenge;
use tonic::Status;

use self::{apple::AppleError, tpm::TpmError};

fn database_error(error: sqlx::Error) -> Status {
    error!("Device attestation database operation failed: {error}");
    Status::internal("device attestation database operation failed")
}

fn crypto_error(error: TpmError) -> Status {
    match error {
        TpmError::Crypto(error) => {
            error!("Device attestation cryptography failed: {error}");
            Status::internal("device attestation cryptography failed")
        }
        TpmError::UnsupportedProfile(message) => Status::invalid_argument(message),
        TpmError::InvalidPublic(message) | TpmError::InvalidEvidence(message) => {
            Status::invalid_argument(message)
        }
    }
}

fn apple_error(error: AppleError) -> Status {
    match error {
        AppleError::Crypto(error) => {
            error!("App Attest cryptography failed: {error}");
            Status::internal("device attestation cryptography failed")
        }
        AppleError::InvalidEvidence(message) => Status::invalid_argument(message),
    }
}

#[cfg(test)]
pub(crate) use apple::test_support::Evidence as AppleEvidence;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod integration_tests;

#[cfg(test)]
mod android_integration_tests;

#[cfg(test)]
mod apple_integration_tests;

#[cfg(test)]
mod apple_possession_tests;
