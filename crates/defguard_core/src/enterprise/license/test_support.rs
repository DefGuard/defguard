//! License helpers for tests.

use time::{Duration, OffsetDateTime};

use super::{License, LicenseTier, SupportType, set_cached_license};
use crate::{
    enterprise::limits::{Counts, set_counts},
    grpc::proto::enterprise::license::LicenseLimits,
};

/// Caches an unlimited license.
pub fn set_test_license(tier: LicenseTier) {
    set_cached_license(Some(License::new(
        "test-customer".to_owned(),
        false,
        None,
        None,
        None,
        tier,
        SupportType::Basic,
        Vec::new(),
    )));
}

/// Caches a license capped at 100 of each object and sets usage counts to 1.
pub fn set_limited_test_license(tier: LicenseTier) {
    set_cached_license(Some(License::new(
        "test-customer".to_owned(),
        true,
        Some(OffsetDateTime::now_utc() + Duration::days(1)),
        Some(LicenseLimits {
            users: 100,
            devices: 100,
            locations: 100,
            network_devices: Some(100),
        }),
        None,
        tier,
        SupportType::Basic,
        Vec::new(),
    )));
    set_counts(Counts::new(1, 1, 1, 1));
}

pub fn clear_test_license() {
    set_cached_license(None);
}
