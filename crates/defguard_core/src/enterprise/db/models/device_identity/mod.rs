use defguard_common::{
    datetime::now_utc,
    db::{
        Id, NoId,
        models::{
            Device, DeviceType, device_identity::DeviceAttestationStatus,
            vpn_client_mfa_session::VpnClientMfaSession,
        },
    },
};
use model_derive::Model;
use serde::{Deserialize, Serialize};
use sqlx::{Connection, FromRow, PgConnection, PgExecutor, PgPool, Type, types::Json};
use time::PrimitiveDateTime;

use self::android::AndroidAttestation;

pub mod android;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Type)]
#[sqlx(type_name = "device_identity_backend", rename_all = "snake_case")]
pub enum DeviceIdentityBackend {
    Tpm,
    AppleAppAttest,
    AndroidKeystore,
}

/// Hardware identity material loaded explicitly for attestation and possession verification.
#[derive(Clone, PartialEq)]
pub struct DeviceIdentity {
    pub device_id: Id,
    pub backend: DeviceIdentityBackend,
    /// The identity signing key in SubjectPublicKeyInfo DER format.
    pub public_key_der: Vec<u8>,
    /// The last recorded App Attest assertion counter. `None` means no counter is stored.
    /// Used for replay-attack prevention.
    pub apple_sign_count: Option<i32>,
    /// The TPM endorsement key as marshalled `TPMT_PUBLIC`. Manual approval may omit it.
    pub tpm_ek_public: Option<Vec<u8>>,
    /// Client-supplied DER certificates, starting with the endorsement key certificate when present.
    /// An empty chain means no certificates were supplied. Manufacturer trust requires separate validation.
    pub tpm_ek_certificate_chain_der: Option<Vec<Vec<u8>>>,
    /// The Base64 key identifier returned by App Attest. Manual approval may omit it.
    pub apple_key_id: Option<String>,
    /// Absent for other backends and Android identities enrolled before metadata collection.
    pub android_attestation: Option<Json<AndroidAttestation>>,
}

