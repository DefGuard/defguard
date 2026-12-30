pub mod activity_log_stream;
pub mod allowed_ips;
pub(crate) mod client_assertion;
pub mod db;
pub mod device_identity;
pub mod directory_sync;
pub mod fido2;
pub mod firewall;
pub mod grpc;
pub mod handlers;
pub mod ldap;
pub mod license;
pub mod limits;
pub mod oauth2;
pub mod posture;
pub mod snat;
pub mod tpm;
mod utils;

use defguard_common::db::models::vpn_client_session::VpnClientMfaMethod;
use defguard_proto::client_types::{
    LicenseFeature as ClientLicenseFeature, LicenseInfo as ClientLicenseInfo,
    LicenseTier as ClientLicenseTier,
};
use license::{License, get_cached_license};
use limits::get_counts;
use strum::VariantArray;

pub use crate::enterprise::license::LicenseFeature;
use crate::enterprise::license::LicenseTier;

/// Shared HTTP request timeout for enterprise outbound calls (e.g. OAuth2 token endpoints).
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Returns whether a valid license grants the given feature, considering both the tier baseline
/// and any explicit additive flags. Does not check validity; call `validate_license` first.
pub(crate) fn license_grants_feature(license: &License, feature: LicenseFeature) -> bool {
    license.tier.included_features().contains(&feature) || license.has_feature(feature)
}

/// The feature set reported to the web UI and to clients. Both gate on membership alone, so the
/// tier baseline must be folded in here. Does not check validity, gate on that first.
pub(crate) fn effective_features(license: &License) -> Vec<LicenseFeature> {
    LicenseFeature::VARIANTS
        .iter()
        .copied()
        .filter(|&f| license_grants_feature(license, f))
        .collect()
}

pub(crate) fn client_license_info() -> Option<ClientLicenseInfo> {
    let counts = get_counts();
    let license = get_cached_license();
    let license = license.as_ref()?;
    license.validate(&counts, LicenseTier::Business).ok()?;
    Some(ClientLicenseInfo {
        tier: ClientLicenseTier::from(license.tier) as i32,
        features: effective_features(license)
            .into_iter()
            .map(|feature| ClientLicenseFeature::from(feature) as i32)
            .collect(),
    })
}

/// Helper function to gate features which require a base license (Team or Business tier)
#[must_use]
pub fn is_business_license_active() -> bool {
    is_license_tier_active(LicenseTier::Business)
}

/// Returns whether this setup can use OIDC for client MFA.
#[must_use]
pub fn is_oidc_mfa_available(openid_provider_present: bool) -> bool {
    is_business_license_active() && openid_provider_present
}

/// Returns whether the active license allows this client MFA method.
#[must_use]
pub fn is_mfa_method_licensed(method: VpnClientMfaMethod) -> bool {
    match method {
        VpnClientMfaMethod::Oidc => is_business_license_active(),
        VpnClientMfaMethod::Fido2 => has_enterprise_access(Some(LicenseFeature::Fido2)),
        _ => true,
    }
}

/// Returns the MFA methods a client can set up under the active license.
#[must_use]
pub fn licensed_mfa_setup_methods() -> Vec<VpnClientMfaMethod> {
    let methods: Vec<_> = VpnClientMfaMethod::CONFIG_SETUP
        .into_iter()
        .filter(|method| is_mfa_method_licensed(*method))
        .collect();
    if methods.len() < VpnClientMfaMethod::CONFIG_SETUP.len() {
        let removed: Vec<_> = VpnClientMfaMethod::CONFIG_SETUP
            .into_iter()
            .filter(|method| !methods.contains(method))
            .collect();
        debug!("The active license hides MFA setup methods {removed:?} from the client");
    }
    methods
}

