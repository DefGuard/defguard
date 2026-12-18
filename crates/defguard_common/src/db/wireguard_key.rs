use base64::prelude::{BASE64_STANDARD, Engine};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::secret::SecretStringWrapper;

#[must_use]
pub fn generate_preshared_key() -> SecretStringWrapper {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).expect("OS random number generator failed");
    SecretStringWrapper::from(BASE64_STANDARD.encode(key))
}

/// Utility structure for WireGuard keypair.
pub struct WireguardKey {
    private: StaticSecret,
    public: PublicKey,
}

impl WireguardKey {
    /// Generate random keypair.
    #[must_use]
    pub fn generate() -> Self {
        let private = StaticSecret::random();
        let public = PublicKey::from(&private);
        Self { private, public }
    }

    /// Return private key as base64-encoded string.
    #[must_use]
    pub fn private(&self) -> String {
        BASE64_STANDARD.encode(self.private.to_bytes())
    }

    /// Return public key as base64-encoded string.
    #[must_use]
    pub fn public(&self) -> String {
        BASE64_STANDARD.encode(self.public.to_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preshared_key_is_random_and_redacted() {
        let first = generate_preshared_key();
        let second = generate_preshared_key();
        assert_eq!(
            BASE64_STANDARD.decode(first.expose_secret()).unwrap().len(),
            32
        );
        assert!(first != second, "two calls returned the same PSK");
        assert!(!format!("{first:?}").contains(first.expose_secret()));
    }
}
