pub mod acl;
pub mod activity_log_stream;
pub mod api_tokens;
pub mod connection_event;
pub mod device_attestation;
pub(crate) mod device_overview;
pub mod device_posture;
pub(crate) mod device_verification;
pub mod enterprise_settings;
pub mod openid_login;
pub mod openid_providers;

use std::marker::PhantomData;

use axum::{
    extract::{FromRef, FromRequestParts},
    http::{StatusCode, request::Parts},
};
use defguard_common::datetime::format_rfc3339;
use serde::Serialize;

use super::{
    LicenseFeature,
    db::models::enterprise_settings::EnterpriseSettings,
    effective_features, get_counts, has_enterprise_access, is_business_license_active,
    license::{LicenseTier, get_cached_license},
};
#[cfg(feature = "openapi")]
use crate::handlers::ApiErrorResponse;
use crate::{
    appstate::AppState,
    auth::{AdminRole, SessionInfo},
    error::WebError,
    handlers::{ApiResponse, ApiResult},
};

pub struct LicenseInfo {
    pub valid: bool,
}

/// Used to check if user is allowed to manage his devices.
pub struct CanManageDevices;

#[derive(Serialize)]
struct LimitInfo {
    current: u32,
    limit: u32,
}

#[derive(Serialize)]
struct LicenseLimitsInfo {
    users: LimitInfo,
    locations: LimitInfo,
    user_devices: Option<LimitInfo>,
    network_devices: Option<LimitInfo>,
    devices: Option<LimitInfo>,
}

impl<S> FromRequestParts<S> for LicenseInfo
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = WebError;

    async fn from_request_parts(_parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if is_business_license_active() {
            Ok(Self { valid: true })
        } else {
            Err(WebError::Forbidden("Enterprise features are disabled"))
        }
    }
}

/// Marker type tying an extractor to a single enterprise feature flag, or to the Enterprise tier
/// alone when `FEATURE` is `None`.
pub trait EnterpriseFeature {
    const FEATURE: Option<LicenseFeature>;
}

/// Marker for the device posture feature.
pub struct DevicePostureFeature;

impl EnterpriseFeature for DevicePostureFeature {
    const FEATURE: Option<LicenseFeature> = Some(LicenseFeature::DevicePosture);
}

/// Marker for features available on the Enterprise tier only.
pub struct EnterpriseTierFeature;

impl EnterpriseFeature for EnterpriseTierFeature {
    const FEATURE: Option<LicenseFeature> = None;
}

/// Extractor that rejects with 403 unless the enterprise feature `F` is active for the current
/// license (either Enterprise tier or granted via an additive feature flag).
pub struct LicenseGated<F: EnterpriseFeature>(PhantomData<F>);

impl<S, F> FromRequestParts<S> for LicenseGated<F>
where
    S: Send + Sync,
    AppState: FromRef<S>,
    F: EnterpriseFeature,
{
    type Rejection = WebError;

    async fn from_request_parts(_parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if has_enterprise_access(F::FEATURE) {
            Ok(Self(PhantomData))
        } else {
            Err(WebError::Forbidden("Enterprise features are disabled"))
        }
    }
}

/// Extractor that rejects with 403 unless the license is Enterprise tier. Additive feature
/// flags on a Business license do not grant access.
pub struct EnterpriseTier;

impl<S> FromRequestParts<S> for EnterpriseTier
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = WebError;

    async fn from_request_parts(_parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if has_enterprise_access(None) {
            Ok(Self)
        } else {
            Err(WebError::Forbidden("Enterprise features are disabled"))
        }
    }
}

/// Get information about the enterprise license and enabled features
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/api/v1/enterprise_info",
    tag = "license",
    responses(
        (status = 200, description = "License information and effective enterprise features.", body = Object, example = json!({
            "license_info": {
                "valid_until": "2027-01-01T00:00:00Z",
                "subscription": true,
                "expired": false,
                "limits_exceeded": false,
                "tier": "Enterprise",
                "support_type": "DirectEnterprise",
                "limits": {
                    "users": {"current": 12, "limit": 100},
                    "locations": {"current": 2, "limit": 10},
                    "user_devices": null,
                    "network_devices": null,
                    "devices": {"current": 30, "limit": 500}
                },
                "features": ["DevicePosture"],
                "customer_id": "cus_00000000"
            }
        })),
        (status = 401, description = "Session is missing or invalid.", body = ApiErrorResponse, example = json!({"msg": "Session is required"})),
        (status = 403, description = "Requires admin privileges.", body = ApiErrorResponse, example = json!({"msg": "requires privileged access"})),
        (status = 500, description = "Unable to get license information.", body = ApiErrorResponse, example = json!({"msg": "Internal server error"})),
    ),
    security(
        ("cookie" = []),
        ("api_token" = [])
    )
))]
pub async fn check_enterprise_info(_admin: AdminRole, _session: SessionInfo) -> ApiResult {
    let license = get_cached_license();
    let license_info = license.as_ref().map(|license| {
        let counts = get_counts();
        let limits_info = license.limits.map(|limits| LicenseLimitsInfo {
            locations: LimitInfo {
                current: counts.location(),
                limit: limits.locations,
            },
            users: LimitInfo {
                current: counts.user(),
                limit: limits.users,
            },
            devices: limits.network_devices.map_or(
                Some(LimitInfo {
                    current: counts.user_device() + counts.network_device(),
                    limit: limits.devices,
                }),
                |_| None,
            ),
            user_devices: limits.network_devices.map(|_| LimitInfo {
                current: counts.user_device(),
                limit: limits.devices,
            }),
            network_devices: limits
                .network_devices
                .map(|network_devices_limit| LimitInfo {
                    current: counts.network_device(),
                    limit: network_devices_limit,
                }),
        });

        let valid = license.validate(&counts, LicenseTier::Business).is_ok();
        let features = if valid {
            effective_features(license)
        } else {
            Vec::new()
        };

        serde_json::json!({
            "valid_until": license.valid_until.map(format_rfc3339),
            "subscription": license.subscription,
            "expired": license.is_max_overdue(),
            "limits_exceeded": counts.is_over_license_limits(license),
            "tier": license.tier,
            "support_type": license.support_type,
            "limits": limits_info,
            // effective set of enabled features (tier-granted plus additive flags)
            "features": features,
            "customer_id": license.customer_id,
        })
    });
    Ok(ApiResponse::json(
        serde_json::json!({"license_info": license_info}),
        StatusCode::OK,
    ))
}

impl<S> FromRequestParts<S> for CanManageDevices
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = WebError;

    /// Returns an error if current session user is not allowed to manage devices.
    /// The permission is defined by [`EnterpriseSettings::admin_device_management`] setting.
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let appstate = AppState::from_ref(state);
        let session = SessionInfo::from_request_parts(parts, state).await?;
        let settings = EnterpriseSettings::get(&appstate.pool).await?;
        if settings.admin_device_management && !session.is_admin {
            Err(WebError::Forbidden("Only admin users can manage devices"))
        } else {
            Ok(Self)
        }
    }
}
