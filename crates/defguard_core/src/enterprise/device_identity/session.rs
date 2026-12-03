use defguard_common::db::{
    Id,
    models::{Device, Settings, device_identity::DeviceAttestationStatus},
};
use sqlx::{PgConnection, PgPool};
use time::PrimitiveDateTime;
use tonic::Status;

use super::{challenge_data::session_deadline, database_error};
use crate::{
    db::models::enrollment::{ENROLLMENT_TOKEN_TYPE, Token},
    enterprise::db::models::device_identity::{DeviceAttestationState, DeviceIdentity},
};

/// Rechecks authorization because verification ran outside the transaction.
/// Consumes the challenge and changes `NotAttested` to `AttestationFailed` atomically.
pub(super) async fn record_attestation_failure(
    pool: &PgPool,
    enrollment: &Token,
    device: &Device<Id>,
    state: &DeviceAttestationState,
) -> Result<(), Status> {
    let mut transaction = pool.begin().await.map_err(database_error)?;
    lock_attestation_session(&mut transaction, enrollment, device).await?;
    if !state
        .consume(&mut *transaction)
        .await
        .map_err(database_error)?
    {
        return Err(Status::failed_precondition(
            "attestation challenge expired, changed or was already consumed",
        ));
    }
    sqlx::query!(
        "UPDATE device SET attestation_status = $1, attested_at = NULL \
         WHERE id = $2 AND attestation_status = $3",
        DeviceAttestationStatus::AttestationFailed as DeviceAttestationStatus,
        device.id,
        DeviceAttestationStatus::NotAttested as DeviceAttestationStatus,
    )
    .execute(&mut *transaction)
    .await
    .map_err(database_error)?;
    transaction.commit().await.map_err(database_error)
}

struct Authorization {
    user_id: Id,
    used_at: Option<PrimitiveDateTime>,
    token_type: Option<String>,
    is_active: bool,
}

/// Rechecks authorization and locks the token, user, and device against concurrent changes.
/// Call within the transaction that writes the challenge or attestation result.
pub(super) async fn lock_attestation_session(
    connection: &mut PgConnection,
    enrollment: &Token,
    device: &Device<Id>,
) -> Result<PrimitiveDateTime, Status> {
    // Lock the token and user while checking that the original session still belongs
    // to an active user. The token ID alone would not detect a changed session.
    let authorization = sqlx::query_as!(
        Authorization,
        "SELECT token.user_id, token.used_at, token.token_type, \"user\".is_active \
         FROM token JOIN \"user\" ON \"user\".id = token.user_id WHERE token.id = $1 \
         FOR UPDATE OF token FOR SHARE OF \"user\"",
        &enrollment.id,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database_error)?
    .ok_or_else(|| Status::unauthenticated("enrollment session not found"))?;
    if authorization.token_type.as_deref() != Some(ENROLLMENT_TOKEN_TYPE) {
        return Err(Status::permission_denied("invalid enrollment token type"));
    }
    if authorization.user_id != enrollment.user_id || authorization.used_at != enrollment.used_at {
        return Err(Status::unauthenticated("enrollment session has changed"));
    }
    if !authorization.is_active {
        return Err(Status::permission_denied("user is disabled"));
    }

    // Serialize writes for this device, then compare its locked state with the request.
    // The WireGuard key is part of the signed context, so a change invalidates it.
    let locked = sqlx::query_scalar!("SELECT id FROM device WHERE id = $1 FOR UPDATE", device.id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(database_error)?;
    if locked.is_none() {
        return Err(Status::not_found("device not found"));
    }
    let current = Device::find_by_id(&mut *connection, device.id)
        .await
        .map_err(database_error)?
        .ok_or_else(|| Status::not_found("device not found"))?;
    if current.user_id != enrollment.user_id {
        return Err(Status::permission_denied(
            "enrollment token is not valid for specified device",
        ));
    }
    if current.wireguard_pubkey != device.wireguard_pubkey {
        return Err(Status::failed_precondition(
            "device WireGuard key has changed",
        ));
    }
    // Enrollment registers the first identity only. The device lock also prevents
    // two concurrent Finish requests from both passing this check.
    if DeviceIdentity::find_by_device_id(&mut *connection, device.id)
        .await
        .map_err(database_error)?
        .is_some()
    {
        return Err(Status::failed_precondition(
            "device already has an attestation identity",
        ));
    }
    // The session can expire while waiting for locks, so use wall-clock time.
    let now = sqlx::query_scalar!("SELECT clock_timestamp() AT TIME ZONE 'UTC' AS \"now!\"")
        .fetch_one(&mut *connection)
        .await
        .map_err(database_error)?;
    let deadline = session_deadline(
        enrollment,
        Settings::get_current_settings().enrollment_session_timeout(),
    )?;
    if now >= deadline {
        return Err(Status::unauthenticated("enrollment session has expired"));
    }
    Ok(now)
}
