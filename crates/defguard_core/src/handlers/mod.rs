use std::net::{IpAddr, SocketAddr};

use axum::{
    Json,
    extract::{ConnectInfo, FromRef, FromRequestParts},
    http::{HeaderName, StatusCode, header::FORWARDED, request::Parts},
    response::{IntoResponse, Response},
};
use axum_client_ip::{RightmostForwarded, RightmostXForwardedFor};
use axum_extra::{TypedHeader, headers::UserAgent};
use defguard_common::{
    config::server_config,
    db::{
        Id, NoId,
        models::{Device, User},
    },
    types::user_info::UserInfo,
};
use defguard_static_ip::error::StaticIpError;
use ipnetwork::IpNetworkError;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, QueryBuilder};
use webauthn_rs::prelude::RegisterPublicKeyCredential;

use crate::{
    appstate::AppState,
    auth::SessionInfo,
    db::WebHook,
    enterprise::{db::models::acl::AclError, license::LicenseError},
    error::WebError,
    events::ApiRequestContext,
};

pub(crate) mod activity_log;
pub mod app_info;
pub mod auth;
pub mod component_setup;
pub mod core_certs;
pub(crate) mod forward_auth;
pub mod gateway;
pub(crate) mod group;
pub mod license;
pub(crate) mod location_stats;
pub mod mail;
pub(crate) mod mfa_flow;
pub mod network_devices;
pub mod openid_clients;
pub mod openid_flow;
pub(crate) mod pagination;
pub mod proxy;
pub(crate) mod reserved;
pub mod resource_display;
pub mod session_info;
pub mod settings;
pub(crate) mod ssh_authorized_keys;
pub(crate) mod static_ips;
pub(crate) mod support;
pub(crate) mod updates;
pub mod user;
pub(crate) mod webhooks;
pub mod wireguard;
pub(crate) mod yubikey;

/// Machine-readable error code.
///
/// - `network_full`: the location has no free IP address left for another device.
/// - `user_groups_not_synced`: the groups of an externally authenticated user are not synced yet.
/// - `license_limit_reached`: the user limit of the license has been reached.
/// - `cert_missing_cert_pem`: `cert_pem` is missing.
/// - `cert_missing_key_pem`: `key_pem` is missing.
/// - `cert_invalid_cert_or_key`: the certificate or the private key is not valid PEM.
/// - `cert_invalid_validity_period`: the validity period of the certificate cannot be used.
/// - `cert_expired`: the certificate has expired.
/// - `cert_not_yet_valid`: the certificate is not valid yet.
/// - `cert_parse_error`: the certificate could not be parsed.
/// - `smtp_not_configured`: SMTP settings are empty.
/// - `mail_send_failed`: the message could not be sent.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WebErrorCode {
    NetworkFull,
    UserGroupsNotSynced,
    LicenseLimitReached,
    CertMissingCertPem,
    CertMissingKeyPem,
    CertInvalidCertOrKey,
    CertInvalidValidityPeriod,
    CertExpired,
    CertNotYetValid,
    CertParseError,
    SmtpNotConfigured,
    MailSendFailed,
}

/// Body returned with error responses.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ApiErrorResponse {
    /// Human-readable error message.
    pub msg: String,
    /// Machine-readable error code, returned for selected errors.
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    pub code: Option<WebErrorCode>,
}

pub static SESSION_COOKIE_NAME: &str = "defguard_session";
pub(crate) static SIGN_IN_COOKIE_NAME: &str = "defguard_sign_in";
pub(crate) const SIGN_IN_COOKIE_MAX_AGE: time::Duration = time::Duration::minutes(10);

const X_FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

/// Extracts client IP address. It tries "forwarded", then "x-forwarded-for" headers,
/// with a fallback to `ConnectInfo` when these headers are absent.
pub struct ClientIpAddr(pub IpAddr);

impl<S> FromRequestParts<S> for ClientIpAddr
where
    S: Send + Sync,
{
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let ip_addr = if parts.headers.contains_key(FORWARDED) {
            let RightmostForwarded(ip_addr) = RightmostForwarded::from_request_parts(parts, state)
                .await
                .map_err(|_| WebError::ClientIpError)?;
            ip_addr
        } else if parts.headers.contains_key(X_FORWARDED_FOR) {
            let RightmostXForwardedFor(ip_addr) =
                RightmostXForwardedFor::from_request_parts(parts, state)
                    .await
                    .map_err(|_| WebError::ClientIpError)?;
            ip_addr
        } else {
            let ConnectInfo(socket_addr) =
                ConnectInfo::<SocketAddr>::from_request_parts(parts, state)
                    .await
                    .map_err(|_| WebError::ClientIpError)?;
            socket_addr.ip()
        };

        Ok(Self(ip_addr))
    }
}

