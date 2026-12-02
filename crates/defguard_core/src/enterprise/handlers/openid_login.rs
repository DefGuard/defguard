use std::net::IpAddr;

use axum::{Json, extract::State, http::StatusCode};
use axum_extra::{
    TypedHeader,
    extract::{
        CookieJar, PrivateCookieJar,
        cookie::{Cookie, SameSite},
    },
    headers::UserAgent,
};
use base64::{Engine, prelude::BASE64_STANDARD};
#[cfg(feature = "openapi")]
use defguard_common::db::models::MFAInfo;
use defguard_common::{
    config::server_config,
    db::{
        Id,
        models::{Settings, settings::OpenIdUsernameHandling, user::User},
    },
};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet, EndpointNotSet,
    EndpointSet, IssuerUrl, Nonce, OAuth2TokenResponse, RedirectUrl, Scope,
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata, CoreUserInfoClaims},
};
use reqwest::Url;
use serde_json::json;
use sqlx::PgPool;
use time::Duration;
use tokio::sync::mpsc::UnboundedSender;

const COOKIE_MAX_AGE: Duration = Duration::days(1);
static CSRF_COOKIE_NAME: &str = "csrf";
static NONCE_COOKIE_NAME: &str = "nonce";
// The select_account prompt is not supported by all providers, most notably not by JumpCloud.
// Currently it's only enabled for Google, as it was tested to work there.
pub const SELECT_ACCOUNT_SUPPORTED_PROVIDERS: &[&str] = &["Google"];

use super::LicenseInfo;
#[cfg(feature = "openapi")]
use crate::handlers::ApiErrorResponse;
use crate::{
    appstate::AppState,
    enterprise::{
        client_assertion::{CLIENT_ASSERTION_TYPE, client_assertion},
        db::models::openid_provider::OpenIdProvider,
        directory_sync::{sync_user_groups_if_configured, user_in_directory_groups},
        ldap::utils::ldap_update_user_state,
        license::get_cached_license,
        limits::{get_counts, update_counts},
    },
    error::WebError,
    events::{ApiEvent, ApiEventType, ApiRequestContext},
    handlers::{
        ApiResponse, AuthResponse, ClientIpAddr, SESSION_COOKIE_NAME, SIGN_IN_COOKIE_NAME,
        auth::create_session,
        cookie_domain,
        mail::send_user_import_blocked_email,
        user::{MAX_USERNAME_CHARS, check_username},
    },
};

/// Prune the given username from illegal characters in accordance with the following rules:
///
/// To enable LDAP sync usernames need to avoid reserved characters.
/// Username requirements:
/// - 64 characters long
/// - only lowercase or uppercase latin alphabet letters (A-Z, a-z) and digits (0-9)
/// - starts with non-special character
/// - only special characters allowed: . - _
/// - no whitespaces
#[must_use]
pub fn prune_username(username: &str, handling: OpenIdUsernameHandling) -> String {
    let mut result = username.to_owned();

    // Go through the string and remove any non-alphanumeric characters at the beginning
    result = result
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .to_owned();

    let is_char_valid = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_';

    match handling {
        OpenIdUsernameHandling::RemoveForbidden => {
            result.retain(&is_char_valid);
        }
        OpenIdUsernameHandling::ReplaceForbidden => {
            result = result
                .chars()
                .map(|c| if is_char_valid(c) { c } else { '_' })
                .collect();
        }
        OpenIdUsernameHandling::PruneEmailDomain => {
            if let Some(at_index) = result.find('@') {
                result.truncate(at_index);
            }
            result = result
                .chars()
                .map(|c| if is_char_valid(c) { c } else { '_' })
                .collect();
        }
    }

    result.truncate(MAX_USERNAME_CHARS);
    result
}

fn reached_user_license_limit() -> Option<(u32, u32)> {
    let user_count = get_counts().user();
    let user_limit = get_cached_license()
        .as_ref()
        .and_then(|license| license.limits.as_ref().map(|limits| limits.users));
    user_limit
        .filter(|limit| user_count >= *limit)
        .map(|limit| (user_count, limit))
}

/// Create HTTP client and prevent following redirects
fn get_async_http_client() -> Result<reqwest::Client, WebError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| {
            error!("Failed to create HTTP client: {err}");
            WebError::Http(StatusCode::INTERNAL_SERVER_ERROR)
        })
}

async fn get_provider_metadata(url: &str) -> Result<CoreProviderMetadata, WebError> {
    let issuer_url = IssuerUrl::new(url.to_owned()).map_err(|err| {
        WebError::BadRequest(format!(
            "Failed to create issuer URL from the provided URL: {url}. Error details: {err}",
        ))
    })?;
    let async_http_client = get_async_http_client()?;
    // Discover the provider metadata based on a known base issuer URL.
    // The URL should be in the form of e.g. https://accounts.google.com.
    // The URL shouldn't contain the ".well-known" part – it will be added automatically.
    CoreProviderMetadata::discover_async(issuer_url, &async_http_client)
        .await
        .map_err(|err| {
            WebError::Authorization(format!(
                "Failed to discover provider metadata, make sure the URL is correct: {url}. \
                Error details: {err}",
            ))
        })
}

/// Build a state with optional embedded data. Useful for passing additional information around the
/// authentication flow.
pub fn build_state(state_data: Option<String>) -> CsrfToken {
    let csrf_token = CsrfToken::new_random();
    if let Some(data) = state_data {
        let combined = format!("{}.{data}", csrf_token.secret());
        let encoded = BASE64_STANDARD.encode(combined);
        CsrfToken::new(encoded)
    } else {
        csrf_token
    }
}

