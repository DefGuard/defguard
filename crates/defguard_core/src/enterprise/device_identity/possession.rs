//! Issues and verifies possession challenges before authorizing VPN connections or starting MFA.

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
const POSTURE_DOMAIN: &[u8] = b"defguard.posture-connection.v1\0";
const MFA_START_DOMAIN: &[u8] = b"defguard.mfa-start.v1\0";

/// The connection operation and any additional data that its proof must cover.
#[derive(Clone, Copy)]
pub(crate) enum Connection<'a> {
    PostureOnly,
    MfaStart { selected_methods: &'a [i32] },
}

impl Connection<'_> {
    fn purpose(self) -> DeviceIdentityChallengePurpose {
        match self {
            Self::PostureOnly => DeviceIdentityChallengePurpose::PostureConnection,
            Self::MfaStart { .. } => DeviceIdentityChallengePurpose::MfaStart,
        }
    }

    fn domain(self) -> &'static [u8] {
        match self {
            Self::PostureOnly => POSTURE_DOMAIN,
            Self::MfaStart { .. } => MFA_START_DOMAIN,
        }
    }
}

/// Binds the challenge to the current registered key and the posture data evaluated for this request.
fn binding(
    device: &Device<Id>,
    location_id: Id,
    identity: &DeviceIdentity,
    posture: &DevicePostureData,
    connection: Connection<'_>,
) -> Vec<u8> {
    // Separate posture proofs from other operations. Hash the variable-length keys and
    // posture data with SHA-256 so the signed context has unambiguous field boundaries.
    let mut data = [
        connection.domain(),
        &device.id.to_be_bytes(),
        &location_id.to_be_bytes(),
        &Sha256::digest(device.wireguard_pubkey.as_bytes()),
        &Sha256::digest(&identity.public_key_der),
        &Sha256::digest(posture.encode_to_vec()),
    ]
    .concat();
    if let Connection::MfaStart { selected_methods } = connection {
        // Each method occupies four bytes. Hash them in request order to bind the step plan.
        let mut methods = Sha256::new();
        for method in selected_methods {
            methods.update(method.to_be_bytes());
        }
        data.extend_from_slice(&methods.finalize());
    }
    data
}

/// Keeps database diagnostics in server logs and sends a generic error to the client.
fn database_error(
    error: sqlx::Error,
    device_id: Id,
    location_id: Id,
    purpose: DeviceIdentityChallengePurpose,
    stage: &str,
) -> Status {
    error!(%error, device_id, location_id, ?purpose, stage, "Connection possession database operation failed");
    Status::internal("posture possession database operation failed")
}

/// Loads the registered key and checks that its backend supports this operation.
async fn identity<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    device_id: Id,
    location_id: Id,
    purpose: DeviceIdentityChallengePurpose,
    stage: &str,
) -> Result<DeviceIdentity, Status> {
    let identity = DeviceIdentity::find_by_device_id(executor, device_id)
        .await
        .map_err(|error| database_error(error, device_id, location_id, purpose, stage))?
        .ok_or_else(|| Status::failed_precondition("device attestation is required"))?;
    // App Attest clients can answer posture-only challenges. MFA Start still supports TPM only.
    if purpose == DeviceIdentityChallengePurpose::MfaStart
        && identity.backend != DeviceIdentityBackend::Tpm
    {
        return Err(Status::failed_precondition(
            "device identity backend does not support MFA possession",
        ));
    }
    Ok(identity)
}

/// Stores a short-lived posture challenge and returns the exact bytes the client must sign.
pub(crate) async fn issue(
    pool: &PgPool,
    device: &Device<Id>,
    location_id: Id,
    posture: &DevicePostureData,
    connection: Connection<'_>,
) -> Result<PossessionChallenge, Status> {
    let purpose = connection.purpose();
    debug!(
        device_id = device.id,
        location_id,
        ?purpose,
        "Issuing connection possession challenge"
    );
    let identity = identity(pool, device.id, location_id, purpose, "issue").await?;
    // Append a nonce from the OS CSPRNG so identical requests still get distinct signed bytes.
    let mut nonce = [0; NONCE_LEN];
    OsRng.try_fill_bytes(&mut nonce).map_err(|error| {
        error!(%error, device_id = device.id, location_id, ?purpose, "Failed to generate connection challenge nonce");
        Status::internal("failed to generate posture challenge nonce")
    })?;
    let mut data = binding(device, location_id, &identity, posture, connection);
    data.extend_from_slice(&nonce);
    let now = now_utc();
    let challenge = DeviceIdentityChallenge {
        id: NoId,
        purpose,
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
    .map_err(|error| database_error(error, device.id, location_id, purpose, "issue"))?;
    info!(
        device_id = device.id,
        location_id,
        ?purpose,
        "Issued connection possession challenge"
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
    connection: Connection<'_>,
    solution: &PossessionChallengeSolution,
) -> Result<(), Status> {
    let purpose = connection.purpose();
    debug!(
        device_id = device.id,
        location_id,
        ?purpose,
        "Verifying connection possession proof"
    );
    let invalid = || Status::permission_denied("invalid posture possession proof");
    let id = solution.challenge_id.parse().map_err(|_| invalid())?;
    if solution.identity_id != device.id.to_string() {
        return Err(invalid());
    }
    let conn: &mut PgConnection = transaction;
    let identity = identity(&mut *conn, device.id, location_id, purpose, "verify").await?;
    // The scoped update admits at most one successful connection for this challenge.
    let challenge = DeviceIdentityChallenge::consume(
        &mut *conn,
        id,
        device.id,
        purpose,
        Some(location_id),
        None,
    )
    .await
    .map_err(|error| database_error(error, device.id, location_id, purpose, "verify"))?
    .ok_or_else(invalid)?;
    // Recompute the binding from the current identity and request. The stored bytes
    // must contain that binding followed by exactly one nonce.
    let expected = binding(device, location_id, &identity, posture, connection);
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
