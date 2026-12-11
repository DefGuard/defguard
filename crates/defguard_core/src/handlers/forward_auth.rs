use std::net::IpAddr;

use axum::{
    extract::{FromRequestParts, State},
    http::{StatusCode, header::HeaderValue, request::Parts, uri::Authority},
    response::{IntoResponse, Redirect, Response},
};
use axum_extra::extract::cookie::CookieJar;
use defguard_common::db::models::{Session, SessionState, Settings, user::User};
use reqwest::Url;

use super::{SESSION_COOKIE_NAME, cookie_domain};
#[cfg(feature = "openapi")]
use crate::handlers::ApiErrorResponse;
use crate::{appstate::AppState, error::WebError};

// Header names
static FORWARDED_HOST: &str = "x-forwarded-host";
static FORWARDED_PROTO: &str = "x-forwarded-proto";
static FORWARDED_URI: &str = "x-forwarded-uri";

pub enum ForwardAuthResponse {
    Accept,
    Redirect(String),
}

impl IntoResponse for ForwardAuthResponse {
    fn into_response(self) -> Response {
        match self {
            Self::Accept => ().into_response(),
            Self::Redirect(location) => Redirect::temporary(&location).into_response(),
        }
    }
}

pub(crate) struct ForwardAuthHeaders {
    pub forwarded_host: Option<String>,
    pub forwarded_proto: Option<String>,
    pub forwarded_uri: Option<String>,
}

impl<S> FromRequestParts<S> for ForwardAuthHeaders
where
    S: Send + Sync,
{
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        fn header_to_string(header: &HeaderValue) -> Option<String> {
            header.to_str().ok().map(String::from)
        }

        let forwarded_host = parts.headers.get(FORWARDED_HOST).and_then(header_to_string);
        let forwarded_proto = parts
            .headers
            .get(FORWARDED_PROTO)
            .map(|header| header.to_str().unwrap_or_default().to_owned());
        let forwarded_uri = parts.headers.get(FORWARDED_URI).and_then(header_to_string);

        Ok(Self {
            forwarded_host,
            forwarded_proto,
            forwarded_uri,
        })
    }
}

/// Authorize a request forwarded by a reverse proxy
///
/// Meant to be used as a forward-auth endpoint, for example Traefik `forwardAuth`. The original
/// request URL is read from the `X-Forwarded-*` headers.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/api/v1/forward_auth",
    tag = "system",
    responses(
        (status = 200, description = "Request is authorized."),
        (status = 302, description = "User is not authenticated, redirect to the login page."),
        (status = 500, description = "Unable to authorize request.", body = ApiErrorResponse, example = json!({"msg": "Internal server error"})),
    ),
))]
pub async fn forward_auth(
    State(appstate): State<AppState>,
    cookies: CookieJar,
    headers: ForwardAuthHeaders,
) -> Result<ForwardAuthResponse, WebError> {
    // check if session cookie is present
    if let Some(session_cookie) = cookies.get(SESSION_COOKIE_NAME) {
        // check if session is found in DB
        if let Ok(Some(session)) = Session::find_by_id(&appstate.pool, session_cookie.value()).await
        {
            // check if session is expired
            if session.expired() {
                info!(
                    "Session for user id {} has expired, redirecting to login",
                    session.user_id
                );
                let _result = session.delete(&appstate.pool).await;
            } else {
                // FIXME: This duplicates the MFA and is_active checks from
                // SessionInfo (auth/mod.rs). Extract a shared session validation
                // helper so these checks cannot drift apart again.
                match User::find_by_id(&appstate.pool, session.user_id).await {
                    Ok(Some(user)) => {
                        if user.mfa_enabled && session.state != SessionState::MultiFactorVerified {
                            info!(
                                "MFA not completed for user id {}, redirecting to login",
                                session.user_id
                            );
                        } else if !user.is_active {
                            info!(
                                "User id {} is disabled, redirecting to login",
                                session.user_id
                            );
                        } else {
                            return Ok(ForwardAuthResponse::Accept);
                        }
                    }
                    Ok(None) => {
                        info!(
                            "User id {} not found for session, redirecting to login",
                            session.user_id
                        );
                    }
                    Err(err) => {
                        warn!(
                            "Failed to load user id {}: {err}, redirecting to login",
                            session.user_id
                        );
                    }
                }
            }
        }
    }
    // If no session cookie provided redirect to login
    info!("Valid session not found, redirecting to login page");
    login_redirect(headers)
}

