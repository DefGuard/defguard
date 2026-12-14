use rand::{
    RngExt,
    distr::{Alphanumeric, SampleString},
    rng,
};

/// Generate random alphanumeric string.
#[must_use]
pub fn gen_alphanumeric(n: usize) -> String {
    Alphanumeric.sample_string(&mut rng(), n)
}

/// Generate random 20-byte secret for TOTP.
#[must_use]
pub fn gen_totp_secret() -> Vec<u8> {
    rng().random::<[u8; 20]>().to_vec()
}
