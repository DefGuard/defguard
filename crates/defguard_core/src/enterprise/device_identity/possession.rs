//! Issues and verifies possession challenges for posture-only VPN connections.

use defguard_common::{
    datetime::now_utc,
    db::{Id, NoId, models::Device},
};
use defguard_proto::enterprise::{
    attestation::{
        PossessionChallenge, PossessionChallengeSolution, SignatureAlgorithm,
        possession_challenge_solution::Result as Proof,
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

mod app_attest;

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
    // Separate posture proofs from other operations. Hash the variable-length keys and
    // posture data with SHA-256 so the signed context has unambiguous field boundaries.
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

/// Keeps database diagnostics in server logs and sends a generic error to the client.
fn database_error(error: sqlx::Error, device_id: Id, location_id: Id, stage: &str) -> Status {
    error!(%error, device_id, location_id, stage, "Posture possession database operation failed");
    Status::internal("posture possession database operation failed")
}

/// Loads the registered key for this device.
async fn identity<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    device_id: Id,
    location_id: Id,
    stage: &str,
) -> Result<DeviceIdentity, Status> {
    DeviceIdentity::find_by_device_id(executor, device_id)
        .await
        .map_err(|error| database_error(error, device_id, location_id, stage))?
        .ok_or_else(|| Status::failed_precondition("device attestation is required"))
}

/// Stores a short-lived posture challenge and returns the exact bytes the client must sign.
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
    let identity = identity(pool, device.id, location_id, "issue").await?;
    // Append a nonce from the OS CSPRNG so identical requests still get distinct signed bytes.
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
    .map_err(|error| database_error(error, device.id, location_id, "issue"))?;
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

/// Checks a proof against the registered identity and consumes the challenge on commit.
/// The caller must roll back the authorization transaction if this returns an error.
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
    if solution.identity_id != device.id.to_string() {
        return Err(invalid());
    }
    let conn: &mut PgConnection = transaction;
    let identity = identity(&mut *conn, device.id, location_id, "verify").await?;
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
    .map_err(|error| database_error(error, device.id, location_id, "verify"))?
    .ok_or_else(invalid)?;
    // Recompute the binding from the current identity and request. The stored bytes
    // must contain that binding followed by exactly one nonce.
    let expected = binding(device, location_id, &identity, posture);
    if challenge.data.len() != expected.len() + NONCE_LEN || !challenge.data.starts_with(&expected)
    {
        return Err(invalid());
    }
    // Match on the stored backend so the client cannot pick the kind of proof.
    let verified = match (identity.backend, &solution.result) {
        (DeviceIdentityBackend::Tpm, Some(Proof::Signature(signature))) => {
            signature.algorithm == SignatureAlgorithm::EcdsaSha256 as i32
                && verify_signature(
                    &identity.public_key_der,
                    &challenge.data,
                    &signature.signature,
                )
        }
        (DeviceIdentityBackend::AppleAppAttest, Some(Proof::AppleAppAttest(assertion))) => {
            app_attest::verify_and_advance(conn, &identity, location_id, &challenge.data, assertion)
                .await?
        }
        _ => false,
    };
    if !verified {
        return Err(invalid());
    }
    Ok(())
}

fn verify_signature(public_key_der: &[u8], data: &[u8], signature: &[u8]) -> bool {
    let Ok(key) = PKey::public_key_from_der(public_key_der) else {
        return false;
    };
    if key.ec_key().ok().and_then(|key| key.group().curve_name()) != Some(Nid::X9_62_PRIME256V1) {
        return false;
    }
    Verifier::new(MessageDigest::sha256(), &key)
        .and_then(|mut verifier| {
            verifier.update(data)?;
            verifier.verify(signature)
        })
        .unwrap_or(false)
}