pub(crate) fn cookie_domain() -> Option<String> {
    server_config().cookie_domain.clone().or_else(|| {
        let settings = defguard_common::db::models::Settings::get_current_settings();
        settings
            .cookie_domain()
            .map_err(|err| {
                warn!("Failed to derive cookie domain: {err}");
            })
            .ok()
    })
}

#[derive(Default)]
pub struct ApiResponse {
    json: Value,
    status: StatusCode,
}

impl ApiResponse {
    /// Build a new [`ApiResponse`].
    #[must_use]
    pub fn new(json: Value, status: StatusCode) -> Self {
        Self { json, status }
    }

    /// Response with `json` set to "{}", and a status code.
    #[must_use]
    pub fn with_status(status: StatusCode) -> Self {
        Self {
            json: Value::Object(serde_json::Map::new()),
            status,
        }
    }

    /// Response with serializable value for JSON, and a status code.
    #[must_use]
    pub fn json<T: serde::Serialize>(value: T, status: StatusCode) -> Self {
        let json = serde_json::to_value(value).expect("Failed to convert value to JSON");
        Self { json, status }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiResponseCode {
    LicenseReactivated,
}

impl From<ApiResponseCode> for ApiResponse {
    fn from(code: ApiResponseCode) -> Self {
        match code {
            ApiResponseCode::LicenseReactivated => Self::new(
                json!({"code": ApiResponseCode::LicenseReactivated}),
                StatusCode::OK,
            ),
        }
    }
}

impl From<WebError> for ApiResponse {
    fn from(web_error: WebError) -> Self {
        match web_error {
            WebError::ObjectNotFound(msg) => Self::new(json!({"msg": msg}), StatusCode::NOT_FOUND),
            WebError::ObjectAlreadyExists(msg) => {
                Self::new(json!({"msg": msg}), StatusCode::CONFLICT)
            }
            WebError::Authorization(msg) => {
                error!(msg);
                Self::new(json!({"msg": msg}), StatusCode::UNAUTHORIZED)
            }
            WebError::Authentication => Self::with_status(StatusCode::UNAUTHORIZED),
            WebError::Forbidden(msg) => {
                error!(msg);
                Self::new(json!({"msg": msg}), StatusCode::FORBIDDEN)
            }
            WebError::DbError(_)
            | WebError::Grpc(_)
            | WebError::WebauthnRegistration(_)
            | WebError::Serialization(_)
            | WebError::ModelError(_)
            | WebError::Email(_)
            | WebError::ClientIpError
            | WebError::FirewallError(_)
            | WebError::ApiEventChannelError(_)
            | WebError::ActivityLogStreamError(_)
            | WebError::UrlParseError(_)
            | WebError::CertificateError(_) => {
                error!("{web_error}");
                Self::new(
                    json!({"msg": "Internal server error"}),
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
            WebError::StaticIpError(err) => match err {
                StaticIpError::InvalidIpAssignment(err) => {
                    Self::new(json!({"msg": err.to_string()}), StatusCode::BAD_REQUEST)
                }
                StaticIpError::NetworkNotFound(_) | StaticIpError::DeviceNotInNetwork(_, _) => {
                    error!("{err}");
                    Self::new(json!({"msg": err.to_string()}), StatusCode::BAD_REQUEST)
                }
                StaticIpError::SqlxError(_) => {
                    error!("{err}");
                    Self::new(
                        json!({"msg": "Internal server error"}),
                        StatusCode::INTERNAL_SERVER_ERROR,
                    )
                }
            },
            WebError::AclError(err) => match err {
                AclError::ParseIntError(_)
                | AclError::IpNetworkError(_)
                | AclError::AddrParseError(_)
                | AclError::InvalidRelationError(_)
                | AclError::InvalidPortsFormat(_) => Self::new(
                    json!({"msg": "Unprocessable entity"}),
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
                AclError::InvalidIpRangeError(err) => Self::new(
                    json!({"msg": format!("Invalid IP range: {err}")}),
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
                AclError::RuleNotFoundError(id) => Self::new(
                    json!({"msg": format!("Rule {id} not found")}),
                    StatusCode::NOT_FOUND,
                ),
                AclError::RuleAlreadyAppliedError(id) => Self::new(
                    json!({"msg": format!("Rule {id} already applied")}),
                    StatusCode::BAD_REQUEST,
                ),
                AclError::AliasNotFoundError(id) => Self::new(
                    json!({"msg": format!("Alias {id} not found")}),
                    StatusCode::NOT_FOUND,
                ),
                AclError::DestinationNotFoundError(id) => Self::new(
                    json!({"msg": format!("Destination {id} not found")}),
                    StatusCode::NOT_FOUND,
                ),
                AclError::AliasAlreadyAppliedError(id) => Self::new(
                    json!({"msg": format!("Alias {id} already applied")}),
                    StatusCode::BAD_REQUEST,
                ),
                AclError::DestinationAlreadyAppliedError(id) => Self::new(
                    json!({"msg": format!("Destination {id} already applied")}),
                    StatusCode::BAD_REQUEST,
                ),
                AclError::AliasUsedByRulesError(id) => Self::new(
                    json!({"msg": format!("Alias {id} is used by some existing ACL rules")}),
                    StatusCode::BAD_REQUEST,
                ),
                AclError::DestinationUsedByRulesError(id) => Self::new(
                    json!({
                        "msg": format!("Destination {id} is used by some existing ACL rules")
                    }),
                    StatusCode::BAD_REQUEST,
                ),
                AclError::DbError(_) | AclError::FirewallError(_) => {
                    error!("{err}");
                    Self::new(
                        json!({"msg": "Internal server error"}),
                        StatusCode::INTERNAL_SERVER_ERROR,
                    )
                }
                AclError::CannotModifyDeletedRuleError(id) => Self::new(
                    json!({"msg": format!("Cannot modify deleted ACL rule {id}")}),
                    StatusCode::BAD_REQUEST,
                ),
                AclError::CannotUseModifiedAliasInRuleError(alias_ids) => Self::new(
                    json!({"msg": format!("Cannot use modified alias in ACL rule {alias_ids:?}")}),
                    StatusCode::BAD_REQUEST,
                ),
            },
            WebError::Http(status) => {
                error!("{status}");
                Self::new(
                    json!({"msg": status.canonical_reason().unwrap_or_default()}),
                    status,
                )
            }
            WebError::TooManyLoginAttempts => Self::new(
                json!({"msg": "Too many login attempts"}),
                StatusCode::TOO_MANY_REQUESTS,
            ),
            WebError::PubkeyValidation(msg)
            | WebError::PubkeyExists(msg)
            | WebError::BadRequest(msg) => {
                error!(msg);
                Self::new(json!({"msg": msg}), StatusCode::BAD_REQUEST)
            }
            WebError::NetworkFull(msg) => {
                warn!(msg);
                Self::new(
                    json!({"msg": msg, "code": WebErrorCode::NetworkFull}),
                    StatusCode::BAD_REQUEST,
                )
            }
            WebError::UserGroupsNotSynced(msg) => {
                warn!(msg);
                Self::new(
                    json!({"msg": msg, "code": WebErrorCode::UserGroupsNotSynced}),
                    StatusCode::UNAUTHORIZED,
                )
            }
            WebError::LicenseLimitReached(msg) => {
                warn!(msg);
                Self::new(
                    json!({"msg": msg, "code": WebErrorCode::LicenseLimitReached}),
                    StatusCode::FORBIDDEN,
                )
            }
            WebError::CertMissingCertPem => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::CertMissingCertPem}),
                StatusCode::BAD_REQUEST,
            ),
            WebError::CertMissingKeyPem => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::CertMissingKeyPem}),
                StatusCode::BAD_REQUEST,
            ),
            WebError::CertInvalidCertOrKey => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::CertInvalidCertOrKey}),
                StatusCode::BAD_REQUEST,
            ),
            WebError::CertInvalidValidityPeriod => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::CertInvalidValidityPeriod}),
                StatusCode::BAD_REQUEST,
            ),
            WebError::CertExpired => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::CertExpired}),
                StatusCode::BAD_REQUEST,
            ),
            WebError::CertNotYetValid => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::CertNotYetValid}),
                StatusCode::BAD_REQUEST,
            ),
            WebError::CertParseError(msg) => {
                warn!(msg);
                Self::new(
                    json!({"msg": msg, "code": WebErrorCode::CertParseError}),
                    StatusCode::BAD_REQUEST,
                )
            }
            WebError::SmtpNotConfigured => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::SmtpNotConfigured}),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            WebError::MailSendFailed => Self::new(
                json!({"msg": web_error.to_string(), "code": WebErrorCode::MailSendFailed}),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            WebError::TemplateError(err) => {
                error!("Template error: {err}");
                Self::new(
                    json!({"msg": "Internal server error"}),
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
            WebError::LicenseError(err) => match err {
                LicenseError::DecodeError(msg) => {
                    warn!(msg);
                    Self::new(json!({"msg": msg}), StatusCode::BAD_REQUEST)
                }
                LicenseError::SignatureMismatch => {
                    let msg = "License signature doesn't match its content";
                    warn!(msg);
                    Self::new(json!({"msg": msg}), StatusCode::BAD_REQUEST)
                }
                LicenseError::InvalidSignature => {
                    let msg = "License signature is malformed and couldn't be read";
                    warn!(msg);
                    Self::new(json!({"msg": msg}), StatusCode::BAD_REQUEST)
                }
                LicenseError::LicenseNotFound => {
                    let msg = "License not found";
                    warn!(msg);
                    Self::new(json!({"msg": msg}), StatusCode::NOT_FOUND)
                }
                _ => {
                    error!("License error: {err}");
                    Self::new(
                        json!({"msg": "Internal server error"}),
                        StatusCode::FORBIDDEN,
                    )
                }
            },
            WebError::IpNetwork(err) => {
                let msg = match err {
                    IpNetworkError::InvalidAddr(msg) | IpNetworkError::InvalidCidrFormat(msg) => {
                        msg
                    }
                    IpNetworkError::InvalidPrefix => String::from("invalid prefix"),
                    _ => String::from("unknown error"),
                };
                warn!(msg);
                Self::new(json!({"msg": msg}), StatusCode::BAD_REQUEST)
            }
        }
    }
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        ApiResponse::from(self).into_response()
    }
}