/// Helper function to gate an enterprise feature.
///
/// Requires a valid base license (present, not past its maximum overdue date, within limits).
/// The Enterprise tier unlocks every feature. For lower tiers, passing `Some(feature)` also
/// unlocks that feature when it has been granted individually via an additive license feature
/// flag; passing `None` gates strictly on the Enterprise tier (no flag can satisfy it).
#[must_use]
pub fn has_enterprise_access(feature: Option<LicenseFeature>) -> bool {
    let counts = get_counts();
    let license = get_cached_license();
    let Some(license) = license.as_ref() else {
        return false;
    };
    if license.validate(&counts, LicenseTier::Business).is_err() {
        return false;
    }
    match feature {
        Some(f) => license_grants_feature(license, f),
        None => license.tier == LicenseTier::Enterprise,
    }
}

/// Shared logic for gating features to specific license tiers
fn is_license_tier_active(tier: LicenseTier) -> bool {
    trace!("Checking if features for {tier} license tier should be enabled");

    // get current object counts
    let counts = get_counts();

    let license = get_cached_license();
    let Some(license) = license.as_ref() else {
        return false;
    };
    let validation_result = license.validate(&counts, tier);
    trace!("License validation result: {validation_result:?}");
    validation_result.is_ok()
}

#[cfg(test)]
mod test {
    use defguard_common::db::models::vpn_client_session::VpnClientMfaMethod;
    use strum::VariantArray;
    use time::OffsetDateTime;

    use crate::{
        enterprise::{
            LicenseFeature, effective_features, has_enterprise_access, is_business_license_active,
            license::{License, LicenseTier, SupportType, set_cached_license},
            licensed_mfa_setup_methods,
            limits::{Counts, set_counts},
        },
        grpc::proto::enterprise::license::LicenseLimits,
    };

    fn license_limits() -> LicenseLimits {
        LicenseLimits {
            users: 15,
            devices: 35,
            locations: 5,
            network_devices: Some(10),
        }
    }

    fn make_license(tier: LicenseTier, features: Vec<LicenseFeature>) -> License {
        License::new(
            "test".to_owned(),
            true,
            Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
            Some(license_limits()),
            None,
            tier,
            SupportType::Basic,
            features,
        )
    }

    #[test]
    fn test_feature_gates_no_license() {
        set_cached_license(None);

        let counts = Counts::new(1, 1, 1, 1);
        set_counts(counts);

        assert!(!is_business_license_active());
        for &feature in LicenseFeature::VARIANTS {
            assert!(!has_enterprise_access(Some(feature)));
        }
    }

    #[test]
    fn test_feature_gates_with_license() {
        // exceed free limits
        let counts = Counts::new(1, 1, 5, 1);
        set_counts(counts);

        // set Business license
        let license = License::new(
            "test".to_owned(),
            true,
            Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
            Some(license_limits()),
            None,
            LicenseTier::Business,
            SupportType::Basic,
            Vec::new(),
        );
        set_cached_license(Some(license));

        assert!(is_business_license_active());
        for &feature in LicenseFeature::VARIANTS {
            assert!(!has_enterprise_access(Some(feature)));
        }

        // set Enterprise license
        let license = License::new(
            "test".to_owned(),
            true,
            Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
            Some(license_limits()),
            None,
            LicenseTier::Enterprise,
            SupportType::Basic,
            Vec::new(),
        );
        set_cached_license(Some(license));

        assert!(is_business_license_active());
        for &feature in LicenseFeature::VARIANTS {
            assert!(has_enterprise_access(Some(feature)));
        }
    }

