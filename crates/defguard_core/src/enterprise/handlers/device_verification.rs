use axum::{
    extract::{Path, State},
    http::StatusCode,
};
use defguard_common::time_utils::now_naive_utc;
use defguard_common::{
    db::{
        Id,
        models::{
            Device, DeviceType,
            device_verification::{
                DEVICE_VERIFICATION_CODE_PERIOD, DeviceVerification, DeviceVerificationOutcome,
                DeviceVerificationState,
            },
        },
    },
    types::proxy::ProxyControlMessage,
};
use serde::Serialize;
use sqlx::PgConnection;
use time::PrimitiveDateTime;

use super::EnterpriseTier;
use crate::{
    appstate::AppState,
    auth::{AdminRole, SessionInfo},
    error::WebError,
    events::{ApiEvent, ApiEventType, ApiRequestContext},
    handlers::{ApiResponse, ApiResult},
};

#[derive(Debug, Serialize)]
pub(crate) struct DeviceVerificationResponse {
    pub session_id: Id,
    pub device_id: Id,
    pub code: String,
    pub code_expires_in: u64,
    pub code_period: u64,
    #[serde(with = "defguard_common::time_utils::serde_naive")]
    pub created_at: PrimitiveDateTime,
    #[serde(with = "defguard_common::time_utils::serde_naive")]
    pub expires_at: PrimitiveDateTime,
}

async fn find_user_device(conn: &mut PgConnection, device_id: Id) -> Result<Device<Id>, WebError> {
    let device = Device::find_by_id(&mut *conn, device_id)
        .await?
        .ok_or_else(|| WebError::ObjectNotFound(format!("device id {device_id} not found")))?;
    if device.device_type != DeviceType::User {
        return Err(WebError::BadRequest(format!(
            "device id {device_id} is not a user device"
        )));
    }
    Ok(device)
}

impl DeviceVerificationResponse {
    fn new(verification: &DeviceVerification<Id>) -> Self {
        let code = verification.current_code();
        Self {
            session_id: verification.id,
            device_id: verification.device_id,
            code: code.code,
            code_expires_in: code.expires_in,
            code_period: DEVICE_VERIFICATION_CODE_PERIOD,
            created_at: verification.created_at,
            expires_at: verification.expires_at,
        }
    }
}

/// Tells every connected Edge about an administrator's decision, so it can answer clients waiting
/// on the session. Best effort, Edge asks for the status again after reconnecting.
pub(crate) async fn broadcast_verification_resolved(
    appstate: &AppState,
    verification: DeviceVerification<Id>,
) {
    let session_id = verification.id;
    if let Err(err) = appstate
        .proxy_control_tx
        .send(ProxyControlMessage::BroadcastDeviceVerificationResolved(
            verification,
        ))
        .await
    {
        error!("Failed to broadcast the outcome of device verification {session_id}: {err}");
    }
}

/// Returns the active verification of the device, starting a new one if there is none.
pub(crate) async fn start_device_verification(
    _role: AdminRole,
    _license: EnterpriseTier,
    session: SessionInfo,
    context: ApiRequestContext,
    Path(device_id): Path<Id>,
    State(appstate): State<AppState>,
) -> ApiResult {
    let username = &session.user.username;
    debug!("User {username} requested verification of device {device_id}");
    let mut conn = appstate.pool.acquire().await?;
    let device = find_user_device(&mut conn, device_id).await?;
    let Some((verification, created)) = DeviceVerification::new(device.id, Some(session.user.id))
        .start_or_get(&mut conn)
        .await?
    else {
        return Err(WebError::BadRequest(format!(
            "device id {device_id} is blocked"
        )));
    };

    if created {
        let owner = device.get_owner(&mut *conn).await?;
        info!(
            "User {username} started verification of device {}({}) owned by user {}",
            device.name, device.id, owner.username
        );
        appstate.emit_event(ApiEvent {
            context,
            event: Box::new(ApiEventType::UserDeviceVerificationStarted { owner, device }),
        })?;
    }

    Ok(ApiResponse::json(
        DeviceVerificationResponse::new(&verification),
        StatusCode::OK,
    ))
}

/// Returns the current code of the given session without starting a new one, so a refreshing
/// administrator view learns that its session ended instead of silently replacing it.
pub(crate) async fn get_device_verification(
    _role: AdminRole,
    _license: EnterpriseTier,
    Path((device_id, session_id)): Path<(Id, Id)>,
    State(appstate): State<AppState>,
) -> ApiResult {
    let mut conn = appstate.pool.acquire().await?;
    let device = find_user_device(&mut conn, device_id).await?;
    let verification = DeviceVerification::find_for_device(&mut *conn, session_id, device.id)
        .await?
        .filter(|verification| {
            verification.state_at(now_naive_utc()) == DeviceVerificationState::Pending
        })
        .ok_or_else(|| {
            WebError::ObjectNotFound(format!(
                "no active verification session {session_id} for device id {device_id}"
            ))
        })?;

    Ok(ApiResponse::json(
        DeviceVerificationResponse::new(&verification),
        StatusCode::OK,
    ))
}

pub(crate) async fn cancel_device_verification(
    _role: AdminRole,
    _license: EnterpriseTier,
    session: SessionInfo,
    context: ApiRequestContext,
    Path(device_id): Path<Id>,
    State(appstate): State<AppState>,
) -> ApiResult {
    let username = &session.user.username;
    debug!("User {username} cancelling verification of device {device_id}");
    let mut conn = appstate.pool.acquire().await?;
    let device = find_user_device(&mut conn, device_id).await?;
    let Some(verification) = DeviceVerification::resolve_active_for_device(
        &mut *conn,
        device.id,
        DeviceVerificationOutcome::Cancelled,
    )
    .await?
    else {
        return Err(WebError::ObjectNotFound(format!(
            "no active verification for device id {device_id}"
        )));
    };
    broadcast_verification_resolved(&appstate, verification).await;

    let owner = device.get_owner(&mut *conn).await?;
    info!(
        "User {username} cancelled verification of device {}({}) owned by user {}",
        device.name, device.id, owner.username
    );
    appstate.emit_event(ApiEvent {
        context,
        event: Box::new(ApiEventType::UserDeviceVerificationCancelled { owner, device }),
    })?;

    Ok(ApiResponse::default())
}
