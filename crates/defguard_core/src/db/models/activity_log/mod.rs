use defguard_common::db::{Id, NoId};
use ipnetwork::IpNetwork;
use model_derive::Model;
use sqlx::{FromRow, Type};
use time::PrimitiveDateTime;

pub mod metadata;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sqlx(type_name = "activity_log_module", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ActivityLogModule {
    Defguard,
    Client,
    Vpn,
    Enrollment,
    Posture,
    ActiveDirectory,
    Ldap,
    OidcDirectorySync,
}

/// Represents activity log event type as it's stored in the DB
///
/// To make searching and exporting the type is stored as text and not a custom Postgres enum.
/// Variant names are renamed to `snake_case` so `UserLogin` becomes `user_login` in the DB table.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    // Authentication
    UserLogin,
    UserLoginFailed,
    UserMfaLogin,
    UserMfaLoginFailed,
    RecoveryCodeUsed,
    UserLogout,
    // MFA management
    MfaDisabled,
    UserMfaDisabled,
    MfaTotpDisabled,
    MfaTotpEnabled,
    MfaEmailDisabled,
    MfaEmailEnabled,
    MfaSecurityKeyAdded,
    MfaSecurityKeyRemoved,
    // User management
    UserAdded,
    UserImportBlocked,
    UserRemoved,
    UserModified,
    UserGroupsModified,
    UserEnabled,
    UserDisabled,
    PasswordChanged,
    PasswordChangedByAdmin,
    PasswordReset,
    // Device management
    DeviceAdded,
    DeviceRemoved,
    DeviceModified,
    DeviceVerified,
    DeviceVerificationRevoked,
    DeviceBlocked,
    DeviceEnabled,
    DeviceVerificationStarted,
    DeviceVerificationCancelled,
    NetworkDeviceAdded,
    NetworkDeviceRemoved,
    NetworkDeviceModified,
    NetworkDeviceVerified,
    NetworkDeviceVerificationRevoked,
    NetworkDeviceBlocked,
    NetworkDeviceEnabled,
    // activity log stream
    ActivityLogStreamCreated,
    ActivityLogStreamModified,
    ActivityLogStreamRemoved,
    ClientConfigurationTokenAdded,
    // OpenID app management
    OpenIdAppAdded,
    OpenIdAppRemoved,
    OpenIdAppModified,
    OpenIdAppStateChanged,
    // OpenID provider management
    OpenIdProviderRemoved,
    OpenIdProviderModified,
    // VPN location management
    VpnLocationAdded,
    VpnLocationRemoved,
    VpnLocationModified,
    // VPN client events
    VpnClientConnected,
    VpnClientDisconnected,
    VpnClientMfaConnected,
    VpnClientMfaDisconnected,
    VpnClientMfaSuccess,
    VpnClientMfaFailed,
    VpnClientMfaAborted,
    VpnClientSessionSuperseded,
    VpnClientMfaSessionSuperseded,
    VpnClientMfaLoginSuperseded,
    // Enrollment events
    EnrollmentTokenAdded,
    EnrollmentStarted,
    EnrollmentDeviceAdded,
    EnrollmentCompleted,
    PasswordResetRequested,
    PasswordResetStarted,
    PasswordResetCompleted,
    // API token management,
    ApiTokenAdded,
    ApiTokenRemoved,
    ApiTokenRenamed,
    // Settings management
    SettingsUpdated,
    SettingsUpdatedPartial,
    SettingsDefaultBrandingRestored,
    EnterpriseSettingsUpdated,
    // Groups management
    GroupsBulkAssigned,
    GroupAdded,
    GroupModified,
    GroupRemoved,
    GroupMemberAdded,
    GroupMemberRemoved,
    GroupMembersModified,
    // WebHook management
    WebHookAdded,
    WebHookModified,
    WebHookRemoved,
    WebHookStateChanged,
    // Authentication key management
    AuthenticationKeyAdded,
    AuthenticationKeyRemoved,
    AuthenticationKeyRenamed,
    // User SNAT bindings management
    UserSnatBindingAdded,
    UserSnatBindingRemoved,
    UserSnatBindingModified,
    // Proxy management
    ProxyModified,
    ProxyDeleted,
    // Gateway management
    GatewayModified,
    GatewayDeleted,
    GatewayConnected,
    GatewayDisconnected,
    ProxyConnected,
    ProxyDisconnected,
    // Device posture management
    DevicePostureCreated,
    DevicePostureUpdated,
    DevicePostureDeleted,
    DevicePostureDuplicated,
    DevicePostureLocationsAssigned,
    LocationPosturesAssigned,
    // MFA flow management
    MfaFlowCreated,
    MfaFlowUpdated,
    MfaFlowDeleted,
    LocationMfaFlowsAssigned,
    DevicePostureCheckPassed,
    DevicePostureCheckFailed,
    // LDAP sync events
    LdapSyncUserCreated,
    LdapSyncUserDeleted,
    LdapSyncUserModified,
    LdapSyncUserEnabled,
    LdapSyncUserDisabled,
    LdapSyncGroupCreated,
    LdapSyncGroupMemberAdded,
    LdapSyncGroupMemberRemoved,
    LdapSyncOutboundUserCreated,
    LdapSyncOutboundUserDeleted,
    LdapSyncOutboundUserModified,
    LdapSyncOutboundUserEnabled,
    LdapSyncOutboundUserDisabled,
    LdapSyncOutboundGroupMemberAdded,
    LdapSyncOutboundGroupMemberRemoved,
    // OIDC directory sync events
    OidcDirectorySyncUserCreated,
    OidcDirectorySyncUserDeleted,
    OidcDirectorySyncUserModified,
    OidcDirectorySyncUserEnabled,
    OidcDirectorySyncUserDisabled,
    OidcDirectorySyncGroupCreated,
    OidcDirectorySyncGroupMemberAdded,
    OidcDirectorySyncGroupMemberRemoved,
}

#[derive(Model, FromRow, Serialize)]
#[table(activity_log_event)]
pub struct ActivityLogEvent<I = NoId> {
    pub id: I,
    #[serde(with = "defguard_common::time_utils::serde_naive")]
    pub timestamp: PrimitiveDateTime,
    #[model(option)]
    pub user_id: Option<Id>,
    pub username: String,
    pub location: Option<String>,
    #[model(option)]
    pub ip: Option<IpNetwork>,
    #[model(enum)]
    pub event: EventType,
    #[model(enum)]
    pub module: ActivityLogModule,
    pub device: String,
    pub description: Option<String>,
    pub metadata: Option<serde_json::Value>,
}
