use axum::{extract::State, http::StatusCode};
use defguard_common::db::models::{ActiveWizard, User, Wizard};
use serde::Serialize;

use super::{ApiResponse, ApiResult, cookie_domain};
#[cfg(feature = "openapi")]
use crate::handlers::ApiErrorResponse;
use crate::{appstate::AppState, auth::SessionExtractor, error::WebError};

#[derive(Serialize)]
struct SessionInfoResponse {
    authorized: bool,
    is_admin: bool,
    active_wizard: Option<ActiveWizard>,
    username: Option<String>,
    cookie_domain: Option<String>,
}

/// Get information about the current session
///
/// The payload tells whether a valid session is present.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/api/v1/session-info",
    tag = "system",
    responses(
        (status = 200, description = "Session information.", body = Object, example = json!({
            "authorized": true,
            "is_admin": true,
            "active_wizard": null,
            "username": "admin",
            "cookie_domain": "example.com"
        })),
        (status = 500, description = "Unable to get session information.", body = ApiErrorResponse, example = json!({"msg": "Internal server error"})),
    ),
))]
pub async fn get_session_info(
    State(appstate): State<AppState>,
    session: Result<SessionExtractor, WebError>,
) -> ApiResult {
    let pool = &appstate.pool;
    let cookie_domain = cookie_domain();
    let wizard = Wizard::get(pool).await?;
    let active_wizard = if wizard.completed {
        None
    } else {
        Some(wizard.active_wizard)
    };

    let Ok(SessionExtractor(session)) = session else {
        return Ok(ApiResponse::json(
            SessionInfoResponse {
                authorized: false,
                is_admin: false,
                active_wizard,
                username: None,
                cookie_domain,
            },
            StatusCode::OK,
        ));
    };

    let Some(user) = User::find_by_id(pool, session.user_id).await? else {
        return Ok(ApiResponse::json(
            SessionInfoResponse {
                authorized: false,
                is_admin: false,
                active_wizard,
                username: None,
                cookie_domain,
            },
            StatusCode::OK,
        ));
    };

    let user_admin = user.is_admin(pool).await?;

    Ok(ApiResponse::json(
        SessionInfoResponse {
            authorized: true,
            is_admin: user_admin,
            active_wizard,
            username: Some(user.username),
            cookie_domain,
        },
        StatusCode::OK,
    ))
}
