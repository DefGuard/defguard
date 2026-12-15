use std::collections::HashSet;

use model_derive::Model;
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, Type, query_as};
use time::PrimitiveDateTime;

use crate::{
    datetime::now_utc,
    db::{
        Id, NoId,
        models::{
            WireguardNetwork,
            biometric_auth::BiometricAuth,
            user::User,
            vpn_session_stats::VpnSessionStats,
            webauthn::{AuthenticatorKind, WebAuthn},
        },
    },
    secret::SecretStringWrapper,
};

#[derive(Clone, Debug, Default, PartialEq, Type)]
#[sqlx(type_name = "vpn_client_session_state", rename_all = "lowercase")]
pub enum VpnClientSessionState {
    #[default]
    New,
    Connected,
    Disconnected,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, Type)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sqlx(type_name = "vpn_client_mfa_method", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum VpnClientMfaMethod {
    Totp,
    Email,
    Oidc,
    Biometric,
    MobileApprove,
    Fido2,
}

impl VpnClientMfaMethod {
    pub const ALL: [Self; 6] = [
        Self::Totp,
        Self::Email,
        Self::Oidc,
        Self::Biometric,
        Self::MobileApprove,
        Self::Fido2,
    ];

    /// Methods an MFA configuration session can set up.
    pub const CONFIG_SETUP: [Self; 3] = [Self::Totp, Self::Email, Self::Fido2];

    /// Methods that can authorize an MFA configuration session.
    pub const CONFIG_AUTHORIZE: [Self; 4] = [Self::Totp, Self::Email, Self::Fido2, Self::Oidc];

    /// Returns the methods in a fixed order.
    #[must_use]
    pub fn ordered_set(methods: &HashSet<Self>) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|method| methods.contains(method))
            .collect()
    }

    /// Returns whether this method is configured for `user` (and, for biometric, `device_id`).
    ///
    /// Per-user/per-device setup state is ANDed with deployment-level availability:
    /// `smtp_configured` gates email and `oidc_configured` gates OIDC. The remaining methods have
    /// no deployment gate. The caller computes `smtp_configured` and `oidc_configured` (the latter
    /// including license tier and provider presence), so this predicate stays model-level.
    ///
    /// Per-user setup reads `User::totp_enabled` (TOTP), `User::email_mfa_enabled` (email),
    /// `User::openid_sub` (OIDC), and the `biometric_auth` table - keyed on the device for
    /// biometric and on any of the user's devices for mobile-approve. FIDO2 counts only keys
    /// that passed hardware attestation at registration.
    /// `device_id` may be absent during initial enrollment, before the device is created.
    ///
    /// OIDC requires `openid_sub` because MFA re-verifies an existing link rather than creating
    /// one: linking happens at web login or enrollment, so a user must pass through one of those
    /// before OIDC is offered as an MFA method.
    pub async fn is_configured<'e, E: PgExecutor<'e>>(
        self,
        executor: E,
        user: &User<Id>,
        device_id: Option<Id>,
        smtp_configured: bool,
        oidc_configured: bool,
    ) -> sqlx::Result<bool> {
        let configured = match self {
            Self::Totp => user.totp_enabled,
            Self::Email => smtp_configured && user.email_mfa_enabled,
            Self::Oidc => oidc_configured && user.openid_sub.is_some(),
            Self::Biometric => {
                let Some(device_id) = device_id else {
                    return Ok(false);
                };
                BiometricAuth::find_by_device_id(executor, device_id)
                    .await?
                    .is_some()
            }
            Self::MobileApprove => !BiometricAuth::find_by_user_id(executor, user.id)
                .await?
                .is_empty(),
            Self::Fido2 => {
                WebAuthn::exists_for_user(executor, user.id, Some(AuthenticatorKind::Hardware))
                    .await?
            }
        };
        Ok(configured)
    }
}

