use defguard_common::{
    datetime::now_utc,
    db::{
        Id,
        models::{Device, Settings},
    },
};
use defguard_proto::enterprise::attestation::{
    AttestationChallenge, AttestationIdentity, attestation_challenge, attestation_identity,
};
use sqlx::PgPool;
use tonic::Status;

use super::{
    AttestationData, apple, apple_error, crypto_error, database_error,
    session::lock_attestation_session, tpm,
};
use crate::{
    db::models::enrollment::Token,
    enterprise::db::models::device_identity::{
        DeviceAttestationChallenge, DeviceAttestationPayload, DeviceAttestationState,
    },
};

/// Issues a challenge for an existing device and enrollment session.
/// Each enrollment token has one pending challenge, even across devices.
#[instrument(skip_all)]
pub async fn generate_attestation_challenge(
    pool: &PgPool,
    enrollment: &Token,
    device: &Device<Id>,
    identity: &AttestationIdentity,
) -> Result<AttestationChallenge, Status> {
    let backend = identity
        .backend
        .as_ref()
        .ok_or_else(|| Status::invalid_argument("missing attestation backend"))?;
    // The signed evidence binds this attempt, enrollment session, and device by digest.
    let now = now_utc();
    let data = AttestationData::new(
        enrollment,
        device,
        Settings::get_current_settings().enrollment_session_timeout(),
        now,
    )?;

    let (challenge, verification) = match backend {
        attestation_identity::Backend::Tpm(identity) => {
            // The activation credential binds the AK to the EK. Build it before taking locks.
            let identity = identity.clone();
            let prepared = tokio::task::spawn_blocking(move || tpm::create_challenge(&identity))
                .await
                .map_err(|_| Status::internal("attestation challenge generation task failed"))?
                .map_err(crypto_error)?;
            (
                attestation_challenge::Challenge::Tpm(prepared.challenge),
                prepared.verification,
            )
        }
        attestation_identity::Backend::AppleAppAttest(identity) => (
            attestation_challenge::Challenge::AppleAppAttest(()),
            apple::challenge(&identity.key_id).map_err(apple_error)?,
        ),
        attestation_identity::Backend::AndroidKeystore(()) => (
            attestation_challenge::Challenge::AndroidKeystore(()),
            DeviceAttestationChallenge::AndroidKeystore,
        ),
    };

    // Finish needs the exact challenge bytes sent to the client.
    let challenge = AttestationChallenge {
        session_id: data.challenge_id().into(),
        data: data.as_bytes().to_vec(),
        challenge: Some(challenge),
        expires_at: data.expires_at().assume_utc().unix_timestamp(),
    };
    let state = DeviceAttestationState {
        challenge_id: data.challenge_id().into(),
        token_id: enrollment.id.clone(),
        device_id: device.id,
        wireguard_key: device.wireguard_pubkey.clone(),
        created_at: now,
        expires_at: data.expires_at(),
        payload: DeviceAttestationPayload {
            data: data.into_bytes(),
            backend: verification,
        },
    };

    // Session or device state may change during preparation, so recheck it under lock.
    let mut transaction = pool.begin().await.map_err(database_error)?;
    let now = lock_attestation_session(&mut transaction, enrollment, device).await?;
    if now >= state.expires_at {
        return Err(Status::deadline_exceeded(
            "attestation challenge has expired",
        ));
    }
    state
        .save(&mut *transaction)
        .await
        .map_err(database_error)?;
    transaction.commit().await.map_err(database_error)?;
    Ok(challenge)
}