impl IntoResponse for ApiResponse {
    fn into_response(self) -> Response {
        let mut response = Json(self.json).into_response();
        *response.status_mut() = self.status;
        response
    }
}

pub type ApiResult = Result<ApiResponse, WebError>;

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Auth {
    username: String,
    password: String,
}

impl Auth {
    #[must_use]
    pub fn new<S: Into<String>>(username: S, password: S) -> Self {
        Self {
            username: username.into(),
            password: password.into(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuthTotp {
    pub secret: String,
}

impl AuthTotp {
    #[must_use]
    pub fn new<S: Into<String>>(secret: S) -> Self {
        Self {
            secret: secret.into(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuthCode {
    code: String,
}

impl AuthCode {
    #[must_use]
    pub fn new<S: Into<String>>(code: S) -> Self {
        Self { code: code.into() }
    }
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupInfo {
    pub id: Id,
    pub name: String,
    pub members: Vec<String>,
    pub vpn_locations: Vec<String>,
    pub is_admin: bool,
}

impl GroupInfo {
    #[must_use]
    pub fn new<S: Into<String>>(
        id: Id,
        name: S,
        members: Vec<String>,
        vpn_locations: Vec<String>,
        is_admin: bool,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            members,
            vpn_locations,
            is_admin,
        }
    }
}

/// Dedicated `GroupInfo` variant for group modification operations.
#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct EditGroupInfo {
    pub name: String,
    pub members: Vec<String>,
    pub is_admin: bool,
}

impl EditGroupInfo {
    #[must_use]
    pub fn new<S: Into<String>>(name: S, members: Vec<String>, is_admin: bool) -> Self {
        Self {
            name: name.into(),
            members,
            is_admin,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Username {
    pub username: String,
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AddUserData {
    pub username: String,
    pub last_name: String,
    pub first_name: String,
    pub email: String,
    pub phone: Option<String>,
    pub password: Option<String>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StartEnrollmentRequest {
    #[serde(default)]
    pub send_enrollment_notification: bool,
    pub email: Option<String>,
    pub token_expiration_time: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PasswordChangeSelf {
    pub old_password: String,
    pub new_password: String,
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PasswordChange {
    pub new_password: String,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WebAuthnRegistration {
    pub name: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub rpkc: RegisterPublicKeyCredential,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RecoveryCode {
    code: String,
}

#[derive(Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RecoveryCodes {
    codes: Option<Vec<String>>,
}

impl RecoveryCodes {
    #[must_use]
    pub fn new(codes: Option<Vec<String>>) -> Self {
        Self { codes }
    }
}

#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WebHookData {
    pub url: String,
    pub description: String,
    pub token: String,
    pub enabled: bool,
    pub on_user_created: bool,
    pub on_user_deleted: bool,
    pub on_user_modified: bool,
    pub on_hwkey_provision: bool,
}

impl From<WebHookData> for WebHook {
    fn from(data: WebHookData) -> Self {
        Self {
            id: NoId,
            url: data.url,
            description: data.description,
            token: data.token,
            enabled: data.enabled,
            on_user_created: data.on_user_created,
            on_user_deleted: data.on_user_deleted,
            on_user_modified: data.on_user_modified,
            on_hwkey_provision: data.on_hwkey_provision,
        }
    }
}

/// Return type needed for knowing if a user came from OpenID flow.
/// If so, fill in the optional URL field to redirect him later.
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuthResponse {
    pub user: UserInfo,
    pub url: Option<String>,
}

/// Try to fetch [`User`] if the username is of the currently logged in user, or
/// the logged in user is an admin.
pub async fn user_for_admin_or_self(
    pool: &PgPool,
    session: &SessionInfo,
    username: &str,
) -> Result<User<Id>, WebError> {
    if session.user.username == username || session.is_admin {
        debug!(
            "The user meets one or both of these conditions: \
            1) the user from the current session has admin privileges, \
            2) the user performs this operation on themself."
        );
        if let Some(user) = User::find_by_username(pool, username).await? {
            debug!("User {} has been found in database.", user.username);
            Ok(user)
        } else {
            debug!("User with {username} does not exist in database.");
            Err(WebError::ObjectNotFound(format!(
                "user {username} not found"
            )))
        }
    } else {
        debug!(
            "User from the current session doesn't have enough privileges to do this operation."
        );
        Err(WebError::Forbidden("requires privileged access"))
    }
}

/// Try to fetch [`Device'] if the device.id is of the currently logged in user, or
/// the logged in user is an admin.
pub async fn device_for_admin_or_self<'e, E: sqlx::PgExecutor<'e>>(
    executor: E,
    session: &SessionInfo,
    id: Id,
) -> Result<Device<Id>, WebError> {
    let fetch = if session.is_admin {
        Device::find_by_id(executor, id).await
    } else {
        Device::find_by_id_and_username(executor, id, &session.user.username).await
    }?;

    match fetch {
        Some(device) => Ok(device),
        None => Err(WebError::ObjectNotFound(format!(
            "device id {id} not found"
        ))),
    }
}

/// Validate name provided by user
#[must_use]
pub fn validate_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let allowed_symbols = [' ', '-', '_', '.', '(', ')', ':', '/'];
    name.chars()
        .all(|c| c.is_alphanumeric() || allowed_symbols.contains(&c))
}

/// Escapes PostgreSQL `LIKE`/`ILIKE` wildcard characters (`\`, `%`, `_`) so they are matched
/// literally when used with `ESCAPE '\'`.
#[must_use]
pub(crate) fn escape_like_pattern(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Appends an `ILIKE` condition operand matching `term` literally as a substring.
/// The caller is responsible for pushing the searched expression followed by `ILIKE `.
pub(crate) fn push_ilike_pattern(query_builder: &mut QueryBuilder<Postgres>, term: &str) {
    query_builder
        .push_bind(format!("%{}%", escape_like_pattern(term)))
        .push(r" ESCAPE '\' ");
}

impl<S> FromRequestParts<S> for ApiRequestContext
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let TypedHeader(user_agent) = TypedHeader::<UserAgent>::from_request_parts(parts, state)
            .await
            .map_err(|_| WebError::BadRequest("Missing UserAgent header".to_owned()))?;
        let ClientIpAddr(ip_addr) = ClientIpAddr::from_request_parts(parts, state)
            .await
            .map_err(|_| WebError::BadRequest("Missing client IP".to_owned()))?;
        let session = if let Some(cached) = parts.extensions.get::<SessionInfo>() {
            cached.clone()
        } else {
            let session = SessionInfo::from_request_parts(parts, state).await?;
            // Store session info into request extensions so future extractors can use it
            parts.extensions.insert(session.clone());
            session
        };

        Ok(Self::new(
            session.user.id,
            session.user.username,
            ip_addr,
            user_agent.to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::escape_like_pattern;

    #[test]
    fn test_escape_like_pattern_escapes_wildcards_and_backslash() {
        assert_eq!(escape_like_pattern("_"), r"\_");
        assert_eq!(escape_like_pattern("%"), r"\%");
        assert_eq!(escape_like_pattern(r"\"), r"\\");
        assert_eq!(escape_like_pattern(r"a_b%c\d"), r"a\_b\%c\\d");
        assert_eq!(escape_like_pattern("plain-text 123"), "plain-text 123");
        assert_eq!(escape_like_pattern(""), "");
    }
}