/// Serializes method sets in a fixed order and rejects duplicates.
pub(crate) mod mfa_method_set_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

    use super::{HashSet, VpnClientMfaMethod};

    pub(crate) fn serialize<S>(
        methods: &HashSet<VpnClientMfaMethod>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        VpnClientMfaMethod::ordered_set(methods).serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<HashSet<VpnClientMfaMethod>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let methods = Vec::<VpnClientMfaMethod>::deserialize(deserializer)?;
        let mut set = HashSet::with_capacity(methods.len());
        for method in methods {
            if !set.insert(method) {
                return Err(de::Error::custom("MFA step methods must be unique"));
            }
        }
        Ok(set)
    }
}

/// Represents a single VPN client session from creation to eventual disconnection
#[derive(Debug, Model)]
#[table(vpn_client_session)]
pub struct VpnClientSession<I = NoId> {
    pub id: I,
    pub location_id: Id,
    pub user_id: Id,
    pub device_id: Id,
    pub created_at: PrimitiveDateTime,
    pub connected_at: Option<PrimitiveDateTime>,
    pub disconnected_at: Option<PrimitiveDateTime>,
    pub is_mfa_session: bool,
    #[model(enum)]
    pub state: VpnClientSessionState,
    #[model(option)]
    pub preshared_key: Option<SecretStringWrapper>,
}

impl VpnClientSession {
    #[must_use]
    pub fn new(
        location_id: Id,
        user_id: Id,
        device_id: Id,
        connected_at: Option<PrimitiveDateTime>,
        is_mfa_session: bool,
    ) -> Self {
        // determine session state
        let state = if connected_at.is_some() {
            VpnClientSessionState::Connected
        } else {
            VpnClientSessionState::New
        };

        Self {
            id: NoId,
            location_id,
            user_id,
            device_id,
            created_at: now_utc(),
            connected_at,
            disconnected_at: None,
            is_mfa_session,
            state,
            preshared_key: None,
        }
    }
}

impl VpnClientSession<Id> {
    pub fn mark_disconnected(&mut self, timestamp: PrimitiveDateTime) {
        self.state = VpnClientSessionState::Disconnected;
        self.disconnected_at = Some(timestamp);
        self.preshared_key = None;
    }

    /// Tries to fetch the latest active session for a given location and device
    ///
    /// A session is considered active if it's state is `New` or `Connected`
    pub async fn try_get_active_session<'e, E: sqlx::PgExecutor<'e>>(
        executor: E,
        location_id: Id,
        device_id: Id,
    ) -> sqlx::Result<Option<Self>> {
        query_as!(
            Self,
            "SELECT id, location_id, user_id, device_id, created_at, connected_at, disconnected_at, \
	            is_mfa_session, state \"state: VpnClientSessionState\", preshared_key \"preshared_key?: _\" \
			FROM vpn_client_session \
			WHERE location_id = $1 AND device_id = $2 AND state IN ('new', 'connected') \
			ORDER BY created_at DESC, id DESC \
			LIMIT 1",
            location_id,
            device_id
        )
        .fetch_optional(executor)
        .await
    }

    /// Fetches the latest active session for every device in a location.
    pub async fn get_all_active_for_location<'e, E: sqlx::PgExecutor<'e>>(
        executor: E,
        location_id: Id,
    ) -> sqlx::Result<Vec<Self>> {
        query_as!(
            Self,
            "SELECT DISTINCT ON (device_id) id, location_id, user_id, device_id, created_at, connected_at, disconnected_at, \
                is_mfa_session, state \"state: VpnClientSessionState\", preshared_key \"preshared_key?: _\" \
            FROM vpn_client_session \
            WHERE location_id = $1 AND state IN ('new', 'connected') \
            ORDER BY device_id, created_at DESC, id DESC",
            location_id,
        )
        .fetch_all(executor)
        .await
    }

    /// Returns latest stats in a given session for each gateway
    pub async fn get_latest_stats_for_all_gateways<'e, E: sqlx::PgExecutor<'e>>(
        &self,
        executor: E,
    ) -> sqlx::Result<Vec<VpnSessionStats<Id>>> {
        query_as!(
            VpnSessionStats,
            "SELECT DISTINCT ON (gateway_id) id, session_id, gateway_id, collected_at, latest_handshake, endpoint, \
            	total_upload, total_download, upload_diff, download_diff
        	FROM vpn_session_stats \
        	WHERE session_id = $1 \
        	ORDER BY gateway_id, collected_at DESC",
            self.id
        )
        .fetch_all(executor)
        .await
    }

