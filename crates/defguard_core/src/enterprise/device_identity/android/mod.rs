//! Parses Android Key Attestation evidence.

mod description;
mod test_support;
mod tests;

#[derive(Debug, thiserror::Error)]
pub(super) enum AndroidError {
    #[error("Invalid Android Key Attestation evidence: {0}")]
    InvalidEvidence(&'static str),
}

type Result<T> = std::result::Result<T, AndroidError>;
