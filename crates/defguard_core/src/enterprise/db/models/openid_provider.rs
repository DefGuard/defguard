use std::fmt;

use defguard_certs::{CertificateInfo, parse_pem_certificate};
use defguard_common::{
    db::{Id, NoId},
    secret::SecretStringWrapper,
};
use defguard_proto::client_types::OpenIdProviderKind as ProtoOpenIdProviderKind;
use model_derive::Model;
use sqlx::{PgExecutor, PgPool, Type, query, query_as};
use time::PrimitiveDateTime;

// The behavior when a user is deleted from the directory
// Keep: Keep the user, despite being deleted from the external provider's directory
// Disable: Disable the user
// Delete: Delete the user
#[derive(Clone, Deserialize, Serialize, PartialEq, Type, Debug)]
#[sqlx(type_name = "dirsync_user_behavior", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum DirectorySyncUserBehavior {
    Keep,
    Disable,
    Delete,
}

impl fmt::Display for DirectorySyncUserBehavior {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Keep => "keep",
            Self::Disable => "disable",
            Self::Delete => "delete",
        })
    }
}

impl From<String> for DirectorySyncUserBehavior {
    fn from(s: String) -> Self {
        match s.to_lowercase().as_str() {
            "keep" => Self::Keep,
            "disable" => Self::Disable,
            "delete" => Self::Delete,
            _ => {
                warn!("Unknown directory sync user behavior passed: {s}");
                Self::Keep
            }
        }
    }
}

// What to sync from the directory
// All: Sync both users and groups
// Users: Sync only users and their state
// Groups: Sync only groups (members without their state)
#[derive(Clone, Deserialize, Serialize, PartialEq, Type, Debug)]
#[sqlx(type_name = "dirsync_target", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum DirectorySyncTarget {
    All,
    Users,
    Groups,
}

impl fmt::Display for DirectorySyncTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::All => "all",
            Self::Users => "users",
            Self::Groups => "groups",
        })
    }
}