    /// Fetch active sessions which have become inactive for a specific location
    pub async fn get_all_inactive_for_location<'e, E: sqlx::PgExecutor<'e>>(
        executor: E,
        location: &WireguardNetwork<Id>,
    ) -> sqlx::Result<Vec<Self>> {
        query_as!(
    		Self,
            "SELECT s.id, location_id, user_id, device_id, created_at, s.connected_at, disconnected_at, \
	            is_mfa_session, state \"state: VpnClientSessionState\", preshared_key \"preshared_key?: _\" \
			FROM vpn_client_session s \
			LEFT JOIN LATERAL ( \
				SELECT latest_handshake \
				FROM vpn_session_stats \
				WHERE session_id = s.id \
				ORDER BY latest_handshake DESC \
				LIMIT 1 \
			) ss ON true \
			WHERE location_id = $1 AND state = 'connected' \
            AND (NOW() - ss.latest_handshake) > $2 * interval '1 second'",
			location.id,
			f64::from(location.peer_disconnect_threshold)
    	).fetch_all(executor).await
    }

    /// Fetch sessions that were created but have not become `connected` within the disconnect threshold
    pub async fn get_never_connected<'e, E: sqlx::PgExecutor<'e>>(
        executor: E,
        location: &WireguardNetwork<Id>,
    ) -> sqlx::Result<Vec<Self>> {
        query_as!(
    		Self,
            "SELECT id, location_id, user_id, device_id, created_at, connected_at, disconnected_at, \
	            is_mfa_session, state \"state: VpnClientSessionState\", preshared_key \"preshared_key?: _\" \
			FROM vpn_client_session \
			WHERE location_id = $1 AND state = 'new' \
            AND (NOW() - created_at) > $2 * interval '1 second'",
			location.id,
			f64::from(location.peer_disconnect_threshold)
    	).fetch_all(executor).await
    }

    /// Fetch all active sessions for a given device in a given location
    pub async fn get_all_active_device_sessions_in_location<'e, E: sqlx::PgExecutor<'e>>(
        executor: E,
        location_id: Id,
        device_id: Id,
    ) -> sqlx::Result<Vec<Self>> {
        query_as!(
    		Self,
            "SELECT id, location_id, user_id, device_id, created_at, connected_at, disconnected_at, \
	            is_mfa_session, state \"state: VpnClientSessionState\", preshared_key \"preshared_key?: _\" \
			FROM vpn_client_session \
			WHERE location_id = $1 AND device_id = $2 AND state IN ('new', 'connected') \
			ORDER BY created_at DESC, id DESC",
			location_id,
			device_id,
    	).fetch_all(executor).await
    }
}

#[cfg(test)]
mod tests {
    use sqlx::{
        PgPool,
        postgres::{PgConnectOptions, PgPoolOptions},
    };

    use super::{VpnClientMfaMethod, VpnClientSession};
    use crate::{
        db::{
            Id, NoId,
            models::{
                Device, DeviceType, User,
                biometric_auth::BiometricAuth,
                webauthn::{AuthenticatorKind, RegistrationSource, WebAuthn},
            },
            setup_pool,
        },
        secret::SecretStringWrapper,
    };

    #[test]
    fn test_vpn_client_session_debug_redacts_preshared_key() {
        let mut session = VpnClientSession::new(1, 2, 3, None, true);
        session.preshared_key = Some(SecretStringWrapper::from("vpn-session-secret"));

        let debug = format!("{session:?}");
        assert!(!debug.contains("vpn-session-secret"));
        assert!(debug.contains("preshared_key: Some("));

        let session = VpnClientSession::new(1, 2, 3, None, false);
        assert!(format!("{session:?}").contains("preshared_key: None"));
    }

    async fn create_user(pool: &PgPool) -> User<Id> {
        User::new(
            "mfa-configured-test",
            None,
            "Test",
            "User",
            "mfa-configured@test.example",
            None,
        )
        .save(pool)
        .await
        .expect("failed to create user")
    }