/// Extract the state data from the provided state.
#[must_use]
pub fn extract_state_data(state: &str) -> Option<String> {
    let decoded = BASE64_STANDARD.decode(state).ok()?;
    let decoded_str = String::from_utf8(decoded).ok()?;
    let result = decoded_str.split_once('.');
    if let Some((part1, part2)) = result {
        if part1.is_empty() {
            None
        } else {
            Some(part2.to_owned())
        }
    } else {
        None
    }
}

/// The OIDC MFA `state` payload: the opaque in-progress session token plus the `step_attempt_id`
/// the authorize URL was issued for. Serialized as `<token>.<step_attempt_id>`.
///
/// The enrollment flow shares `extract_state_data` but carries no nonce and no dot in its
/// payload, so this type is specific to the MFA flow.
#[derive(Clone, Debug, PartialEq)]
pub struct MfaOidcState {
    pub token: String,
    pub attempt_id: String,
}

impl MfaOidcState {
    /// Build the dotted `<token>.<step_attempt_id>` payload.
    #[must_use]
    pub fn build(token: &str, attempt_id: &str) -> String {
        format!("{token}.{attempt_id}")
    }

    /// Parse the dotted payload back into its parts. `None` when there is no separator or when
    /// either part is empty.
    #[must_use]
    pub fn parse(payload: &str) -> Option<Self> {
        let (token, attempt_id) = payload.split_once('.')?;
        if token.is_empty() || attempt_id.is_empty() {
            return None;
        }
        Some(Self {
            token: token.to_owned(),
            attempt_id: attempt_id.to_owned(),
        })
    }
}

/// Build OpenID Connect client.
/// `url`: redirect/callback URL
pub async fn make_oidc_client(
    url: Url,
    provider: &OpenIdProvider<Id>,
) -> Result<
    (
        ClientId,
        CoreClient<
            EndpointSet,
            EndpointNotSet,
            EndpointNotSet,
            EndpointNotSet,
            EndpointMaybeSet,
            EndpointMaybeSet,
        >,
    ),
    WebError,
> {
    let provider_metadata = get_provider_metadata(&provider.base_url).await?;
    let client_id = ClientId::new(provider.client_id.clone());
    // `user_from_claims` authenticates this provider with a client assertion, so the client
    // must carry no secret.
    let client_secret = provider
        .client_private_key
        .is_none()
        .then(|| ClientSecret::new(provider.client_secret.expose_secret().to_owned()));
    let core_client =
        CoreClient::from_provider_metadata(provider_metadata, client_id.clone(), client_secret)
            .set_redirect_uri(RedirectUrl::from_url(url));

    Ok((client_id, core_client))
}

/// What [`user_from_claims`] does when no user is linked to the identity's `sub`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimsUserResolution {
    /// Link the account matching the `email` claim, or create one. Writes to the database, and
    /// refuses when the provider explicitly reports the address as unverified.
    GetOrCreate,
    /// Refuse. For flows that re-verify an existing link and must not write.
    LookupOnly,
}

