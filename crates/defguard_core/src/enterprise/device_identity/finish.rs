use defguard_common::{
    datetime::now_utc,
    db::{
        Id,
        models::{Device, device_identity::DeviceAttestationStatus},
    },
};
use defguard_proto::enterprise::attestation::{
    AttestationChallengeSolution, AttestationStatus, IdentityState, attestation_challenge_solution,
};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tonic::Status;

use super::{
    android, apple, database_error,
    session::{lock_attestation_session, record_attestation_failure},
    tpm::{
        TpmError, VerifiedIdentity,
        ek_trust::{self, EkTrust},
    },
    verify::{Rejection, Verified, verify},
};
use crate::{
    db::models::enrollment::Token,
    enterprise::db::models::device_identity::{DeviceAttestationState, DeviceIdentityBackend},
};

/// Registers the device's first identity if the evidence is valid and the key is trusted.
/// Consumes the matching challenge when rejecting invalid evidence or a malformed public area.
/// Records `AttestationFailed` if the device was still `NotAttested`.
#[instrument(skip_all)]
pub async fn verify_attestation(
    pool: &PgPool,
    enrollment: &Token,
    device: &Device<Id>,
    solution: &AttestationChallengeSolution,
) -> Result<IdentityState, Status> {
    finish_attestation(
        pool,
        enrollment,
        device,
        solution,
        ek_trust::verify,
        apple::Trust::PRODUCTION,
        android::ATTESTATION_ROOTS_PEM,
    )
    .await
}

pub(super) async fn finish_attestation(
    pool: &PgPool,
    enrollment: &Token,
    device: &Device<Id>,
    solution: &AttestationChallengeSolution,
    verify_ek: fn(&VerifiedIdentity) -> Result<EkTrust, TpmError>,
    apple_trust: apple::Trust,
    android_roots_pem: &'static [u8],
) -> Result<IdentityState, Status> {
    let device_id = device.id;
    if matches!(
        solution.result,
        Some(attestation_challenge_solution::Result::AndroidKeystore(_))
    ) {
        debug!(
            device_id,
            "Finishing Android Keystore enrollment attestation"
        );
    }
    let result = match solution.result.clone() {
        Some(attestation_challenge_solution::Result::Error(_)) => {
            return Err(Status::failed_precondition(
                "client could not complete device attestation",
            ));
        }
        Some(result) => result,
        None => return Err(Status::invalid_argument("missing attestation result")),
    };

    // A new Start can replace the pending snapshot, so the solution's session ID must match it.
    let state = DeviceAttestationState::find_for_device(pool, &enrollment.id, device.id)
        .await
        .map_err(database_error)?
        .ok_or_else(|| Status::failed_precondition("no pending attestation challenge"))?;
    if state.challenge_id != solution.session_id || state.wireguard_key != device.wireguard_pubkey {
        return Err(Status::invalid_argument(
            "attestation challenge does not match device or session",
        ));
    }
    if now_utc() >= state.expires_at {
        return Err(Status::deadline_exceeded(
            "attestation challenge has expired",
        ));
    }

    // The write transaction checks that this snapshot is still current, so verify without locks.
    let payload = state.payload.clone();
    let verified = tokio::task::spawn_blocking(move || {
        verify(
            device_id,
            payload,
            result,
            verify_ek,
            apple_trust,
            android_roots_pem,
        )
    })
    .await
    .map_err(|error| {
        error!(
            device_id,
            cancelled = error.is_cancelled(),
            panicked = error.is_panic(),
            "Enrollment attestation verification task failed"
        );
        Status::internal("attestation verification task failed")
    })?;
    let Verified { identity, trust } = match verified {
        Ok(verified) => verified,
        Err(Rejection {
            status,
            invalid_evidence: true,
        }) => {
            record_attestation_failure(pool, enrollment, device, &state).await?;
            return Err(status);
        }
        Err(rejection) => return Err(rejection.status),
    };
    let fingerprint = Sha256::digest(&identity.public_key_der).to_vec();

    // Consume the challenge in the write transaction so a rollback restores it.
    let mut transaction = pool.begin().await.map_err(database_error)?;
    let now = lock_attestation_session(&mut transaction, enrollment, device).await?;
    if !state
        .consume(&mut *transaction)
        .await
        .map_err(database_error)?
    {
        return Err(Status::failed_precondition(
            "attestation challenge expired, changed or was already consumed",
        ));
    }
    // Commit the status and consume the challenge. A new Start can retry registration.
    if trust != EkTrust::Trusted {
        let (status, response_status) = match trust {
            EkTrust::MissingCertificate => (
                DeviceAttestationStatus::NotAttested,
                AttestationStatus::NotAttested,
            ),
            EkTrust::Unrecognized => (
                DeviceAttestationStatus::Unrecognized,
                AttestationStatus::Unrecognized,
            ),
            EkTrust::Trusted => unreachable!(),
        };
        sqlx::query("UPDATE device SET attestation_status = $1, attested_at = NULL WHERE id = $2")
            .bind(status)
            .bind(device.id)
            .execute(&mut *transaction)
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        return Ok(IdentityState {
            attestation_status: response_status.into(),
            ..Default::default()
        });
    }
    let device = identity
        .save_verified(&mut transaction, DeviceAttestationStatus::Attested, now)
        .await
        .map_err(|error| {
            error!(device_id, %error, "Failed to register attested device identity");
            Status::internal("failed to register device identity")
        })?;
    transaction.commit().await.map_err(database_error)?;
    if identity.backend == DeviceIdentityBackend::AndroidKeystore {
        info!(device_id, "Registered Android Keystore device identity");
    }
    Ok(IdentityState {
        identity_id: device.id.to_string(),
        attestation_status: AttestationStatus::Attested.into(),
        error: None,
        key_fingerprint: fingerprint,
        attested_at: device
            .attested_at
            .map(|time| time.assume_utc().unix_timestamp()),
        last_possession_verified_at: None,
    })
}
