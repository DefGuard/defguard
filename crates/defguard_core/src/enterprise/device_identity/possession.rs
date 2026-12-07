//! Issues and verifies possession challenges for posture-only VPN connections.

use defguard_common::{
    datetime::now_utc,
    db::{Id, NoId, models::Device},
};
use defguard_proto::enterprise::{
    attestation::{
        PossessionChallenge, PossessionChallengeSolution, SignatureAlgorithm,
        possession_challenge_solution,
    },
    posture::DevicePostureData,
};
use openssl::{hash::MessageDigest, nid::Nid, pkey::PKey, sign::Verifier};
use prost::Message;
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use time::Duration;
use tonic::Status;

use crate::enterprise::db::models::device_identity::{
    DeviceIdentity, DeviceIdentityBackend, DeviceIdentityChallenge, DeviceIdentityChallengePurpose,
};

const TTL: Duration = Duration::minutes(2);
const NONCE_LEN: usize = 32;
const DOMAIN: &[u8] = b"defguard.posture-connection.v1\0";

/// Binds the challenge to the current registered key and the posture data evaluated for this request.
fn binding(
    device: &Device<Id>,
    location_id: Id,
    identity: &DeviceIdentity,
    posture: &DevicePostureData,
) -> Vec<u8> {
    [
        DOMAIN,
        &device.id.to_be_bytes(),
        &location_id.to_be_bytes(),
        &Sha256::digest(device.wireguard_pubkey.as_bytes()),
        &Sha256::digest(&identity.public_key_der),
        &Sha256::digest(posture.encode_to_vec()),
    ]
    .concat()
}

fn database_error(error: sqlx::Error) -> Status {
    error!(%error, "Posture possession database operation failed");
    Status::internal("posture possession database operation failed")
}

async fn identity<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    device_id: Id,
) -> Result<DeviceIdentity, Status> {
    let identity = DeviceIdentity::find_by_device_id(executor, device_id)
        .await
        .map_err(database_error)?
        .ok_or_else(|| Status::failed_precondition("device attestation is required"))?;
    if identity.backend != DeviceIdentityBackend::Tpm {
        return Err(Status::failed_precondition(
            "device identity backend does not support posture possession",
        ));
    }
    Ok(identity)
}

pub(crate) async fn issue(
    pool: &PgPool,
    device: &Device<Id>,
    location_id: Id,
    posture: &DevicePostureData,
) -> Result<PossessionChallenge, Status> {
    debug!(
        device_id = device.id,
        location_id, "Issuing posture possession challenge"
    );
    let identity = identity(pool, device.id).await?;
    let mut nonce = [0; NONCE_LEN];
    OsRng.try_fill_bytes(&mut nonce).map_err(|error| {
        error!(%error, device_id = device.id, location_id, "Failed to generate posture challenge nonce");
        Status::internal("failed to generate posture challenge nonce")
    })?;
    let mut data = binding(device, location_id, &identity, posture);
    data.extend_from_slice(&nonce);
    let now = now_utc();
    let challenge = DeviceIdentityChallenge {
        id: NoId,
        purpose: DeviceIdentityChallengePurpose::PostureConnection,
        device_id: device.id,
        location_id: Some(location_id),
        mfa_session_id: None,
        mfa_session_token_hash: None,
        data,
        created_at: now,
        expires_at: (now + TTL).truncate_to_second(),
        consumed_at: None,
    }
    .save(pool)
    .await
    .map_err(database_error)?;
    info!(
        device_id = device.id,
        location_id, "Issued posture possession challenge"
    );
    Ok(PossessionChallenge {
        challenge_id: challenge.id.to_string(),
        data: challenge.data,
        expires_at: challenge.expires_at.assume_utc().unix_timestamp(),
    })
}

/// Requires the caller's authorization transaction so failed verification rolls back consumption.
pub(crate) async fn verify_and_consume(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    device: &Device<Id>,
    location_id: Id,
    posture: &DevicePostureData,
    solution: &PossessionChallengeSolution,
) -> Result<(), Status> {
    debug!(
        device_id = device.id,
        location_id, "Verifying posture possession proof"
    );
    let invalid = || Status::permission_denied("invalid posture possession proof");
    let id = solution.challenge_id.parse().map_err(|_| invalid())?;
    let Some(possession_challenge_solution::Result::Signature(signature)) = &solution.result else {
        return Err(invalid());
    };
    if solution.identity_id != device.id.to_string()
        || signature.algorithm != SignatureAlgorithm::EcdsaSha256 as i32
    {
        return Err(invalid());
    }
    let conn: &mut PgConnection = transaction;
    let identity = identity(&mut *conn, device.id).await?;
    // The scoped update admits at most one successful connection for this challenge.
    let challenge = DeviceIdentityChallenge::consume(
        &mut *conn,
        id,
        device.id,
        DeviceIdentityChallengePurpose::PostureConnection,
        Some(location_id),
        None,
    )
    .await
    .map_err(database_error)?
    .ok_or_else(invalid)?;
    let expected = binding(device, location_id, &identity, posture);
    if challenge.data.len() != expected.len() + NONCE_LEN || !challenge.data.starts_with(&expected)
    {
        return Err(invalid());
    }
    // Verify the exact issued bytes with the registered TPM identity key. This path supports P-256 only.
    let key = PKey::public_key_from_der(&identity.public_key_der).map_err(|_| invalid())?;
    if key.ec_key().ok().and_then(|key| key.group().curve_name()) != Some(Nid::X9_62_PRIME256V1) {
        return Err(invalid());
    }
    let mut verifier = Verifier::new(MessageDigest::sha256(), &key).map_err(|_| invalid())?;
    verifier.update(&challenge.data).map_err(|_| invalid())?;
    if !verifier.verify(&signature.signature).unwrap_or(false) {
        return Err(invalid());
    }
    Ok(())
}