/// Get or create `User` from OpenID claims.
///
/// A `GetOrCreate` write is committed on `pool`, not in the caller's transaction, so it survives
/// the caller rejecting the request.
///
/// `ip_addr`/`user_agent`/`event_tx` are only used to emit an activity log event when account
/// creation is blocked by the license user limit; `LookupOnly` callers can pass `None`.
pub async fn user_from_claims(
    pool: &PgPool,
    nonce: Nonce,
    code: AuthorizationCode,
    callback_url: Url,
    ip_addr: Option<IpAddr>,
    user_agent: Option<&str>,
    event_tx: Option<&UnboundedSender<ApiEvent>>,
    resolution: ClaimsUserResolution,
) -> Result<User<Id>, WebError> {
    let Some(provider) = OpenIdProvider::get_current(pool).await? else {
        return Err(WebError::ObjectNotFound("OpenID provider not set".into()));
    };
    let (client_id, core_client) = make_oidc_client(callback_url, &provider).await?;
    let async_http_client = get_async_http_client()?;
    // Exchange code for ID token.
    let mut token_request = core_client.exchange_code(code).map_err(|err| {
        error!("Failed to exchange code for ID token: {err}");
        WebError::Http(StatusCode::INTERNAL_SERVER_ERROR)
    })?;
    if let (Some(cert), Some(key)) = (&provider.client_certificate, &provider.client_private_key) {
        let token_url = core_client.token_uri().ok_or_else(|| {
            error!("OpenID provider metadata has no token endpoint");
            WebError::Http(StatusCode::INTERNAL_SERVER_ERROR)
        })?;
        let assertion = client_assertion(
            &provider.client_id,
            cert,
            key.expose_secret(),
            token_url.as_str(),
        )
        .map_err(|err| {
            error!("Failed to sign OpenID client assertion: {err}");
            WebError::Http(StatusCode::INTERNAL_SERVER_ERROR)
        })?;
        token_request = token_request
            .add_extra_param("client_assertion_type", CLIENT_ASSERTION_TYPE)
            .add_extra_param("client_assertion", assertion);
    }
    let token_response = match token_request.request_async(&async_http_client).await {
        Ok(token) => token,
        Err(err) => {
            return Err(WebError::Authorization(format!(
                "Failed to exchange code for ID token; OpenID provider error: {err}"
            )));
        }
    };
    let Some(id_token) = token_response.extra_fields().id_token() else {
        return Err(WebError::Authorization(
            "Server did not return an ID token".to_owned(),
        ));
    };

    let access_token = token_response.access_token();

    // Verify ID token against the nonce value received in the callback.
    let token_verifier = core_client
        .id_token_verifier()
        .require_audience_match(false);
    // claims = user attributes
    let token_claims = match id_token.claims(&token_verifier, &nonce) {
        Ok(claims) => claims,
        Err(error) => {
            return Err(WebError::Authorization(format!(
                "Failed to verify ID token, error: {error:?}",
            )));
        }
    };
    // Custom `aud` (audience) verfication. According to OpenID specification:
    // "The Client MUST validate that the aud (audience) Claim contains its client_id value
    // registered at the Issuer identified by the iss (issuer) Claim as an audience. The ID
    // Token MUST be rejected if the ID Token does not list the Client as a valid audience,
    // or if it contains additional audiences not trusted by the Client."
    // But some providers, like Zitadel, send additional values in `aud`, so allow that.
    let audiences = token_claims.audiences();
    if !audiences.iter().any(|aud| **aud == *client_id) {
        return Err(WebError::Authorization(format!(
            "Invalid OpenID claims: 'aud' must contain '{}' (found audiences: {})",
            client_id.as_str(),
            audiences
                .iter()
                .map(|aud| aud.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    if audiences.len() > 1 {
        warn!(
            "OpenID claims: 'aud' should not contain these additional fields {}",
            audiences
                .iter()
                .filter(|&aud| **aud != *client_id)
                .map(|aud| aud.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    // Only email and username is required for user lookup and login
    let email = token_claims.email().ok_or(WebError::BadRequest(
        "Email not found in the information returned from provider. Make sure your provider is \
        configured correctly and that you have granted the necessary permissions to retrieve \
        such information."
            .into(),
    ))?;

    // Get the *sub* claim from the token.
    let sub = token_claims.subject().to_string();

    // Handle logging in or creating user.
    let user = if let Some(user) = User::find_by_sub(pool, &sub)
        .await
        .map_err(|err| WebError::Authorization(err.to_string()))?
    {
        debug!(
            "User {} is trying to log in using an OpenID provider.",
            user.username
        );
        // Make sure the user is not disabled
        if !user.is_active {
            debug!("User {} tried to log in, but is disabled", user.username);
            return Err(WebError::Authorization("User is disabled".into()));
        }
        user
    } else {
        if resolution == ClaimsUserResolution::LookupOnly {
            debug!(
                "No user is linked to this provider identity, and this flow does not link \
                accounts"
            );
            return Err(WebError::Authorization(
                "No account is linked to this OpenID identity".into(),
            ));
        }
        // Only an explicit `false` is rejected. Some providers omit `email_verified`.
        match token_claims.email_verified() {
            Some(false) => {
                warn!(
                    "OpenID login: provider reported email address {} as unverified, \
                    refusing to link or create an account",
                    email.as_str()
                );
                return Err(WebError::Authorization(
                    "Provider did not verify the email address".into(),
                ));
            }
            None => debug!(
                "OpenID login: provider sent no email_verified claim for {}, so the address \
                cannot be confirmed as belonging to this identity",
                email.as_str()
            ),
            Some(true) => {}
        }
        if let Some(mut user) = User::find_by_email(pool, email).await? {
            if !user.is_active {
                debug!("User {} tried to log in, but is disabled", user.username);
                return Err(WebError::Authorization("User is disabled".into()));
            }
            // User with the same email already exists, merge the accounts.
            info!(
                "User with email address {} is logging in through OpenID Connect for the \
                first time and we've found an existing account with the same email \
                address. Merging accounts.",
                user.email
            );
            user.openid_sub = Some(sub);
            user.save(pool).await?;
            user
        } else {
            let settings = Settings::get_current_settings();
            // Check if the user should be created, if doesn't exist (default: true).
            if !settings.openid_create_account {
                warn!(
                    "User with email address {} is trying to log in through OpenID Connect \
                    for the first time, but the account creation is disabled. An enrollment \
                    should be performed.",
                    email.as_str()
                );
                return Err(WebError::Authorization(
                    "User not found and the automatic account creation is disabled. \
                    Create the user or make sure they belong to an allowed LDAP synchronization group."
                        .into(),
                ));
            }

            // If user synchronization is enabled and limited to specific directory groups, only allow
            // creating accounts for users who are members of one of those groups.
            if provider.directory_sync_enabled
                && let Some(user_groups_filter) = provider
                    .directory_sync_user_groups
                    .as_ref()
                    .filter(|groups| !groups.is_empty())
            {
                let in_groups = user_in_directory_groups(pool, email, user_groups_filter)
                        .await
                        .map_err(|err| {
                            error!(
                                "Failed to check directory group membership of user with email address {} during OpenID account creation: {err}",
                                email.as_str()
                            );
                            WebError::Authorization(
                                "Failed to verify user's directory group membership".into(),
                            )
                        })?;
                if !in_groups {
                    warn!(
                            "User with email address {} is trying to log in for the first time but is not a member of any
                            directory groups configured for user synchronization. Blocking account creation.",
                            email.as_str()
                        );
                    return Err(WebError::UserGroupsNotSynced(
                            "User is not a member of any of the directory groups allowed for account creation".into(),
                        ));
                }
            }

            // Try to get the username from `preferred_username` claim.
            // If it's not there, extract it from email.
            let username = if let Some(username) = token_claims.preferred_username() {
                let username = username.as_str();
                debug!("Preferred username {username} found in the claims. Using the username.");
                username
            } else {
                debug!(
                    "Preferred username not found in the claims, extracting from email address."
                );
                // Extract the username from the email address
                let username = email.split('@').next().ok_or(WebError::BadRequest(
                    "Failed to extract username from email address".into(),
                ))?;
                debug!("Username extracted from email ({email:?}): {username})");
                username
            };

            let username = prune_username(username, settings.openid_username_handling);
            // Check if the username is valid just in case, not everything can be handled by the
            // pruning.
            check_username(&username)?;

            info!(
                "User {username} is logging in through OpenID Connect for the first time and \
                there is no account with the same email address ({}). Creating a new account.",
                email.as_str()
            );
            // Check if user with the same username already exists (usernames are unique).
            if User::find_by_username(pool, &username).await?.is_some() {
                return Err(WebError::Authorization(format!(
                    "User with username {username} already exists"
                )));
            }

            if let Some((user_count, limit)) = reached_user_license_limit() {
                // Details (username/email/counts) are recorded in the activity
                // log and admin notification email, but deliberately not
                // returned to the client, which only learns that it should
                // contact an administrator.
                error!(
                    "Skipping OpenID account creation for user {username} (email: {}) because \
                    license user limit has been reached ({user_count}/{limit})",
                    email.as_str()
                );
                if let Err(err) = send_user_import_blocked_email(pool).await {
                    error!(
                        "Failed to send user import blocked emails for OpenID login attempt: \
                        {err}"
                    );
                }
                if let Some(event_tx) = event_tx
                    && let Err(err) = event_tx.send(ApiEvent {
                        context: ApiRequestContext::new(
                            None::<Id>,
                            username.clone(),
                            ip_addr,
                            user_agent.unwrap_or_default().to_owned(),
                        ),
                        event: Box::new(ApiEventType::UserImportBlocked {
                            username: username.clone(),
                            email: email.as_str().to_owned(),
                            user_count,
                            limit,
                        }),
                    })
                {
                    error!(
                        "Failed to emit activity log event for blocked OpenID account \
                        creation: {err}"
                    );
                }
                return Err(WebError::LicenseLimitReached(
                    "Could not log in. Please contact your administrator.".to_owned(),
                ));
            }

            // Extract all necessary information from the token or call the userinfo endpoint.
            let given_name = token_claims
                .given_name()
                // `None` gets the default value from a localized claim.
                // Otherwise, it is required to pass a locale.
                .and_then(|claim| claim.get(None));
            let family_name = token_claims.family_name().and_then(|claim| claim.get(None));
            let phone = token_claims.phone_number();

            let userinfo_response: CoreUserInfoClaims;
            let (given_name, family_name, phone) =
                if let (Some(given_name), Some(family_name), phone) =
                    (given_name, family_name, phone)
                {
                    debug!("Given name and family name found in the claims for user {username}.");
                    (given_name, family_name, phone)
                } else {
                    debug!(
                        "Given name or family name not found in the claims for user {username}, \
                    trying to get them from the user info endpoint. Current values: \
                    given_name: {given_name:?}, family_name: {family_name:?}, phone: {phone:?}"
                    );

                    let async_http_client = get_async_http_client()?;

                    let retrieval_error = "Failed to retrieve given name and family name from \
                    provider's userinfo endpoint. Make sure you have configured your provider \
                    correctly and that you have granted the necessary permissions to retrieve \
                    such information from the token or the userinfo endpoint.";
                    userinfo_response = core_client
                        .user_info(access_token.clone(), Some(token_claims.subject().clone()))
                        .map_err(|err| {
                            error!(
                                "Failed to get family name and given name from provider's \
                            userinfo endpoint, they may not support this. Error details: {err}"
                            );
                            WebError::BadRequest(retrieval_error.into())
                        })?
                        .request_async(&async_http_client)
                        .await
                        .map_err(|err| {
                            error!(
                                "Failed to get family name and given name from provider's userinfo \
                            endpoint. Error details: {err}",
                            );
                            WebError::BadRequest(retrieval_error.into())
                        })?;

                    let claim_error = |claim_name: &str| {
                        format!(
                            "Failed to retrieve {claim_name} from provider's userinfo endpoint and \
                        the ID token.  Make sure you have configured your provider correctly \
                        and that you have granted the necessary permissions to retrieve such \
                        information from the token or the userinfo endpoint.",
                        )
                    };
                    let given_name = userinfo_response
                        .given_name()
                        .and_then(|claim| claim.get(None))
                        .ok_or(WebError::BadRequest(claim_error("given name")))?;
                    let family_name = userinfo_response
                        .family_name()
                        .and_then(|claim| claim.get(None))
                        .ok_or(WebError::BadRequest(claim_error("family name")))?;
                    let phone = userinfo_response.phone_number();

                    debug!(
                        "Given name and family name successfully retrieved from the user info \
                    endpoint for user {username}."
                    );

                    (given_name, family_name, phone)
                };

            let mut user = User::new(
                username.clone(),
                None,
                family_name.to_string(),
                given_name.to_string(),
                email.to_string(),
                phone.map(|v| v.to_string()),
            );
            user.openid_sub = Some(sub);
            user.save(pool).await?
        }
    };

    update_counts(pool).await?;
    Ok(user)
}

/// Start login through the external OpenID provider
///
/// Returns the provider authorization URL the user should be redirected to.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/api/v1/openid/auth_info",
    tag = "OpenID",
    responses(
        (status = 200, description = "Authorization URL of the external provider.", body = Object, example = json!({"url": "https://accounts.google.com/o/oauth2/v2/auth?client_id=...", "button_display_name": "Google", "provider_kind": "Google"})),
        (status = 403, description = "Requires an active enterprise license.", body = ApiErrorResponse, example = json!({"msg": "requires privileged access"})),
        (status = 404, description = "No external OpenID provider is configured.", body = ApiErrorResponse, example = json!({"msg": "OpenID provider not set"})),
        (status = 500, description = "Unable to build authorization URL.", body = ApiErrorResponse, example = json!({"msg": "Internal server error"})),
    ),
))]
pub async fn get_auth_info(
    _license: LicenseInfo,
    private_cookies: PrivateCookieJar,
    State(appstate): State<AppState>,
) -> Result<(PrivateCookieJar, ApiResponse), WebError> {
    let provider = OpenIdProvider::get_current(&appstate.pool).await?;
    let Some(provider) = provider else {
        return Err(WebError::ObjectNotFound("OpenID provider not set".into()));
    };

    let config = server_config();
    let settings = Settings::get_current_settings();
    let (_client_id, client) = make_oidc_client(settings.callback_url()?, &provider).await?;

    // Generate the redirect URL and the values needed later for callback authenticity verification
    let mut authorize_url_builder = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("email".into()))
        .add_scope(Scope::new("profile".into()));

    if SELECT_ACCOUNT_SUPPORTED_PROVIDERS
        .iter()
        .any(|&p| provider.name.eq_ignore_ascii_case(p))
    {
        authorize_url_builder =
            authorize_url_builder.add_prompt(openidconnect::core::CoreAuthPrompt::SelectAccount);
    }

    let (authorize_url, csrf_state, nonce) = authorize_url_builder.url();

    let mut nonce_cookie = Cookie::build((NONCE_COOKIE_NAME, nonce.secret().clone()))
        .path("/api/v1/openid/callback")
        .http_only(true)
        .same_site(SameSite::Strict)
        .secure(
            config
                .cookie_insecure
                .map_or(settings.cookie_secure()?, |insecure| !insecure),
        )
        .max_age(COOKIE_MAX_AGE);
    let mut csrf_cookie = Cookie::build((CSRF_COOKIE_NAME, csrf_state.secret().clone()))
        .path("/api/v1/openid/callback")
        .http_only(true)
        .same_site(SameSite::Strict)
        .secure(
            config
                .cookie_insecure
                .map_or(settings.cookie_secure()?, |insecure| !insecure),
        )
        .max_age(COOKIE_MAX_AGE);
    if let Some(cookie_domain) = cookie_domain() {
        nonce_cookie = nonce_cookie.domain(cookie_domain.clone());
        csrf_cookie = csrf_cookie.domain(cookie_domain);
    }
    let nonce_cookie = nonce_cookie.build();
    let csrf_cookie = csrf_cookie.build();
    let private_cookies = private_cookies.add(nonce_cookie).add(csrf_cookie);

    Ok((
        private_cookies,
        ApiResponse::new(
            json!({"url": authorize_url, "button_display_name": provider.display_name, "provider_kind": provider.kind}),
            StatusCode::OK,
        ),
    ))
}

#[derive(Deserialize)]
pub struct AuthenticationResponse {
    code: AuthorizationCode,
    state: CsrfToken,
}

/// Finish login through the external OpenID provider
///
/// Exchanges the authorization code for tokens and creates a defguard session.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/api/v1/openid/callback",
    tag = "OpenID",
    request_body = Object,
    responses(
        (status = 200, description = "User authenticated.", body = AuthResponse,
            headers(
                ("Set-Cookie" = String, description = "`defguard_session` cookie."),
            ),
        ),
        (status = 201, description = "A second authentication factor is required. Verify one of the listed methods with the matching `/api/v1/auth/{method}` endpoint.", body = MFAInfo,
            headers(
                ("Set-Cookie" = String, description = "`defguard_session` cookie of a not fully authenticated session."),
            ),
        ),
        (status = 400, description = "Invalid callback payload.", body = ApiErrorResponse, example = json!({"msg": "Invalid state"})),
        (status = 401, description = "CSRF token mismatch or missing nonce cookie.", body = ApiErrorResponse, example = json!({"msg": "State mismatch"})),
        (status = 403, description = "Requires an active enterprise license.", body = ApiErrorResponse, example = json!({"msg": "requires privileged access"})),
        (status = 500, description = "Unable to finish external login.", body = ApiErrorResponse, example = json!({"msg": "Internal server error"})),
    ),
))]
pub async fn auth_callback(
    _license: LicenseInfo,
    cookies: CookieJar,
    mut private_cookies: PrivateCookieJar,
    user_agent: TypedHeader<UserAgent>,
    ClientIpAddr(ip_addr): ClientIpAddr,
    State(appstate): State<AppState>,
    Json(payload): Json<AuthenticationResponse>,
) -> Result<(CookieJar, PrivateCookieJar, ApiResponse), WebError> {
    debug!("Auth callback received, logging in user...");

    // Get the nonce and CSRF cookies, we need them to verify the callback
    let cookie_nonce = private_cookies
        .get(NONCE_COOKIE_NAME)
        .ok_or(WebError::Authorization("Nonce cookie not found".into()))?
        .value_trimmed()
        .to_owned();
    let cookie_csrf = private_cookies
        .get(CSRF_COOKIE_NAME)
        .ok_or(WebError::BadRequest("CSRF cookie not found".into()))?
        .value_trimmed()
        .to_owned();

    // Verify the CSRF token
    if payload.state.secret() != &cookie_csrf {
        return Err(WebError::Authorization("CSRF token mismatch".into()));
    }

    private_cookies = private_cookies
        .remove(Cookie::from(NONCE_COOKIE_NAME))
        .remove(Cookie::from(CSRF_COOKIE_NAME));

    let config = server_config();
    let settings = Settings::get_current_settings();
    let mut user = user_from_claims(
        &appstate.pool,
        Nonce::new(cookie_nonce),
        payload.code,
        settings.callback_url()?,
        Some(ip_addr),
        Some(user_agent.as_str()),
        Some(&appstate.event_tx),
        // Web login is where a user first becomes linked to the provider.
        ClaimsUserResolution::GetOrCreate,
    )
    .await?;

    let (session, user_info, mfa_info) =
        create_session(&appstate.pool, ip_addr, user_agent.as_str(), &mut user).await?;

    let timeout = Settings::get_current_settings().authentication_timeout();
    let max_age = Duration::try_from(timeout).map_err(|err| {
        error!("Failed to convert authentication timeout for cookie max-age: {err}");
        WebError::Http(StatusCode::INTERNAL_SERVER_ERROR)
    })?;
    let mut auth_cookie = Cookie::build((SESSION_COOKIE_NAME, session.id))
        .path("/")
        .http_only(true)
        .secure(
            config
                .cookie_insecure
                .map_or(settings.cookie_secure()?, |insecure| !insecure),
        )
        .same_site(SameSite::Lax)
        .max_age(max_age);
    if let Some(cookie_domain) = cookie_domain() {
        auth_cookie = auth_cookie.domain(cookie_domain);
    }
    let cookies = cookies.add(auth_cookie);

    // The user may not yet be authorized (pre-MFA), but syncing their groups should be fine here,
    // since he already managed to login through the provider. Currently, there is no other way to
    // sync the groups for the MFA enabled user logging in through the provider without firing it on
    // every login attempt, even for standard, non-provider users.
    if let Err(err) = sync_user_groups_if_configured(
        &user,
        &appstate.pool,
        &appstate.gateway_tx,
        &appstate.ldap_tx,
        &appstate.dirsync_tx,
    )
    .await
    {
        error!(
            "Failed to sync user groups for user {} with the directory while the user was trying \
            to login in through an external provider: {err}",
            user.username
        );
    } else {
        ldap_update_user_state(
            &mut user,
            &appstate.pool,
            &appstate.gateway_tx,
            &appstate.ldap_tx,
        )
        .await;
    }

    if let Some(mfa_info) = mfa_info {
        return Ok((
            cookies,
            private_cookies,
            ApiResponse::json(mfa_info, StatusCode::CREATED),
        ));
    }

    if let Some(user_info) = user_info {
        let url = if let Some(openid_cookie) = private_cookies.get(SIGN_IN_COOKIE_NAME) {
            debug!("Found OpenID session cookie, returning the redirect URL stored in it.");
            let url = openid_cookie.value().to_owned();
            private_cookies = private_cookies.remove(openid_cookie);
            Some(url)
        } else {
            debug!("No OpenID session found, proceeding with login to Defguard.");
            None
        };

        Ok((
            cookies,
            private_cookies,
            ApiResponse::json(
                AuthResponse {
                    user: user_info,
                    url,
                },
                StatusCode::OK,
            ),
        ))
    } else {
        unimplemented!("Impossible to get here");
    }
}

#[cfg(test)]
mod test {
    use std::{
        net::Ipv4Addr,
        sync::{Arc, RwLock, atomic::AtomicBool},
    };

    use axum::http::HeaderMap;
    use axum_extra::extract::cookie::Key;
    use defguard_common::{
        config::{DefGuardConfig, SERVER_CONFIG},
        db::{
            models::{group::Group, settings::initialize_current_settings},
            setup_pool,
        },
    };
    use openidconnect::{
        AccessToken, Audience, AuthUrl, EmptyAdditionalClaims, EmptyAdditionalProviderMetadata,
        EmptyExtraTokenFields, EndUserEmail, JsonWebKeySetUrl, PrivateSigningKey, ResponseTypes,
        StandardClaims, SubjectIdentifier, TokenUrl,
        core::{
            CoreIdToken, CoreIdTokenClaims, CoreIdTokenFields, CoreJsonWebKeySet,
            CoreJwsSigningAlgorithm, CoreResponseType, CoreSubjectIdentifierType,
            CoreTokenResponse, CoreTokenType,
        },
    };
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use time::{OffsetDateTime, SignedDuration};
    use tokio::sync::{broadcast, mpsc};
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::{
        enterprise::{
            db::models::openid_provider::{
                DirectorySyncTarget, DirectorySyncUserBehavior, OpenIdProviderKind,
            },
            license::{License, LicenseTier, SupportType, set_cached_license},
            limits::{Counts, set_counts},
        },
        grpc::proto::enterprise::license::LicenseLimits,
        handlers::openid_flow::oidc_time,
    };

    #[test]
    fn test_prune_username() {
        // Test RemoveForbidden handling
        let handling_remove = OpenIdUsernameHandling::RemoveForbidden;
        assert_eq!(prune_username("zenek", handling_remove), "zenek");
        assert_eq!(prune_username("zenek34", handling_remove), "zenek34");
        assert_eq!(prune_username("zenek@34", handling_remove), "zenek34");
        assert_eq!(prune_username("first.last", handling_remove), "first.last");
        assert_eq!(prune_username("__zenek__", handling_remove), "zenek__");
        assert_eq!(prune_username("zenek?", handling_remove), "zenek");
        assert_eq!(prune_username("zenek!", handling_remove), "zenek");
        assert_eq!(
            prune_username(
                "averylongnameeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
                handling_remove
            ),
            "averylongnameeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
        );
        assert_eq!(prune_username("", handling_remove), "");
        assert_eq!(prune_username("!@#$%^&*()", handling_remove), "");
        assert_eq!(prune_username("!zenek", handling_remove), "zenek");
        assert_eq!(prune_username("...zenek", handling_remove), "zenek");

        // Test ReplaceForbidden handling
        let handling_replace = OpenIdUsernameHandling::ReplaceForbidden;
        assert_eq!(prune_username("zenek", handling_replace), "zenek");
        assert_eq!(prune_username("zenek34", handling_replace), "zenek34");
        assert_eq!(prune_username("zenek@34", handling_replace), "zenek_34");
        assert_eq!(prune_username("first.last", handling_replace), "first.last");
        assert_eq!(prune_username("__zenek__", handling_replace), "zenek__");
        assert_eq!(prune_username("zenek?", handling_replace), "zenek_");
        assert_eq!(prune_username("zenek!", handling_replace), "zenek_");
        assert_eq!(
            prune_username(
                "averylongnameeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
                handling_replace
            ),
            "averylongnameeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
        );

        // Test PruneEmailDomain handling
        let handling_prune_email = OpenIdUsernameHandling::PruneEmailDomain;
        assert_eq!(
            prune_username("zenek@example.com", handling_prune_email),
            "zenek"
        );
        assert_eq!(
            prune_username("user.name@domain.org", handling_prune_email),
            "user.name"
        );
        assert_eq!(
            prune_username("invalid!chars!@domain.com", handling_prune_email),
            "invalid_chars_"
        );
        assert_eq!(
            prune_username("multiple@at@domain.com", handling_prune_email),
            "multiple"
        );
        assert_eq!(
            prune_username(
                "averylongnameeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee@domain.com",
                handling_prune_email
            ),
            "averylongnameeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
        );
    }

    #[test]
    fn test_state_build_and_extract() {
        // without data
        let token = build_state(None);
        let decoded = BASE64_STANDARD.decode(token.secret());
        // not base64 encoded
        assert!(decoded.is_err());
        assert_ne!(token.secret(), "");

        // with data
        let data = "somedata".to_owned();
        let token = build_state(Some(data.clone()));
        let decoded = BASE64_STANDARD.decode(token.secret());
        assert!(decoded.is_ok());
        let decoded_str = String::from_utf8(decoded.unwrap()).unwrap();
        let (csrf, state_data) = decoded_str.split_once('.').unwrap();
        assert_ne!(csrf, "");
        assert_eq!(state_data, data);

        // valid
        let data = "my_state_data".to_owned();
        let token = build_state(Some(data.clone()));
        let extracted = extract_state_data(token.secret());
        assert_eq!(extracted, Some(data));

        // invalid base64
        let extracted = extract_state_data("not_base64!!");
        assert_eq!(extracted, None);

        // no dot
        let encoded = BASE64_STANDARD.encode("no_dot_here");
        let extracted = extract_state_data(&encoded);
        assert_eq!(extracted, None);

        // empty first part
        let encoded = BASE64_STANDARD.encode(".somedata");
        let extracted = extract_state_data(&encoded);
        assert_eq!(extracted, None);

        // empty second part
        let encoded = BASE64_STANDARD.encode("csrf.");
        let extracted = extract_state_data(&encoded);
        assert_eq!(extracted, Some(String::new()));

        // multiple dots
        let encoded = BASE64_STANDARD.encode("csrf.data.with.dots");
        let extracted = extract_state_data(&encoded);
        assert_eq!(extracted, Some("data.with.dots".to_owned()));
    }

    #[test]
    fn test_state_round_trips_mfa_attempt_id() {
        // The MFA flow's state data is "<token>.<step_attempt_id>". The dotted payload must
        // survive build_state -> extract_state_data and split back into its two fields.
        let data = MfaOidcState::build("opaque-token", "attempt-id-123");
        let state = build_state(Some(data.clone()));
        let extracted = extract_state_data(state.secret());
        assert_eq!(extracted.as_deref(), Some(data.as_str()));
        let parsed = MfaOidcState::parse(&extracted.unwrap()).unwrap();
        assert_eq!(parsed.token, "opaque-token");
        assert_eq!(parsed.attempt_id, "attempt-id-123");

        // An enrollment-shaped state carries no attempt id and must round-trip unchanged.
        let enrollment = "enrollment-token";
        let state = build_state(Some(enrollment.to_owned()));
        assert_eq!(
            extract_state_data(state.secret()),
            Some(enrollment.to_owned())
        );
    }

    #[test]
    fn test_reached_user_license_limit_reached() {
        set_counts(Counts::new(2, 0, 0, 0));
        let license = License::new(
            "test".to_owned(),
            false,
            None,
            Some(LicenseLimits {
                users: 2,
                devices: 100,
                locations: 100,
                network_devices: Some(100),
            }),
            None,
            LicenseTier::Business,
            SupportType::Basic,
            Vec::new(),
        );
        set_cached_license(Some(license));

        assert_eq!(reached_user_license_limit(), Some((2, 2)));
    }

    #[test]
    fn test_reached_user_license_limit_not_reached() {
        set_counts(Counts::new(1, 0, 0, 0));
        let license = License::new(
            "test".to_owned(),
            false,
            None,
            Some(LicenseLimits {
                users: 2,
                devices: 100,
                locations: 100,
                network_devices: Some(100),
            }),
            None,
            LicenseTier::Business,
            SupportType::Basic,
            Vec::new(),
        );
        set_cached_license(Some(license));

        assert_eq!(reached_user_license_limit(), None);
    }

    #[test]
    fn test_reached_user_license_limit_unlimited() {
        set_counts(Counts::new(100, 0, 0, 0));
        let license = License::new(
            "test".to_owned(),
            false,
            None,
            None,
            None,
            LicenseTier::Business,
            SupportType::Basic,
            Vec::new(),
        );
        set_cached_license(Some(license));

        assert_eq!(reached_user_license_limit(), None);
    }

    const TEST_CLIENT_ID: &str = "client_id";
    const TEST_NONCE: &str = "test_nonce";
    const TEST_CSRF: &str = "test_csrf";
    const TEST_SUB: &str = "test_sub";

    async fn make_mock_provider_server(email: &str) -> MockServer {
        let server = MockServer::start().await;
        let issuer = IssuerUrl::new(server.uri()).unwrap();
        let signing_key = Settings::get_current_settings()
            .openid_key_required()
            .unwrap();

        let metadata = CoreProviderMetadata::new(
            issuer.clone(),
            AuthUrl::new(format!("{}/authorize", server.uri())).unwrap(),
            JsonWebKeySetUrl::new(format!("{}/jwks", server.uri())).unwrap(),
            vec![ResponseTypes::new(vec![CoreResponseType::Code])],
            vec![CoreSubjectIdentifierType::Public],
            vec![CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256],
            EmptyAdditionalProviderMetadata {},
        )
        .set_token_endpoint(Some(
            TokenUrl::new(format!("{}/token", server.uri())).unwrap(),
        ));

        let issue_time = OffsetDateTime::now_utc();
        let id_token = CoreIdToken::new(
            CoreIdTokenClaims::new(
                issuer,
                vec![Audience::new(TEST_CLIENT_ID.to_owned())],
                oidc_time(issue_time + SignedDuration::hours(1)),
                oidc_time(issue_time),
                StandardClaims::new(SubjectIdentifier::new(TEST_SUB.to_owned()))
                    .set_email(Some(EndUserEmail::new(email.to_owned()))),
                EmptyAdditionalClaims {},
            )
            .set_nonce(Some(Nonce::new(TEST_NONCE.to_owned()))),
            &signing_key,
            CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            None,
            None,
        )
        .unwrap();
        let token_response = CoreTokenResponse::new(
            AccessToken::new("access_token".to_owned()),
            CoreTokenType::Bearer,
            CoreIdTokenFields::new(Some(id_token), EmptyExtraTokenFields {}),
        );

        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(metadata))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/jwks"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(CoreJsonWebKeySet::new(vec![
                    signing_key.as_verification_key(),
                ])),
            )
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(token_response))
            .mount(&server)
            .await;

        server
    }

    fn make_app_state(pool: PgPool, key: Key) -> AppState {
        let (webhook_tx, webhook_rx) = mpsc::unbounded_channel();
        let (gateway_tx, _gateway_rx) = mpsc::unbounded_channel();
        let (web_reload_tx, _web_reload_rx) = broadcast::channel(8);
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let (ldap_tx, _ldap_rx) = mpsc::unbounded_channel();
        let (dirsync_tx, _dirsync_rx) = mpsc::unbounded_channel();
        let (proxy_control_tx, _proxy_control_rx) = mpsc::channel(10);

        AppState::new(
            pool,
            webhook_tx,
            webhook_rx,
            gateway_tx,
            web_reload_tx,
            key,
            event_tx,
            ldap_tx,
            dirsync_tx,
            Arc::new(RwLock::default()),
            proxy_control_tx,
            Arc::new(AtomicBool::new(false)),
        )
    }

    /// Log a user belonging to a single locally managed group in through an external OpenID
    /// provider configured with the given directory sync target. The mock directory reports the
    /// user as a member of "group1" only, so a sync that runs replaces the local group.
    async fn login_with_sync_target(
        pool: &PgPool,
        target: DirectorySyncTarget,
    ) -> (User<Id>, Group<Id>) {
        // Group sync is a business feature and its licence gate is compiled into test builds,
        // so without a licence `sync_user_groups_if_configured` returns without syncing.
        set_cached_license(Some(License::new(
            "test".to_owned(),
            false,
            None,
            None,
            None,
            LicenseTier::Business,
            SupportType::Basic,
            Vec::new(),
        )));

        let _ = SERVER_CONFIG.set(DefGuardConfig::new_test_config());
        Settings::initialize_runtime_defaults(pool).await.unwrap();
        initialize_current_settings(pool).await.unwrap();

        let user = User::new(
            "testuser",
            None,
            "LastName",
            "FirstName",
            "testuser@email.com",
            None,
        )
        .save(pool)
        .await
        .unwrap();
        let local_group = Group::new("localgroup").save(pool).await.unwrap();
        user.add_to_group(pool, &local_group).await.unwrap();

        let provider_server = make_mock_provider_server(&user.email).await;
        // The provider name selects the directory sync client, "Test" is the mock one.
        OpenIdProvider::new(
            "Test".to_owned(),
            provider_server.uri(),
            OpenIdProviderKind::Custom,
            TEST_CLIENT_ID.to_owned(),
            "client_secret".to_owned().into(),
            None,
            None,
            None,
            None,
            true,
            60,
            DirectorySyncUserBehavior::Keep,
            DirectorySyncUserBehavior::Keep,
            target,
            None,
            None,
            Vec::new(),
            None,
            false,
            false,
            None,
        )
        .save(pool)
        .await
        .unwrap();

        let key = Key::generate();
        let private_cookies = PrivateCookieJar::from_headers(&HeaderMap::new(), key.clone())
            .add(Cookie::new(NONCE_COOKIE_NAME, TEST_NONCE))
            .add(Cookie::new(CSRF_COOKIE_NAME, TEST_CSRF));

        let _response = auth_callback(
            LicenseInfo { valid: true },
            CookieJar::from_headers(&HeaderMap::new()),
            private_cookies,
            TypedHeader(UserAgent::from_static("test")),
            ClientIpAddr(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            State(make_app_state(pool.clone(), key)),
            Json(AuthenticationResponse {
                code: AuthorizationCode::new("code".to_owned()),
                state: CsrfToken::new(TEST_CSRF.to_owned()),
            }),
        )
        .await
        .unwrap();

        (user, local_group)
    }

    // Logging in through an external OpenID provider used to sync the user's groups regardless of
    // the configured directory sync target, wiping locally managed group assignments when the
    // target was set to users only.
    #[sqlx::test]
    async fn test_login_keeps_groups_when_sync_target_is_users(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;
        let (user, local_group) = login_with_sync_target(&pool, DirectorySyncTarget::Users).await;

        let user_groups = user.member_of(&pool).await.unwrap();
        assert_eq!(user_groups.len(), 1);
        assert_eq!(user_groups[0].id, local_group.id);
    }

    #[sqlx::test]
    async fn test_login_syncs_groups_when_sync_target_is_all(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;
        let (user, _) = login_with_sync_target(&pool, DirectorySyncTarget::All).await;

        let user_groups = user.member_of(&pool).await.unwrap();
        assert_eq!(user_groups.len(), 1);
        assert_eq!(user_groups[0].name, "group1");
    }

    #[sqlx::test]
    async fn test_login_syncs_groups_when_sync_target_is_groups(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;
        let (user, _) = login_with_sync_target(&pool, DirectorySyncTarget::Groups).await;

        let user_groups = user.member_of(&pool).await.unwrap();
        assert_eq!(user_groups.len(), 1);
        assert_eq!(user_groups[0].name, "group1");
    }
}