    async fn create_device(pool: &PgPool, user_id: Id) -> Device<Id> {
        Device::new(
            "mfa-configured-device".to_owned(),
            "mfa-configured-pubkey".to_owned(),
            user_id,
            DeviceType::User,
            None,
            true,
        )
        .save(pool)
        .await
        .expect("failed to create device")
    }

    #[sqlx::test]
    async fn test_is_configured(_: PgPoolOptions, options: PgConnectOptions) {
        let pool = setup_pool(options).await;
        let mut user = create_user(&pool).await;
        let device = create_device(&pool, user.id).await;

        // Nothing set up: every method is unconfigured regardless of deployment availability.
        assert!(
            !VpnClientMfaMethod::Totp
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );
        assert!(
            !VpnClientMfaMethod::Email
                .is_configured(&pool, &user, Some(device.id), true, false)
                .await
                .unwrap()
        );
        assert!(
            !VpnClientMfaMethod::Oidc
                .is_configured(&pool, &user, Some(device.id), false, true)
                .await
                .unwrap()
        );
        assert!(
            !VpnClientMfaMethod::Biometric
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );
        assert!(
            !VpnClientMfaMethod::MobileApprove
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );
        assert!(
            !VpnClientMfaMethod::Fido2
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );

        // TOTP: set up -> configured (no deployment gate).
        user.totp_enabled = true;
        assert!(
            VpnClientMfaMethod::Totp
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );

        // Email: set up AND SMTP configured -> configured.
        user.email_mfa_enabled = true;
        assert!(
            VpnClientMfaMethod::Email
                .is_configured(&pool, &user, Some(device.id), true, false)
                .await
                .unwrap()
        );
        // Email set up but SMTP not configured -> unconfigured.
        assert!(
            !VpnClientMfaMethod::Email
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );

        // OIDC: a linked identity + oidc_configured -> configured.
        user.openid_sub = Some("oidc-sub".to_owned());
        assert!(
            VpnClientMfaMethod::Oidc
                .is_configured(&pool, &user, Some(device.id), false, true)
                .await
                .unwrap()
        );
        // OIDC identity present but oidc_configured false -> unconfigured.
        assert!(
            !VpnClientMfaMethod::Oidc
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );
        // An unlinked user is refused even when OIDC is configured.
        user.openid_sub = None;
        assert!(
            !VpnClientMfaMethod::Oidc
                .is_configured(&pool, &user, Some(device.id), false, true)
                .await
                .unwrap()
        );

        // Biometric: the device has a registered biometric auth -> configured.
        BiometricAuth::new(device.id, "biometric-pubkey".to_owned())
            .save(&pool)
            .await
            .expect("failed to save biometric auth");
        assert!(
            VpnClientMfaMethod::Biometric
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );

        // MobileApprove: the user has a device with a registered biometric auth -> configured.
        assert!(
            VpnClientMfaMethod::MobileApprove
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );

        // FIDO2: only a hardware-attested security key counts. The passkey blob is never
        // deserialized by the predicate, which only asks whether a key row exists.
        let security_key = |authenticator_kind| WebAuthn {
            id: NoId,
            user_id: user.id,
            name: "security-key".to_owned(),
            passkey: Vec::new(),
            authenticator_name: None,
            authenticator_kind,
            registration_source: RegistrationSource::Core,
            attestation_aaguid: None,
            attestation_valid_until: None,
            attestation_chain: None,
            attestation_chain_sha256: None,
            registered_at: None,
        };
        security_key(AuthenticatorKind::Unknown)
            .save(&pool)
            .await
            .expect("failed to save security key");
        assert!(
            !VpnClientMfaMethod::Fido2
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );
        security_key(AuthenticatorKind::Hardware)
            .save(&pool)
            .await
            .expect("failed to save security key");
        assert!(
            VpnClientMfaMethod::Fido2
                .is_configured(&pool, &user, Some(device.id), false, false)
                .await
                .unwrap()
        );
    }
}