fn login_redirect(headers: ForwardAuthHeaders) -> Result<ForwardAuthResponse, WebError> {
    let server_url = Settings::url()?;
    let mut location = server_url.join("/auth/login").map_err(|err| {
        error!("Failed to prepare redirect URL: {err}");
        WebError::Http(StatusCode::INTERNAL_SERVER_ERROR)
    })?;
    if let Some(host) = headers.forwarded_host {
        let proto = headers.forwarded_proto.as_deref().unwrap_or("http");
        if !proto.eq_ignore_ascii_case("http") && !proto.eq_ignore_ascii_case("https") {
            warn!("Unsupported forwarded protocol, omitting referral URL");
        } else if !is_forwarded_authority(&host) {
            warn!("Invalid forwarded host authority, omitting referral URL");
        } else {
            let uri = headers
                .forwarded_uri
                .as_deref()
                .filter(|uri| uri.starts_with('/'))
                .unwrap_or("/");
            let proto = proto.to_ascii_lowercase();
            match Url::parse(&format!("{proto}://{host}{uri}")) {
                Ok(referral_url) => {
                    if let Some(hostname) = referral_url.host_str() {
                        if cookie_domain()
                            .as_deref()
                            .is_some_and(|domain| is_host_allowed(hostname, domain))
                        {
                            let is_defguard_auth_route = referral_url.origin()
                                == server_url.origin()
                                && (referral_url.path() == "/auth"
                                    || referral_url.path().starts_with("/auth/"));
                            if !is_defguard_auth_route {
                                location
                                    .query_pairs_mut()
                                    .append_pair("r", referral_url.as_str());
                            }
                        } else {
                            debug!(
                                "Forwarded host {hostname} is outside the cookie domain, omitting referral URL"
                            );
                        }
                    } else {
                        warn!("Invalid forwarded host authority, omitting referral URL");
                    }
                }
                Err(err) => {
                    warn!("Failed to parse forwarded URL: {err}, omitting referral URL");
                }
            }
        }
    }
    debug!(
        referral_attached = location.query().is_some(),
        "Redirecting to login page"
    );
    Ok(ForwardAuthResponse::Redirect(location.to_string()))
}

fn is_forwarded_authority(host: &str) -> bool {
    if host.contains('@') {
        return false;
    }
    host.parse::<Authority>()
        .is_ok_and(|authority| !authority.host().is_empty())
}

fn is_host_allowed(host: &str, cookie_domain: &str) -> bool {
    let domain = cookie_domain.strip_prefix('.').unwrap_or(cookie_domain);
    if domain.is_empty() || domain.starts_with('.') {
        return false;
    }
    let host = host.to_ascii_lowercase();
    let domain = domain.to_ascii_lowercase();
    if is_ip_address(&domain) {
        return normalize_ip_address(&host) == normalize_ip_address(&domain);
    }
    if is_ip_address(&host) {
        return false;
    }
    host == domain || host.ends_with(&format!(".{domain}"))
}

fn is_ip_address(host: &str) -> bool {
    normalize_ip_address(host).parse::<IpAddr>().is_ok()
}

fn normalize_ip_address(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
}

#[cfg(test)]
mod tests {
    use axum::{
        extract::FromRequestParts,
        http::{HeaderValue, Request},
    };

    use super::{FORWARDED_PROTO, ForwardAuthHeaders, is_forwarded_authority, is_host_allowed};

    #[tokio::test]
    async fn test_invalid_forwarded_proto_is_not_treated_as_missing() {
        let mut request = Request::new(());
        request
            .headers_mut()
            .insert(FORWARDED_PROTO, HeaderValue::from_bytes(&[0xff]).unwrap());
        let (mut parts, _) = request.into_parts();
        let headers = ForwardAuthHeaders::from_request_parts(&mut parts, &())
            .await
            .unwrap();

        assert_eq!(headers.forwarded_proto.as_deref(), Some(""));
    }

    #[test]
    fn test_host_allowed_by_cookie_domain() {
        assert!(is_host_allowed("example.com", "example.com"));
        assert!(is_host_allowed("app.example.com", "example.com"));
        assert!(is_host_allowed("APP.Example.COM", ".example.com"));
        assert!(!is_host_allowed("otherexample.com", "example.com"));
        assert!(!is_host_allowed("evilexample.com", "example.com"));
        assert!(!is_host_allowed("evil.example.net", "example.com"));
        assert!(!is_host_allowed("example.com", ""));
    }

    #[test]
    fn test_ip_cookie_domain_requires_exact_match() {
        assert!(is_host_allowed("127.0.0.1", "127.0.0.1"));
        assert!(!is_host_allowed("app.127.0.0.1", "127.0.0.1"));
        assert!(is_host_allowed("[2001:db8::1]", "[2001:db8::1]"));
        assert!(is_host_allowed("[2001:db8::1]", "2001:db8::1"));
        assert!(!is_host_allowed("[2001:db8::2]", "[2001:db8::1]"));
    }

    #[test]
    fn test_forwarded_authority_rejects_non_authority_parts() {
        assert!(is_forwarded_authority("example.com"));
        assert!(is_forwarded_authority("example.com:8443"));
        assert!(!is_forwarded_authority("example.com/path"));
        assert!(!is_forwarded_authority("user@example.com"));
        assert!(!is_forwarded_authority("example.com?next=evil"));
    }
}
