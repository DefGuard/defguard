use defguard_common::db::Id;
use defguard_proto::enterprise::attestation::AppleAssertion;
use sqlx::PgConnection;
use tonic::Status;

use super::{super::apple, database_error};
use crate::enterprise::db::models::device_identity::{
    DeviceIdentity, DeviceIdentityChallengePurpose,
};

/// Returns `false` for an invalid assertion or a counter at or below the stored one.
pub(super) async fn verify_and_advance(
    conn: &mut PgConnection,
    identity: &DeviceIdentity,
    location_id: Id,
    purpose: DeviceIdentityChallengePurpose,
    data: &[u8],
    assertion: &AppleAssertion,
) -> Result<bool, Status> {
    let counter = match apple::assertion::verify_assertion(
        &identity.public_key_der,
        data,
        &assertion.assertion_object,
        apple::Trust::PRODUCTION.app_id,
    ) {
        Ok(counter) => counter,
        Err(error) => {
            warn!(%error, device_id = identity.device_id, location_id, ?purpose, "Rejected App Attest assertion");
            return Ok(false);
        }
    };
    // The column is a non-negative i32, so a larger counter cannot be stored.
    let Ok(counter) = i32::try_from(counter) else {
        warn!(
            device_id = identity.device_id,
            location_id,
            ?purpose,
            counter,
            "Rejected App Attest assertion: counter does not fit the database"
        );
        return Ok(false);
    };
    // The row lock makes a concurrent proof with the same counter, or a replaced key, match no row.
    let result = sqlx::query!(
        "UPDATE device_identity SET apple_sign_count = $3 \
         WHERE device_id = $1 AND apple_key_id = $2 AND apple_sign_count < $3",
        identity.device_id,
        identity.apple_key_id.as_deref(),
        counter,
    )
    .execute(conn)
    .await
    .map_err(|error| database_error(error, identity.device_id, location_id, purpose, "verify"))?;
    let advanced = result.rows_affected() == 1;
    if !advanced {
        warn!(
            device_id = identity.device_id,
            location_id,
            ?purpose,
            stored_counter = ?identity.apple_sign_count,
            counter,
            "Rejected App Attest assertion: counter did not advance or the key changed"
        );
    }
    Ok(advanced)
}