impl From<String> for DirectorySyncTarget {
    fn from(s: String) -> Self {
        match s.to_lowercase().as_str() {
            "all" => Self::All,
            "users" => Self::Users,
            "groups" => Self::Groups,
            _ => {
                warn!("Unknown directory sync target passed: {s}");
                Self::All
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sqlx(type_name = "openid_provider_kind")]
pub enum OpenIdProviderKind {
    Custom,
    Google,
    Microsoft,
    Okta,
    JumpCloud,
    Zitadel,
    Keycloak,
}

impl From<&OpenIdProviderKind> for ProtoOpenIdProviderKind {
    fn from(kind: &OpenIdProviderKind) -> Self {
        match kind {
            OpenIdProviderKind::Custom => Self::Custom,
            OpenIdProviderKind::Google => Self::Google,
            OpenIdProviderKind::Microsoft => Self::Microsoft,
            OpenIdProviderKind::Okta => Self::Okta,
            OpenIdProviderKind::JumpCloud => Self::Jumpcloud,
            OpenIdProviderKind::Zitadel => Self::Zitadel,
            OpenIdProviderKind::Keycloak => Self::Keycloak,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Model, PartialEq, Serialize)]
pub struct OpenIdProvider<I = NoId> {
    pub id: I,
    pub name: String,
    pub base_url: String,
    #[model(enum)]
    pub kind: OpenIdProviderKind,
    pub client_id: String,
    #[model(secret)]
    #[serde(skip_serializing)]
    pub client_secret: SecretStringWrapper,
    pub display_name: Option<String>,
    // Specific stuff for Google
    #[model(secret)]
    #[serde(skip_serializing)]
    pub google_service_account_key: Option<SecretStringWrapper>,
    pub google_service_account_email: Option<String>,
    pub admin_email: Option<String>,
    pub directory_sync_enabled: bool,
    // How often to sync the directory in seconds
    pub directory_sync_interval: i32,
    #[model(enum)]
    pub directory_sync_user_behavior: DirectorySyncUserBehavior,
    #[model(enum)]
    pub directory_sync_admin_behavior: DirectorySyncUserBehavior,
    #[model(enum)]
    pub directory_sync_target: DirectorySyncTarget,
    // Specific stuff for Okta
    #[model(secret)]
    #[serde(skip_serializing)]
    pub okta_private_jwk: Option<SecretStringWrapper>,
    // The client ID of the directory sync app specifically
    pub okta_dirsync_client_id: Option<String>,
    #[model(ref)]
    // The groups to sync from the directory, exact match
    pub directory_sync_group_match: Vec<String>,
    #[model(secret)]
    #[serde(skip_serializing)]
    pub jumpcloud_api_key: Option<SecretStringWrapper>,
    // Fetch all users from directory and create them in Defguard
    // TODO: currently only supported for Microsoft
    pub prefetch_users: bool,
    pub disable_password_management: bool,
    #[model(option_ref)]
    // If set, only users who are members of these groups will be imported by the user prefetch
    pub directory_sync_user_groups: Option<Vec<String>>,
    // A set key selects certificate authentication, and `client_secret` is then empty.
    #[serde(skip_serializing)]
    pub client_certificate: Option<String>,
    #[model(secret)]
    #[serde(skip_serializing)]
    pub client_private_key: Option<SecretStringWrapper>,
}

impl<I> OpenIdProvider<I> {
    /// Expiry of the stored client certificate, also when it has already expired.
    #[must_use]
    pub fn client_certificate_expiry(&self) -> Option<PrimitiveDateTime> {
        let cert_der = parse_pem_certificate(self.client_certificate.as_deref()?).ok()?;
        CertificateInfo::from_der(&cert_der)
            .ok()
            .map(|info| info.not_after)
    }
}

impl OpenIdProvider {
    #[must_use]
    pub fn new<S: Into<String>>(
        name: S,
        base_url: S,
        kind: OpenIdProviderKind,
        client_id: S,
        client_secret: SecretStringWrapper,
        display_name: Option<String>,
        google_service_account_key: Option<SecretStringWrapper>,
        google_service_account_email: Option<String>,
        admin_email: Option<String>,
        directory_sync_enabled: bool,
        directory_sync_interval: i32,
        directory_sync_user_behavior: DirectorySyncUserBehavior,
        directory_sync_admin_behavior: DirectorySyncUserBehavior,
        directory_sync_target: DirectorySyncTarget,
        okta_private_jwk: Option<SecretStringWrapper>,
        okta_dirsync_client_id: Option<String>,
        directory_sync_group_match: Vec<String>,
        jumpcloud_api_key: Option<SecretStringWrapper>,
        prefetch_users: bool,
        disable_password_management: bool,
        directory_sync_user_groups: Option<Vec<String>>,
    ) -> Self {
        Self {
            id: NoId,
            name: name.into(),
            base_url: base_url.into(),
            kind,
            client_id: client_id.into(),
            client_secret,
            display_name,
            google_service_account_key,
            google_service_account_email,
            admin_email,
            directory_sync_enabled,
            directory_sync_interval,
            directory_sync_user_behavior,
            directory_sync_admin_behavior,
            directory_sync_target,
            okta_private_jwk,
            okta_dirsync_client_id,
            directory_sync_group_match,
            jumpcloud_api_key,
            prefetch_users,
            disable_password_management,
            directory_sync_user_groups,
            client_certificate: None,
            client_private_key: None,
        }
    }

    pub(crate) async fn upsert(self, pool: &PgPool) -> sqlx::Result<OpenIdProvider<Id>> {
        if let Some(provider) = OpenIdProvider::<Id>::get_current(pool).await? {
            query!(
                "UPDATE openidprovider SET name = $1, base_url = $2, kind = $3, client_id = $4, \
                client_secret = $5, display_name = $6, google_service_account_key = $7, \
                google_service_account_email = $8, admin_email = $9, directory_sync_enabled = $10, \
                directory_sync_interval = $11, directory_sync_user_behavior = $12, \
                directory_sync_admin_behavior = $13, directory_sync_target = $14, \
                okta_private_jwk = $15, okta_dirsync_client_id = $16, \
                directory_sync_group_match = $17, jumpcloud_api_key = $18, prefetch_users = $19, \
                disable_password_management = $20, \
                directory_sync_user_groups = $21, client_certificate = $22, \
                client_private_key = $23 \
                WHERE id = $24",
                self.name,
                self.base_url,
                self.kind as OpenIdProviderKind,
                self.client_id,
                self.client_secret as SecretStringWrapper,
                self.display_name,
                self.google_service_account_key as Option<SecretStringWrapper>,
                self.google_service_account_email,
                self.admin_email,
                self.directory_sync_enabled,
                self.directory_sync_interval,
                self.directory_sync_user_behavior as DirectorySyncUserBehavior,
                self.directory_sync_admin_behavior as DirectorySyncUserBehavior,
                self.directory_sync_target as DirectorySyncTarget,
                self.okta_private_jwk as Option<SecretStringWrapper>,
                self.okta_dirsync_client_id,
                &self.directory_sync_group_match,
                self.jumpcloud_api_key as Option<SecretStringWrapper>,
                self.prefetch_users,
                self.disable_password_management,
                self.directory_sync_user_groups.as_deref(),
                self.client_certificate,
                self.client_private_key as Option<SecretStringWrapper>,
                provider.id,
            )
            .execute(pool)
            .await?;

            Ok(provider)
        } else {
            self.save(pool).await
        }
    }
}

impl OpenIdProvider<Id> {
    pub async fn find_by_name<'e, E>(executor: E, name: &str) -> sqlx::Result<Option<Self>>
    where
        E: PgExecutor<'e>,
    {
        query_as!(
            OpenIdProvider,
            "SELECT id, name, base_url, kind \"kind: OpenIdProviderKind\", client_id, client_secret, display_name, \
            google_service_account_key \"google_service_account_key?: _\", google_service_account_email, admin_email, directory_sync_enabled,
            directory_sync_interval, directory_sync_user_behavior  \"directory_sync_user_behavior: DirectorySyncUserBehavior\", \
            directory_sync_admin_behavior  \"directory_sync_admin_behavior: DirectorySyncUserBehavior\", \
            directory_sync_target  \"directory_sync_target: DirectorySyncTarget\", \
            okta_private_jwk \"okta_private_jwk?: _\", okta_dirsync_client_id, directory_sync_group_match, \
            jumpcloud_api_key \"jumpcloud_api_key?: _\", prefetch_users, \
            disable_password_management, \
            directory_sync_user_groups, client_certificate, \
            client_private_key \"client_private_key?: _\" \
            FROM openidprovider WHERE name = $1",
            name
        )
        .fetch_optional(executor)
        .await
    }

    pub async fn get_current<'e, E>(executor: E) -> sqlx::Result<Option<Self>>
    where
        E: PgExecutor<'e>,
    {
        query_as!(
            OpenIdProvider,
            "SELECT id, name, base_url, kind \"kind: OpenIdProviderKind\", client_id, client_secret, display_name, \
            google_service_account_key \"google_service_account_key?: _\", google_service_account_email, admin_email, directory_sync_enabled, \
            directory_sync_interval, directory_sync_user_behavior \"directory_sync_user_behavior: DirectorySyncUserBehavior\", \
            directory_sync_admin_behavior  \"directory_sync_admin_behavior: DirectorySyncUserBehavior\", \
            directory_sync_target  \"directory_sync_target: DirectorySyncTarget\", \
            okta_private_jwk \"okta_private_jwk?: _\", okta_dirsync_client_id, directory_sync_group_match, \
            jumpcloud_api_key \"jumpcloud_api_key?: _\", prefetch_users, \
            disable_password_management, \
            directory_sync_user_groups, client_certificate, \
            client_private_key \"client_private_key?: _\" \
            FROM openidprovider LIMIT 1"
        )
        .fetch_optional(executor)
        .await
    }

    /// Returns whether the currently-configured OIDC provider (if any) has password
    /// management disabled for its users. Returns `false` when no provider is configured.
    pub async fn current_disables_password_management<'e, E>(executor: E) -> sqlx::Result<bool>
    where
        E: PgExecutor<'e>,
    {
        Ok(Self::get_current(executor)
            .await?
            .is_some_and(|provider| provider.disable_password_management))
    }
}