#[derive(Debug, thiserror::Error)]
pub enum DeviceIdentityError {
    #[error("Invalid device identity: {0}")]
    InvalidState(&'static str),
    #[error("Device not found")]
    DeviceNotFound,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

impl DeviceIdentity {
    pub async fn find_by_device_id<'e, E: PgExecutor<'e>>(
        executor: E,
        device_id: Id,
    ) -> sqlx::Result<Option<Self>> {
        sqlx::query_as!(
            Self,
            "SELECT device_id, backend \"backend: DeviceIdentityBackend\", public_key_der, \
             apple_sign_count, tpm_ek_public, tpm_ek_certificate_chain_der, apple_key_id, \
             android_attestation AS \"android_attestation: Json<AndroidAttestation>\" \
             FROM device_identity WHERE device_id = $1",
            device_id,
        )
        .fetch_optional(executor)
        .await
    }

    /// Persists approved identity material and the device's attestation status in one transaction.
    /// Call after cryptographic verification or explicit manual approval.
    pub async fn save_verified(
        &self,
        connection: &mut PgConnection,
        status: DeviceAttestationStatus,
        attested_at: PrimitiveDateTime,
    ) -> Result<Device<Id>, DeviceIdentityError> {
        self.validate(status)?;
        // Within an existing transaction, this creates a savepoint. The caller can
        // still roll back both the verified identity and challenge consumption.
        let mut transaction = connection.begin().await?;
        let device: Option<Id> = sqlx::query_scalar!(
            "SELECT id FROM device WHERE id = $1 FOR UPDATE",
            self.device_id
        )
        .fetch_optional(&mut *transaction)
        .await?;
        if device.is_none() {
            return Err(DeviceIdentityError::DeviceNotFound);
        }
        sqlx::query!(
            "INSERT INTO device_identity \
             (device_id, backend, public_key_der, apple_sign_count, tpm_ek_public, tpm_ek_certificate_chain_der, apple_key_id, android_attestation) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (device_id) DO UPDATE SET backend = EXCLUDED.backend, \
             public_key_der = EXCLUDED.public_key_der, apple_sign_count = EXCLUDED.apple_sign_count, \
             tpm_ek_public = EXCLUDED.tpm_ek_public, \
             tpm_ek_certificate_chain_der = EXCLUDED.tpm_ek_certificate_chain_der, \
             apple_key_id = EXCLUDED.apple_key_id, android_attestation = EXCLUDED.android_attestation",
            self.device_id,
            self.backend as DeviceIdentityBackend,
            &self.public_key_der,
            self.apple_sign_count,
            self.tpm_ek_public.as_deref(),
            self.tpm_ek_certificate_chain_der.as_deref(),
            self.apple_key_id.as_deref(),
            self.android_attestation.as_ref() as _,
        )
        .execute(&mut *transaction)
        .await?;
        let device = sqlx::query_as!(
            Device,
            "UPDATE device SET attestation_status = $1, attested_at = $2 WHERE id = $3 \
             RETURNING id, name, wireguard_pubkey, user_id, created, description, \
             device_type AS \"device_type: DeviceType\", configured, \
             attestation_status AS \"attestation_status: DeviceAttestationStatus\", attested_at, \
             state AS \"state: _\", verification AS \"verification: _\"",
            status as DeviceAttestationStatus,
            attested_at,
            self.device_id,
        )
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(device)
    }

    fn validate(&self, status: DeviceAttestationStatus) -> Result<(), DeviceIdentityError> {
        if !matches!(
            status,
            DeviceAttestationStatus::Attested | DeviceAttestationStatus::AttestedManually
        ) {
            return Err(DeviceIdentityError::InvalidState(
                "expected an attested status",
            ));
        }
        if self.public_key_der.is_empty() {
            return Err(DeviceIdentityError::InvalidState(
                "identity public key is empty",
            ));
        }
        if self.backend != DeviceIdentityBackend::AndroidKeystore
            && self.android_attestation.is_some()
        {
            return Err(DeviceIdentityError::InvalidState(
                "Only Android identities can contain Android attestation metadata",
            ));
        }
        match self.backend {
            DeviceIdentityBackend::Tpm => {
                if self.apple_sign_count.is_some() || self.apple_key_id.is_some() {
                    return Err(DeviceIdentityError::InvalidState(
                        "TPM identity contains Apple provenance",
                    ));
                }
                if status == DeviceAttestationStatus::Attested
                    && (self.tpm_ek_public.is_none() || self.tpm_ek_certificate_chain_der.is_none())
                {
                    return Err(DeviceIdentityError::InvalidState(
                        "TPM attestation requires EK provenance",
                    ));
                }
            }
            DeviceIdentityBackend::AppleAppAttest => {
                if self.tpm_ek_public.is_some() || self.tpm_ek_certificate_chain_der.is_some() {
                    return Err(DeviceIdentityError::InvalidState(
                        "Apple identity contains TPM provenance",
                    ));
                }
                if self.apple_sign_count.is_some_and(|count| count < 0) {
                    return Err(DeviceIdentityError::InvalidState(
                        "Apple counter must not be negative",
                    ));
                }
                if status == DeviceAttestationStatus::Attested && self.apple_key_id.is_none() {
                    return Err(DeviceIdentityError::InvalidState(
                        "Apple attestation requires a key ID",
                    ));
                }
            }
            DeviceIdentityBackend::AndroidKeystore => {
                if self.apple_sign_count.is_some()
                    || self.apple_key_id.is_some()
                    || self.tpm_ek_public.is_some()
                    || self.tpm_ek_certificate_chain_der.is_some()
                {
                    return Err(DeviceIdentityError::InvalidState(
                        "Android identity contains Apple or TPM provenance",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Stores a pending device attestation challenge for an enrollment session.
#[derive(Clone, PartialEq, FromRow)]
pub struct DeviceAttestationState {
    /// The challenge identifier sent as `session_id` in the attestation protocol.
    pub challenge_id: String,
    /// The enrollment token ID. Issuing a challenge for this token replaces its previous challenge.
    pub token_id: String,
    pub device_id: Id,
    /// The device's WireGuard public key at issuance. A key change invalidates the challenge.
    pub wireguard_key: String,
    pub created_at: PrimitiveDateTime,
    /// The enrollment session deadline supplied by the caller.
    pub expires_at: PrimitiveDateTime,
    #[sqlx(try_from = "Vec<u8>")]
    pub payload: DeviceAttestationPayload,
}

/// CBOR payload containing the exact challenge bytes and backend verification state.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub struct DeviceAttestationPayload {
    /// The bytes sent to the client. Verification uses them as issued, without re-encoding.
    pub data: Vec<u8>,
    pub backend: DeviceAttestationChallenge,
}

impl TryFrom<Vec<u8>> for DeviceAttestationPayload {
    type Error = serde_cbor::Error;

    fn try_from(encoded: Vec<u8>) -> Result<Self, Self::Error> {
        serde_cbor::from_slice(&encoded)
    }
}

impl DeviceAttestationState {
    /// Stores the session's pending challenge, replacing its previous state atomically.
    pub async fn save<'e, E: PgExecutor<'e>>(&self, executor: E) -> sqlx::Result<()> {
        let payload = serde_cbor::to_vec(&self.payload)
            .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        sqlx::query!(
            "INSERT INTO device_attestation_state \
             (challenge_id, token_id, device_id, wireguard_key, created_at, expires_at, payload) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (token_id) DO UPDATE SET \
             challenge_id = EXCLUDED.challenge_id, device_id = EXCLUDED.device_id, \
             wireguard_key = EXCLUDED.wireguard_key, \
             created_at = EXCLUDED.created_at, expires_at = EXCLUDED.expires_at, \
             payload = EXCLUDED.payload",
            &self.challenge_id,
            &self.token_id,
            self.device_id,
            &self.wireguard_key,
            self.created_at,
            self.expires_at,
            payload,
        )
        .execute(executor)
        .await?;
        Ok(())
    }

    pub async fn find_for_device<'e, E: PgExecutor<'e>>(
        executor: E,
        token_id: &str,
        device_id: Id,
    ) -> sqlx::Result<Option<Self>> {
        sqlx::query_as(
            "SELECT challenge_id, token_id, device_id, wireguard_key, created_at, expires_at, payload \
             FROM device_attestation_state WHERE token_id = $1 AND device_id = $2",
        )
        .bind(token_id)
        .bind(device_id)
        .fetch_optional(executor)
        .await
    }

    /// Deletes this unexpired snapshot after verification, returning whether it was consumed.
    /// Use the device-write transaction so a rollback restores the challenge as well.
    pub async fn consume<'e, E: PgExecutor<'e>>(&self, executor: E) -> sqlx::Result<bool> {
        // Match the entire verified snapshot and check expiry at deletion time. A new
        // Start or another Finish must not let this request consume a different state.
        let payload = serde_cbor::to_vec(&self.payload)
            .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
        let result = sqlx::query!(
            "DELETE FROM device_attestation_state \
             WHERE challenge_id = $1 AND token_id = $2 AND device_id = $3 AND wireguard_key = $4 \
             AND created_at = $5 AND expires_at = $6 AND payload = $7 \
             AND expires_at > (clock_timestamp() AT TIME ZONE 'UTC')",
            &self.challenge_id,
            &self.token_id,
            self.device_id,
            &self.wireguard_key,
            self.created_at,
            self.expires_at,
            payload,
        )
        .execute(executor)
        .await?;
        Ok(result.rows_affected() == 1)
    }
}

/// The backend-specific reference values Core retains between enrollment Start and Finish.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub enum DeviceAttestationChallenge {
    Tpm {
        /// The binary TPM Name of the attestation key used to bind the activation credential.
        ak_name: Vec<u8>,
        /// The SHA-256 digest of the original endorsement key's marshalled `TPMT_PUBLIC`.
        ek_fingerprint: [u8; 32],
        /// The SHA-256 digest of the activation secret. Core stores only the digest for comparison.
        activation_secret_hash: [u8; 32],
    },
    /// Apple App Attest, whose evidence must attest the key supplied at Start.
    AppleAppAttest {
        /// The Base64 App Attest key identifier supplied at Start.
        key_id: String,
    },
    /// Android Keystore generates the identity key after Start and needs no backend-specific reference values.
    AndroidKeystore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Type)]
#[sqlx(type_name = "challenge_purpose", rename_all = "snake_case")]
pub enum DeviceIdentityChallengePurpose {
    Polling,
    PostureConnection,
    MfaConnection,
    MfaStart,
}

/// A challenge for proving possession of a registered device identity key during polling or connection setup.
#[derive(Clone, PartialEq, Model)]
#[table(device_identity_challenge)]
pub struct DeviceIdentityChallenge<I = NoId> {
    pub id: I,
    #[model(enum)]
    pub purpose: DeviceIdentityChallengePurpose,
    pub device_id: Id,
    /// The VPN location for connection challenges. Polling leaves this unset.
    pub location_id: Option<Id>,
    /// The VPN MFA session for an MFA connection challenge. Other purposes leave this unset.
    pub mfa_session_id: Option<Id>,
    /// Captures the session generation so a new MFA Start invalidates the old challenge even if the ID stays the same.
    pub mfa_session_token_hash: Option<String>,
    /// The exact bytes that the proof binds to. They include the nonce, key fingerprint, and operation binding.
    pub data: Vec<u8>,
    pub created_at: PrimitiveDateTime,
    /// The UTC deadline. For MFA, consumption also requires the original session to remain active.
    pub expires_at: PrimitiveDateTime,
    /// `None` means the challenge has never been consumed. Expiry is checked separately.
    pub consumed_at: Option<PrimitiveDateTime>,
}

impl DeviceIdentityChallenge<NoId> {
    /// Binds a fresh MFA challenge to the session context, token generation and deadline.
    pub fn for_mfa(session: &VpnClientMfaSession<Id>, data: Vec<u8>) -> Self {
        Self {
            id: NoId,
            purpose: DeviceIdentityChallengePurpose::MfaConnection,
            device_id: session.device_id,
            location_id: Some(session.location_id),
            mfa_session_id: Some(session.id),
            mfa_session_token_hash: Some(session.token_hash.clone()),
            data,
            created_at: now_utc(),
            expires_at: session.expires_at,
            consumed_at: None,
        }
    }
}

impl DeviceIdentityChallenge<Id> {
    /// Atomically consumes a live challenge bound to the device, purpose, location and MFA session.
    /// Wall-clock expiry checks also apply inside long-running transactions.
    /// `GREATEST` keeps `consumed_at >= created_at` when Postgres's clock trails Core's.
    pub async fn consume<'e, E: PgExecutor<'e>>(
        executor: E,
        id: Id,
        device_id: Id,
        purpose: DeviceIdentityChallengePurpose,
        location_id: Option<Id>,
        mfa_session_id: Option<Id>,
    ) -> sqlx::Result<Option<Self>> {
        sqlx::query_as!(
            Self,
            "UPDATE device_identity_challenge AS challenge \
             SET consumed_at = GREATEST(clock_timestamp() AT TIME ZONE 'UTC', \
             challenge.created_at) \
             WHERE id = $1 AND device_id = $2 AND purpose = $3 \
             AND location_id IS NOT DISTINCT FROM $4 AND mfa_session_id IS NOT DISTINCT FROM $5 \
             AND consumed_at IS NULL AND expires_at > (clock_timestamp() AT TIME ZONE 'UTC') \
             AND (mfa_session_id IS NULL OR EXISTS ( \
                 SELECT 1 FROM vpn_client_mfa_session AS session \
                 WHERE session.id = challenge.mfa_session_id \
                 AND session.token_hash = challenge.mfa_session_token_hash \
                 AND session.expires_at > (clock_timestamp() AT TIME ZONE 'UTC') \
                 AND challenge.expires_at <= session.expires_at \
             )) RETURNING challenge.id, \
             challenge.purpose AS \"purpose: DeviceIdentityChallengePurpose\", challenge.device_id, \
             challenge.location_id, challenge.mfa_session_id, challenge.mfa_session_token_hash, \
             challenge.data, challenge.created_at, challenge.expires_at, challenge.consumed_at",
            id,
            device_id,
            purpose as DeviceIdentityChallengePurpose,
            location_id,
            mfa_session_id,
        )
        .fetch_optional(executor)
        .await
    }

    /// Records an already verified MFA proof and consumes its challenge in one transaction.
    /// Call after verifying the proof with the device's registered identity key.
    pub async fn record_verified_mfa_possession(
        connection: &mut PgConnection,
        challenge_id: Id,
        session: &VpnClientMfaSession<Id>,
    ) -> sqlx::Result<bool> {
        let mut transaction = connection.begin().await?;
        let updated = sqlx::query!(
            "UPDATE vpn_client_mfa_session SET possession_verified = true \
             WHERE id = $1 AND device_id = $2 AND location_id = $3 AND token_hash = $4 \
             AND expires_at > (clock_timestamp() AT TIME ZONE 'UTC') \
             AND possession_verified = false",
            session.id,
            session.device_id,
            session.location_id,
            &session.token_hash,
        )
        .execute(&mut *transaction)
        .await?;
        if updated.rows_affected() != 1 {
            transaction.rollback().await?;
            return Ok(false);
        }
        let consumed = Self::consume(
            &mut *transaction,
            challenge_id,
            session.device_id,
            DeviceIdentityChallengePurpose::MfaConnection,
            Some(session.location_id),
            Some(session.id),
        )
        .await?;
        if consumed.is_none() {
            transaction.rollback().await?;
            return Ok(false);
        }
        transaction.commit().await?;
        Ok(true)
    }
}

/// Deletes expired attestation states and possession challenges, including consumed challenges.
pub async fn reap_expired(pool: &PgPool) -> sqlx::Result<u64> {
    let mut transaction = pool.begin().await?;
    let challenges = sqlx::query!(
        "DELETE FROM device_identity_challenge WHERE expires_at <= (now() AT TIME ZONE 'UTC')",
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    let attestations = sqlx::query!(
        "DELETE FROM device_attestation_state WHERE expires_at <= (now() AT TIME ZONE 'UTC')",
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    transaction.commit().await?;
    debug!(
        challenges,
        attestations, "Reaped expired device identity state"
    );
    Ok(challenges + attestations)
}

#[cfg(test)]
mod tests;