    #[test]
    fn test_additive_feature_flags() {
        let counts = Counts::new(1, 1, 5, 1);
        set_counts(counts);

        // a Business license that has been granted a single enterprise feature
        let license = License::new(
            "test".to_owned(),
            true,
            Some(OffsetDateTime::now_utc() + time::Duration::days(1)),
            Some(license_limits()),
            None,
            LicenseTier::Business,
            SupportType::Basic,
            vec![LicenseFeature::DevicePosture],
        );
        set_cached_license(Some(license));

        // only the granted feature is unlocked, the rest stay disabled
        assert!(has_enterprise_access(Some(LicenseFeature::DevicePosture)));
        assert!(!has_enterprise_access(Some(
            LicenseFeature::ServiceLocations
        )));
        assert!(!has_enterprise_access(Some(LicenseFeature::AclAllowedIps)));
        assert!(!has_enterprise_access(Some(LicenseFeature::ComponentHa)));

        // a Business license without the flag never satisfies a tier-only (None) gate
        assert!(!has_enterprise_access(None));

        // flags don't survive exceeding the license limits
        let over_limit = Counts::new(100, 100, 100, 100);
        set_counts(over_limit);
        assert!(!has_enterprise_access(Some(LicenseFeature::DevicePosture)));
    }

    #[test]
    fn test_enterprise_tier_satisfies_strict_gate() {
        set_counts(Counts::new(1, 1, 5, 1));

        set_cached_license(Some(make_license(LicenseTier::Enterprise, Vec::new())));
        assert!(has_enterprise_access(None));

        // the None gate is tier-only: no set of additive flags can satisfy it
        set_cached_license(Some(make_license(
            LicenseTier::Business,
            LicenseFeature::VARIANTS.to_vec(),
        )));
        assert!(!has_enterprise_access(None));
    }

    /// A license gate may only take methods out of the canonical setup list, so the result stays
    /// a subset of it, in its order.
    #[test]
    fn test_licensed_mfa_setup_methods_only_remove_from_the_canonical_list() {
        set_counts(Counts::new(1, 1, 5, 1));
        let free = vec![VpnClientMfaMethod::Totp, VpnClientMfaMethod::Email];

        let cases = [
            (None, free.clone()),
            (Some(make_license(LicenseTier::Business, Vec::new())), free),
            (
                Some(make_license(
                    LicenseTier::Business,
                    vec![LicenseFeature::Fido2],
                )),
                VpnClientMfaMethod::CONFIG_SETUP.to_vec(),
            ),
            (
                Some(make_license(LicenseTier::Enterprise, Vec::new())),
                VpnClientMfaMethod::CONFIG_SETUP.to_vec(),
            ),
        ];
        for (license, expected) in cases {
            set_cached_license(license);
            let methods = licensed_mfa_setup_methods();
            assert_eq!(methods, expected);
            let kept: Vec<_> = VpnClientMfaMethod::CONFIG_SETUP
                .into_iter()
                .filter(|method| methods.contains(method))
                .collect();
            assert_eq!(methods, kept);
        }
    }

    #[test]
    fn test_expired_license_revokes_granted_flag() {
        set_counts(Counts::new(1, 1, 5, 1));

        let mut license = make_license(LicenseTier::Business, vec![LicenseFeature::DevicePosture]);
        license.valid_until = Some(OffsetDateTime::now_utc() - time::Duration::days(365));
        set_cached_license(Some(license));

        assert!(!has_enterprise_access(Some(LicenseFeature::DevicePosture)));
    }

    #[test]
    fn test_effective_features_folds_tier_baseline() {
        // Enterprise grants every feature via the tier baseline alone, with no explicit flags.
        let enterprise = make_license(LicenseTier::Enterprise, Vec::new());
        let effective = effective_features(&enterprise);
        assert_eq!(effective.len(), LicenseFeature::VARIANTS.len());
        for &feature in LicenseFeature::VARIANTS {
            assert!(effective.contains(&feature));
        }

        let business = make_license(
            LicenseTier::Business,
            vec![LicenseFeature::ServiceLocations],
        );
        assert_eq!(
            effective_features(&business),
            [LicenseFeature::ServiceLocations]
        );

        let bare = make_license(LicenseTier::Business, Vec::new());
        assert_eq!(effective_features(&bare), [] as [LicenseFeature; 0]);
    }
}
