//! Trust anchors for Android Key Attestation.

/// The RSA and ECDSA roots published at https://android.googleapis.com/attestation/root,
/// retrieved on 2026-12-18. The PQC root is omitted because it attests PQC keys and
/// the Android client generates P-256 keys.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "Used once Android Finish is implemented")
)]
pub(super) const ATTESTATION_ROOTS_PEM: &[u8] = include_bytes!("attestation_roots.pem");

#[cfg(test)]
mod tests;
