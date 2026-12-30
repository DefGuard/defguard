use std::{
    collections::{HashMap, HashSet},
    fmt::Debug,
    time::Duration,
};

use defguard_common::db::{
    Id,
    models::{Settings, group::Group, user::User},
};
use reqwest::header::AUTHORIZATION;
use sqlx::{PgConnection, PgPool};
use thiserror::Error;
use tokio::sync::mpsc::UnboundedSender;

use super::{
    db::models::{
        openid_provider::{DirectorySyncTarget, OpenIdProvider},
        user_directory_identity::UserDirectoryIdentity,
    },
    ldap::utils::ldap_update_users_state,
};
use crate::{
    enterprise::{
        db::models::openid_provider::DirectorySyncUserBehavior,
        handlers::openid_login::prune_username,
        is_business_license_active,
        ldap::{
            model::ldap_sync_allowed_for_user,
            utils::{ldap_add_users_to_groups, ldap_delete_users, ldap_remove_users_from_groups},
        },
        license::get_cached_license,
        limits::{get_counts, update_counts},
    },
    events::{DirectorySyncEvent, DirectorySyncEventType, LdapSyncEventType},
    grpc::GatewayCommand,
    handlers::user::check_username,
    location_management::LocationManager,
    user_management::UserManager,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_PAGINATION_SLOWDOWN: Duration = Duration::from_millis(100);

fn emit_directory_sync_events(
    dirsync_tx: &UnboundedSender<DirectorySyncEvent>,
    provider: &str,
    events: Vec<DirectorySyncEventType>,
) {
    for event in events {
        if let Err(err) = dirsync_tx.send(DirectorySyncEvent {
            provider: provider.to_owned(),
            event,
        }) {
            error!("Failed to send OIDC directory sync activity log event: {err}");
        }
    }
}

#[derive(Debug, Error)]
pub enum DirectorySyncError {
    #[error("Database error: {0}")]
    DbError(#[from] sqlx::Error),
    #[error(
        "Access token has expired or is not present. An issue may have occured while trying to obtain a new one."
    )]
    AccessTokenExpired,
    #[error("Processing a request to the provider's API failed: {0}")]
    RequestError(String),
    #[error("Failed to build a JWT token, required for communicating with the provider's API: {0}")]
    JWTError(#[from] jsonwebtoken::errors::Error),
    #[error("The selected provider {0} is not supported for directory sync")]
    UnsupportedProvider(String),
    #[error("Directory sync is not configured")]
    NotConfigured,
    #[error("The provided provider configuration is invalid: {0}")]
    InvalidProviderConfiguration(String),
    #[error("Couldn't construct URL from the given string: {0}")]
    InvalidUrl(String),
    #[error("Failed to update network state: {0}")]
    NetworkUpdateError(String),
    #[error("Failed to update user state: {0}")]
    UserUpdateError(String),
    #[error("Failed to create user: {0}")]
    UserCreateError(String),
    #[error("Failed to find user: {0}")]
    UserNotFound(String),
    #[error(
        "Found multiple users with given parameters ({0}) but expected one. Won't proceed further."
    )]
    MultipleUsersFound(String),
}

impl From<reqwest::Error> for DirectorySyncError {
    fn from(err: reqwest::Error) -> Self {
        if err.is_decode() {
            Self::RequestError(format!(
                "There was an error while trying to decode provider's response, it may be malformed: {err}"
            ))
        } else if err.is_timeout() {
            Self::RequestError(format!(
                "The request to the provider's API timed out: {err}"
            ))
        } else {
            Self::RequestError(err.to_string())
        }
    }
}

pub mod google;
pub mod jumpcloud;
pub mod microsoft;
pub mod okta;
#[cfg(test)]
pub mod testprovider;
#[cfg(test)]
pub mod tests;
#[cfg(test)]
pub mod tests_cross_provider;

#[derive(Debug, Serialize, Deserialize)]
pub struct DirectoryGroup {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DirectoryUser {
    pub id: Option<String>,
    pub email: String,
    // Users may be disabled/suspended in the directory
    pub active: bool,
    // Currently only supported for Microsoft Entra
    user_details: Option<DirectoryUserDetails>,
}

// additional user details required for user creation
#[derive(Debug, Serialize, Deserialize)]
pub struct DirectoryUserDetails {
    last_name: String,
    first_name: String,
    phone_number: Option<String>,
}

#[trait_variant::make(Send)]
#[trait_variant::make(Sync)]
trait DirectorySync {
    /// Get all groups in a directory
    async fn get_groups(&self) -> Result<Vec<DirectoryGroup>, DirectorySyncError>;

    /// Get all groups a user is a member of
    async fn get_user_groups(
        &self,
        user_email: &str,
    ) -> Result<Vec<DirectoryGroup>, DirectorySyncError>;

    /// Get all members of a group, returns a list of user emails
    async fn get_group_members(
        &self,
        group: &DirectoryGroup,
        // Some providers (JumpCloud) doesn't return emails of group members, just ids.
        // In such cases, we can use the list of all users in the directory to map ids to emails.
        all_users_helper: Option<&[DirectoryUser]>,
    ) -> Result<Vec<String>, DirectorySyncError>;

    /// Prepare the directory sync client, e.g. get an access token
    async fn prepare(&mut self) -> Result<(), DirectorySyncError>;

    /// Get all users in the directory
    async fn get_all_users(&self) -> Result<Vec<DirectoryUser>, DirectorySyncError>;

    /// Tests the connection to the directory
    async fn test_connection(&self) -> Result<(), DirectorySyncError>;
}

/// This macro generates a boilerplate enum which enables a simple polymorphism for things that implement
/// the DirectorySync trait without having to resolve to fully dynamic dispatch using something like Box<dyn DirectorySync>.
///
///
/// When creating a new provider, make sure that:
/// - The provider main struct is called <PROVIDER>DirectorySync, e.g. GoogleDirectorySync
/// - The provider implements the [`DirectorySync`] trait
/// - You implemented some way to initialize the provider client and added an initialization step in the [`DirectorySyncClient::build`] function
/// - You added the provider name and its client type to the macro invocation below the macro definition
/// - You've implemented your provider logic in a file called the same as your provider but lowercase, e.g. google.rs
// If you have time to refactor the whole thing to use boxes instead, go ahead.
macro_rules! dirsync_clients {
    ($($variant:ident => $client:ty),*) => {
        pub(crate) enum DirectorySyncClient {
            $(
                $variant($client),
            )*
        }

        impl DirectorySync for DirectorySyncClient {
            async fn get_groups(&self) -> Result<Vec<DirectoryGroup>, DirectorySyncError> {
                match self {
                    $(
                        DirectorySyncClient::$variant(client) => client.get_groups().await,
                    )*
                }
            }

            async fn get_user_groups(&self, user_email: &str) -> Result<Vec<DirectoryGroup>, DirectorySyncError> {
                match self {
                    $(
                        DirectorySyncClient::$variant(client) => client.get_user_groups(user_email).await,
                    )*
                }
            }

            async fn get_group_members(&self, group: &DirectoryGroup,
                all_users_helper: Option<&[DirectoryUser]>,
            ) -> Result<Vec<String>, DirectorySyncError> {
                match self {
                    $(
                        DirectorySyncClient::$variant(client) => client.get_group_members(group, all_users_helper).await,
                    )*
                }
            }

            async fn prepare(&mut self) -> Result<(), DirectorySyncError> {
                match self {
                    $(
                        DirectorySyncClient::$variant(client) => client.prepare().await,
                    )*
                }
            }

            async fn get_all_users(&self) -> Result<Vec<DirectoryUser>, DirectorySyncError> {
                match self {
                    $(
                        DirectorySyncClient::$variant(client) => client.get_all_users().await,
                    )*
                }
            }

            async fn test_connection(&self) -> Result<(), DirectorySyncError> {
                match self {
                    $(
                        DirectorySyncClient::$variant(client) => client.test_connection().await,
                    )*
                }
            }
        }
    };
}

#[cfg(test)]
dirsync_clients!(
    Google => google::GoogleDirectorySync,
    Microsoft => microsoft::MicrosoftDirectorySync,
    Okta => okta::OktaDirectorySync,
    TestProvider => testprovider::TestProviderDirectorySync,
    JumpCloud => jumpcloud::JumpCloudDirectorySync
);

#[cfg(not(test))]
dirsync_clients!(
    Google => google::GoogleDirectorySync,
    Microsoft => microsoft::MicrosoftDirectorySync,
    Okta => okta::OktaDirectorySync,
    JumpCloud => jumpcloud::JumpCloudDirectorySync
);

impl DirectorySyncClient {
    /// Builds the current directory sync client based on the current provider settings (provider name), if possible.
    pub(crate) async fn build(pool: &PgPool) -> Result<Self, DirectorySyncError> {
        let provider_settings = OpenIdProvider::get_current(pool)
            .await?
            .ok_or(DirectorySyncError::NotConfigured)?;

        match provider_settings.name.as_str() {
            "Google" => {
                debug!("Google directory sync provider selected");
                match (
                    provider_settings.google_service_account_key.as_ref(),
                    provider_settings.google_service_account_email.as_ref(),
                    provider_settings.admin_email.as_ref(),
                ) {
                    (Some(key), Some(email), Some(admin_email)) => {
                        debug!(
                            "Google directory has all the configuration needed, proceeding with \
                            creating the sync client"
                        );
                        let client = google::GoogleDirectorySync::new(
                            key.expose_secret(),
                            email,
                            admin_email,
                        );
                        debug!("Google directory sync client created");
                        Ok(Self::Google(client))
                    }
                    _ => Err(DirectorySyncError::NotConfigured),
                }
            }
            "Microsoft" => {
                debug!("Microsoft directory sync provider selected");
                let mut client = microsoft::MicrosoftDirectorySync::new(
                    provider_settings.client_id,
                    provider_settings.client_secret.expose_secret().to_owned(),
                    provider_settings.base_url,
                    provider_settings.directory_sync_group_match,
                );
                if let (Some(cert), Some(key)) = (
                    provider_settings.client_certificate,
                    provider_settings.client_private_key,
                ) {
                    client = client.with_certificate(cert, key.expose_secret().to_owned());
                }
                debug!("Microsoft directory sync client created");
                Ok(Self::Microsoft(client))
            }
            "Okta" => {
                if let (Some(jwk), Some(client_id)) = (
                    provider_settings.okta_private_jwk.as_ref(),
                    provider_settings.okta_dirsync_client_id.as_ref(),
                ) {
                    debug!(
                        "Okta directory has all the configuration needed, proceeding with creating \
                        the sync client"
                    );
                    let client = okta::OktaDirectorySync::new(
                        jwk.expose_secret(),
                        client_id,
                        &provider_settings.base_url,
                    );
                    debug!("Okta directory sync client created");
                    Ok(Self::Okta(client))
                } else {
                    Err(DirectorySyncError::InvalidProviderConfiguration(
                        "Okta provider is not configured correctly for Directory Sync. Okta \
                            private key or client id is missing."
                            .to_owned(),
                    ))
                }
            }
            "JumpCloud" => {
                debug!("JumpCloud directory sync provider selected");
                if let Some(key) = provider_settings.jumpcloud_api_key.as_ref() {
                    debug!(
                        "JumpCloud directory has all the configuration needed, proceeding with \
                        creating the sync client"
                    );
                    let client = jumpcloud::JumpCloudDirectorySync::new(
                        key.expose_secret().to_owned(),
                        jumpcloud::api_host_for(&provider_settings.base_url),
                    );
                    debug!("JumpCloud directory sync client created");
                    Ok(Self::JumpCloud(client))
                } else {
                    Err(DirectorySyncError::NotConfigured)
                }
            }
            #[cfg(test)]
            "Test" => Ok(Self::TestProvider(testprovider::TestProviderDirectorySync)),
            _ => Err(DirectorySyncError::UnsupportedProvider(
                provider_settings.name.clone(),
            )),
        }
    }
}

async fn sync_user_groups<T: DirectorySync>(
    directory_sync: &T,
    user: &User<Id>,
    pool: &PgPool,
    gateway_tx: &UnboundedSender<GatewayCommand>,
    ldap_tx: &UnboundedSender<LdapSyncEventType>,
    dirsync_tx: &UnboundedSender<DirectorySyncEvent>,
    provider_name: &str,
) -> Result<(), DirectorySyncError> {
    info!("Syncing groups of user {} with the directory", user.email);
    let directory_groups = directory_sync.get_user_groups(&user.email).await?;
    let directory_group_names: Vec<&str> =
        directory_groups.iter().map(|g| g.name.as_str()).collect();

    debug!(
        "User {} is a member of {} groups in the directory: {:?}",
        user.email,
        directory_groups.len(),
        directory_group_names
    );

    let mut transaction = pool.begin().await?;

    let current_groups = user.member_of(&mut *transaction).await?;
    let current_group_names = current_groups
        .iter()
        .map(|g| g.name.as_str())
        .collect::<Vec<_>>();
    let mut add_to_ldap_groups = HashSet::new();
    let mut remove_from_ldap_groups = HashSet::new();
    let mut dirsync_events = Vec::new();

    debug!(
        "User {} is a member of {} groups in Defguard: {current_group_names:?}",
        user.email,
        current_groups.len()
    );

    for group_name in &directory_group_names {
        if !current_group_names.contains(group_name) {
            let (group, created) = create_and_add_to_group(user, group_name, pool).await?;
            if created {
                dirsync_events.push(DirectorySyncEventType::GroupCreated {
                    group: group.clone(),
                });
            }
            dirsync_events.push(DirectorySyncEventType::GroupMemberAdded {
                group,
                user: user.clone(),
            });
            add_to_ldap_groups.insert(*group_name);
        }
    }

    for current_group in &current_groups {
        if !directory_group_names.contains(&current_group.name.as_str()) {
            debug!(
                "Removing user {} from group {} as they are not a member of it in the directory",
                user.email, current_group.name
            );
            user.remove_from_group(&mut *transaction, current_group)
                .await?;
            dirsync_events.push(DirectorySyncEventType::GroupMemberRemoved {
                group: current_group.clone(),
                user: user.clone(),
            });
            remove_from_ldap_groups.insert(current_group.name.as_str());
        }
    }

    let mut usermgr = UserManager::new();
    usermgr.sync_allowed_user_devices(user, &mut transaction)
        .await
        .map_err(|err| {
            DirectorySyncError::NetworkUpdateError(format!(
            "Failed to sync allowed devices for user {} during directory synchronization: {err}",
            user.email
        ))
        })?;
    transaction.commit().await?;
    usermgr.send(gateway_tx);

    emit_directory_sync_events(dirsync_tx, provider_name, dirsync_events);

    let mut user_groups = HashMap::new();
    user_groups.insert(user, add_to_ldap_groups);
    ldap_add_users_to_groups(user_groups, pool, ldap_tx).await;

    let mut user_groups = HashMap::new();
    user_groups.insert(user, remove_from_ldap_groups);
    ldap_remove_users_from_groups(user_groups, pool, ldap_tx).await;

    Ok(())
}

pub(crate) async fn test_directory_sync_connection(
    pool: &PgPool,
) -> Result<(), DirectorySyncError> {
    if !is_business_license_active() {
        debug!("Enterprise is not enabled, skipping testing directory sync connection");
        return Ok(());
    }

    match DirectorySyncClient::build(pool).await {
        Ok(mut dir_sync) => {
            dir_sync.prepare().await?;
            dir_sync.test_connection().await?;
        }
        Err(err) => {
            error!("Failed to build directory sync client: {err}");
        }
    }

    Ok(())
}

/// Sync user groups with the directory if directory sync is enabled and configured, skip otherwise
pub async fn sync_user_groups_if_configured(
    user: &User<Id>,
    pool: &PgPool,
    gateway_tx: &UnboundedSender<GatewayCommand>,
    ldap_tx: &UnboundedSender<LdapSyncEventType>,
    dirsync_tx: &UnboundedSender<DirectorySyncEvent>,
) -> Result<(), DirectorySyncError> {
    if !is_business_license_active() {
        debug!("Enterprise is not enabled, skipping syncing user groups");
        return Ok(());
    }

    let Some(provider) = OpenIdProvider::get_current(pool).await? else {
        debug!("No OpenID provider configured, skipping syncing user groups");
        return Ok(());
    };
    if !provider.directory_sync_enabled {
        debug!("Directory sync is disabled, skipping syncing user groups");
        return Ok(());
    }
    if !matches!(
        provider.directory_sync_target,
        DirectorySyncTarget::All | DirectorySyncTarget::Groups
    ) {
        debug!(
            "Directory sync target is set to {}, skipping syncing user groups",
            provider.directory_sync_target
        );
        return Ok(());
    }

    match DirectorySyncClient::build(pool).await {
        Ok(mut dir_sync) => {
            dir_sync.prepare().await?;
            sync_user_groups(
                &dir_sync,
                user,
                pool,
                gateway_tx,
                ldap_tx,
                dirsync_tx,
                &provider.name,
            )
            .await?;
        }
        Err(err) => {
            error!("Failed to build directory sync client: {err}");
        }
    }

    Ok(())
}

/// Checks whether a user with the given email address is a member of at least one of the
/// given groups in the directory.
pub(crate) async fn user_in_directory_groups(
    pool: &PgPool,
    user_email: &str,
    groups: &[String],
) -> Result<bool, DirectorySyncError> {
    let mut dir_sync = DirectorySyncClient::build(pool).await?;
    dir_sync.prepare().await?;
    let user_groups = dir_sync.get_user_groups(user_email).await?;
    Ok(user_groups.iter().any(|group| groups.contains(&group.name)))
}

/// Create a group if it doesn't exist and add a user to it if they are not already a member
async fn create_and_add_to_group(
    user: &User<Id>,
    group_name: &str,
    pool: &PgPool,
) -> Result<(Group<Id>, bool), DirectorySyncError> {
    debug!(
        "Creating group {} if it doesn't exist and adding user {group_name} to it if they are not \
        already a member",
        user.email
    );
    let (group, created) = if let Some(group) = Group::find_by_name(pool, group_name).await? {
        debug!("Group {group_name} already exists, skipping creation");
        (group, false)
    } else {
        debug!("Group {group_name} didn't exist, creating it now");
        let new_group = Group::new(group_name).save(pool).await?;
        debug!("Group {group_name} created");
        (new_group, true)
    };

    debug!(
        "Adding user {} to group {group_name} if they are not already a member",
        user.email
    );
    user.add_to_group(pool, &group).await?;
    debug!(
        "User {} was added to group {group_name} if they weren't already a member",
        user.email
    );
    Ok((group, created))
}

/// Sync all users' groups with the directory
async fn sync_all_users_groups<T: DirectorySync>(
    directory_sync: &T,
    pool: &PgPool,
    gateway_tx: &UnboundedSender<GatewayCommand>,
    ldap_tx: &UnboundedSender<LdapSyncEventType>,
    dirsync_tx: &UnboundedSender<DirectorySyncEvent>,
    provider_name: &str,
    all_users: Option<&[DirectoryUser]>,
) -> Result<(), DirectorySyncError> {
    info!("Syncing all users' groups with the directory, this may take a while...");
    let directory_groups = directory_sync.get_groups().await?;
    debug!("Found {} groups to sync", directory_groups.len());

    // Create a map of user: group to apply later
    // It will be used to decide what groups should be removed from the user and what should be added
    let mut user_group_map: HashMap<String, HashSet<&str>> = HashMap::new();
    debug!(
        "Beggining a construction of user-group mapping which will be applied later to Defguard"
    );
    for group in &directory_groups {
        match directory_sync.get_group_members(group, all_users).await {
            Ok(members) => {
                debug!(
                    "Group {} has {} members in the directory, adding them to the user-group \
                    mapping",
                    group.name,
                    members.len()
                );
                for member in members {
                    // insert every user for now, we will filter non-existing users later
                    user_group_map
                        .entry(member)
                        .or_default()
                        .insert(&group.name);
                }
            }
            Err(err) => {
                error!(
                    "Failed to get group members for group {}. Error details: {}",
                    group.name, err
                );
            }
        }
    }

    let mut affected_users = Vec::new();
    let mut dirsync_events = Vec::new();

    let mut transaction = pool.begin().await?;
    let mut usermgr = UserManager::new();
    debug!("User-group mapping construction done, starting to apply the changes to the database");
    let mut admin_count = User::find_admins(&mut *transaction).await?.len();
    for (user, groups) in user_group_map {
        debug!("Syncing groups for user {user}");
        let Some(user) = User::find_by_email(pool, &user).await? else {
            debug!("User {user} not found in the database, skipping group sync");
            continue;
        };

        let current_groups = user.member_of(&mut *transaction).await?;
        let current_group_names = current_groups
            .iter()
            .map(|g| g.name.as_str())
            .collect::<HashSet<_>>();
        debug!(
            "User {} is a member of {} groups in Defguard: {current_groups:?}",
            user.email,
            current_groups.len()
        );
        for current_group in &current_groups {
            debug!(
                "Checking if user {} is still a member of group {} in the directory",
                user.email, current_group.name
            );
            if !groups.contains(current_group.name.as_str()) {
                if current_group.is_admin {
                    if admin_count == 1 {
                        error!(
                            "User {} is the last admin in the system, can't remove them from an \
                            admin group {}",
                            user.email, current_group.name
                        );
                        continue;
                    }
                    debug!(
                        "Removing user {} from group {} as they are not a member of it in the \
                        directory",
                        user.email, current_group.name
                    );
                    user.remove_from_group(&mut *transaction, current_group)
                        .await?;
                    admin_count -= 1;
                    dirsync_events.push(DirectorySyncEventType::GroupMemberRemoved {
                        group: current_group.clone(),
                        user: user.clone(),
                    });
                } else {
                    debug!(
                        "Removing user {} from group {} as they are not a member of it in the \
                        directory",
                        user.email, current_group.name
                    );
                    user.remove_from_group(&mut *transaction, current_group)
                        .await?;
                    dirsync_events.push(DirectorySyncEventType::GroupMemberRemoved {
                        group: current_group.clone(),
                        user: user.clone(),
                    });
                }
            }
        }

        for group in groups {
            let (group, created) = create_and_add_to_group(&user, group, pool).await?;
            if created {
                dirsync_events.push(DirectorySyncEventType::GroupCreated {
                    group: group.clone(),
                });
            }
            if !current_group_names.contains(group.name.as_str()) {
                dirsync_events.push(DirectorySyncEventType::GroupMemberAdded {
                    group,
                    user: user.clone(),
                });
            }
        }

        usermgr
            .sync_allowed_user_devices(&user, &mut transaction)
            .await
            .map_err(|err| {
                DirectorySyncError::NetworkUpdateError(format!(
                    "Failed to sync allowed devices for user {} during directory synchronization: \
                    {err}",
                    user.email
                ))
            })?;

        affected_users.push(user);
    }
    transaction.commit().await?;
    usermgr.send(gateway_tx);

    emit_directory_sync_events(dirsync_tx, provider_name, dirsync_events);

    Box::pin(ldap_update_users_state(
        affected_users.iter_mut().collect::<Vec<_>>(),
        pool,
        gateway_tx,
        ldap_tx,
    ))
    .await;
    info!("Syncing all users' groups done.");
    Ok(())
}

fn is_directory_sync_enabled(provider: Option<&OpenIdProvider<Id>>) -> bool {
    debug!("Checking if directory sync is enabled");
    provider.map_or_else(
        || {
            debug!("No openid provider found, directory sync is disabled");
            false
        },
        |provider_settings| {
            debug!(
                "Directory sync enabled state: {}",
                provider_settings.directory_sync_enabled
            );
            provider_settings.directory_sync_enabled
        },
    )
}

async fn sync_all_users_state(
    pool: &PgPool,
    gateway_tx: &UnboundedSender<GatewayCommand>,
    ldap_tx: &UnboundedSender<LdapSyncEventType>,
    dirsync_tx: &UnboundedSender<DirectorySyncEvent>,
    all_users: &[DirectoryUser],
    allowed_emails: Option<HashSet<String>>,
) -> Result<(), DirectorySyncError> {
    info!("Syncing all users' state with the directory, this may take a while...");
    let mut transaction = pool.begin().await?;
    let settings = OpenIdProvider::get_current(pool)
        .await?
        .ok_or(DirectorySyncError::NotConfigured)?;

    // prepare relevant settings
    let user_behavior = settings.directory_sync_user_behavior;
    let admin_behavior = settings.directory_sync_admin_behavior;
    let prefetch_users = settings.prefetch_users;

    let is_allowed_user = |user: &DirectoryUser| -> bool {
        allowed_emails
            .as_ref()
            .is_none_or(|allowed| allowed.contains(&user.email))
    };

    // split directory users into separate lists for active and inactive users
    let (active_directory_users, inactive_directory_users): (Vec<_>, Vec<_>) = all_users
        .iter()
        .filter(|user| is_allowed_user(user))
        .partition(|user| user.active);

    // prepare a list of user emails for matching users between directory and Defguard
    let all_directory_emails = all_users
        .iter()
        .filter(|user| is_allowed_user(user))
        .map(|u| u.email.as_str())
        .collect::<Vec<&str>>();

    // setup Vecs for tracking user updates
    let mut modified_users = Vec::new();
    let mut deleted_users = Vec::new();
    let mut created_users = Vec::new();
    let mut dirsync_events = Vec::new();
    let mut user_count = get_counts().user();
    let user_limit = get_cached_license()
        .as_ref()
        .and_then(|license| license.limits.as_ref().map(|limits| limits.users));
    let mut blocked_import_notification_sent = false;
    let mut usermgr = UserManager::new();

    sync_inactive_directory_users(
        &mut transaction,
        &inactive_directory_users,
        &mut modified_users,
        &mut dirsync_events,
        &mut usermgr,
    )
    .await?;

    let users_reenabled = sync_active_directory_users(
        &mut transaction,
        &active_directory_users,
        &mut modified_users,
        &mut dirsync_events,
    )
    .await?;

    // TODO: prefetching users is currently only supported for Microsoft Entra
    if prefetch_users && ["Microsoft", "Test"].contains(&settings.name.as_str()) {
        // get emails of all directory users who already exist in Defguard
        let existing_users =
            User::find_many_by_emails(&mut *transaction, &all_directory_emails).await?;
        let existing_user_emails: Vec<&str> = existing_users
            .iter()
            .map(|user| user.email.as_str())
            .collect();

        // find all directory users not present in Defguard
        // if user group filter is configured, only include users who are members of those groups
        let missing_defguard_users: Vec<_> = all_users
            .iter()
            .filter(|user| !existing_user_emails.contains(&user.email.as_str()))
            .filter(|user| is_allowed_user(user))
            .collect();

        // Backfill the directory identity for users who already exist in Defguard but don't have
        // an identity mapping stored yet, e.g. they were created before prefetch was enabled,
        // imported some other way, or have only ever logged in via SSO.
        let directory_ids_by_email: HashMap<&str, &str> = all_users
            .iter()
            .filter_map(|u| u.id.as_deref().map(|id| (u.email.as_str(), id)))
            .collect();
        for existing_user in &existing_users {
            if let Some(&directory_id) = directory_ids_by_email.get(existing_user.email.as_str()) {
                let provider_id = settings.id;
                let existing_identity = UserDirectoryIdentity::find_by_user_and_provider(
                    &mut *transaction,
                    existing_user.id,
                    provider_id,
                )
                .await?;
                if existing_identity.is_none() {
                    let claimed_by = UserDirectoryIdentity::find_user_by_provider_external_id(
                        &mut *transaction,
                        provider_id,
                        directory_id,
                    )
                    .await?;
                    if claimed_by.is_some_and(|user_id| user_id != existing_user.id) {
                        warn!(
                            "Directory id {directory_id} matches Defguard user {} by email, but \
                            is already mapped to a different Defguard user. Skipping identity \
                            backfill.",
                            existing_user.username
                        );
                        continue;
                    }
                    UserDirectoryIdentity::upsert(
                        &mut *transaction,
                        existing_user.id,
                        provider_id,
                        directory_id,
                    )
                    .await?;
                }
            }
        }

        let core_settings = Settings::get_current_settings();

        // create missing users
        for directory_user in missing_defguard_users {
            match &directory_user.user_details {
                None => {
                    error!(
                        "Missing directory user details for user {directory_user:?}. Unable to \
                        create missing Defguard user."
                    );
                }
                Some(details) => {
                    // The directory ID uniquely identifies a user regardless of their email
                    // address. If it matches an existing Defguard user, the user's email was
                    // changed in the directory rather than the user being new. Update the
                    // existing user instead of trying to create a duplicate.
                    if let Some(directory_id) = &directory_user.id
                        && let Some(user_id) =
                            UserDirectoryIdentity::find_user_by_provider_external_id(
                                &mut *transaction,
                                settings.id,
                                directory_id,
                            )
                            .await?
                        && let Some(mut existing_user) =
                            User::find_by_ids(&mut *transaction, &[user_id])
                                .await?
                                .pop()
                    {
                        // Another Defguard user may already occupy the new email address (e.g. a
                        // manually created account). Skip this user.
                        if let Some(conflicting_user) =
                            User::find_by_email(&mut *transaction, &directory_user.email).await?
                            && conflicting_user.id != existing_user.id
                        {
                            error!(
                                "Cannot change email of user {} from {} to {} because that email \
                                is already used by another Defguard user ({}). Skipping.",
                                existing_user.username,
                                existing_user.email,
                                directory_user.email,
                                conflicting_user.username
                            );
                            continue;
                        }

                        info!(
                            "User {} changed email in the directory from {} to {}, updating in \
                            Defguard",
                            existing_user.username, existing_user.email, directory_user.email
                        );
                        let before = existing_user.clone();
                        existing_user.email = directory_user.email.clone();
                        existing_user.first_name = details.first_name.clone();
                        existing_user.last_name = details.last_name.clone();
                        existing_user.phone = details.phone_number.clone();
                        existing_user.save(&mut *transaction).await?;
                        dirsync_events.push(DirectorySyncEventType::UserModified {
                            before,
                            after: existing_user.clone(),
                        });
                        modified_users.push(existing_user);
                        continue;
                    }

                    debug!(
                        "User {directory_user:?} exists in directory but not in Defguard. Creating \
                        new Defguard user.",
                    );

                    // Extract the username from the email address
                    let email = directory_user.email.clone();
                    let username =
                        email
                            .split('@')
                            .next()
                            .ok_or(DirectorySyncError::UserCreateError(format!(
                                "Failed to extract username from email address {email}"
                            )))?;
                    let username = prune_username(username, core_settings.openid_username_handling);
                    check_username(&username).map_err(|err| {
                        DirectorySyncError::UserCreateError(format!(
                            "Username {username} validation failed: {err:?}"
                        ))
                    })?;

                    // Check if user with the same username already exists (usernames are unique).
                    if User::find_by_username(pool, &username).await?.is_some() {
                        return Err(DirectorySyncError::UserCreateError(format!(
                            "User with username {username} already exists"
                        )));
                    }

                    let user = User::new(
                        username,
                        None,
                        details.last_name.clone(),
                        details.first_name.clone(),
                        directory_user.email.clone(),
                        details.phone_number.clone(),
                    );
                    if let Some(limit) = user_limit.filter(|limit| user_count >= *limit) {
                        error!(
                            "Skipping directory sync import of user {} (email: {}) because \
                            license user limit has been reached ({}/{})",
                            user.username, user.email, user_count, limit
                        );
                        if !blocked_import_notification_sent {
                            blocked_import_notification_sent = true;
                            // TODO: send emails
                        }
                        continue;
                    }
                    let new_user = user.save(&mut *transaction).await?;
                    if let Some(directory_id) = &directory_user.id {
                        UserDirectoryIdentity::upsert(
                            &mut *transaction,
                            new_user.id,
                            settings.id,
                            directory_id,
                        )
                        .await?;
                    }
                    user_count += 1;
                    dirsync_events.push(DirectorySyncEventType::UserCreated {
                        user: new_user.clone(),
                    });
                    created_users.push(new_user);
                }
            }
        }
    }

    // get all users present in Defguard but not in directory
    let missing_directory_users = User::exclude(&mut *transaction, &all_directory_emails)
        .await?
        .into_iter()
        .collect::<Vec<User<Id>>>();

    debug!(
        "There are {} users missing from the directory but present in Defguard, deciding what to \
        do next based on the following settings: user action: {user_behavior}, admin action: \
        {admin_behavior}",
        missing_directory_users.len(),
    );
    // Keep the admin count to prevent deleting the last admin
    let mut admin_count = User::find_admins(&mut *transaction).await?.len();

    for mut user in missing_directory_users {
        if user.is_admin(&mut *transaction).await? {
            match admin_behavior {
                DirectorySyncUserBehavior::Keep => {
                    debug!(
                        "Keeping admin {} despite not being present in the directory",
                        user.email
                    );
                }
                DirectorySyncUserBehavior::Disable => {
                    if user.is_active {
                        if admin_count == 1 {
                            error!(
                                "Admin {} is the last admin in the system; can't disable",
                                user.email
                            );
                            continue;
                        }
                        info!(
                            "Disabling admin {} because it is not present in the directory and
                            the admin behavior setting is set to disable",
                            user.email
                        );
                        usermgr.disable_user(&mut user, &mut transaction).await.map_err(|err| {
                            DirectorySyncError::UserUpdateError(format!(
                                "Failed to disable admin {} during directory synchronization: {err}",
                                user.email
                            ))
                        })?;
                        admin_count -= 1;
                        dirsync_events
                            .push(DirectorySyncEventType::UserDisabled { user: user.clone() });
                        modified_users.push(user);
                    } else {
                        debug!(
                            "Admin {} is already disabled in Defguard, skipping",
                            user.email
                        );
                    }
                }
                DirectorySyncUserBehavior::Delete => {
                    if admin_count == 1 {
                        error!(
                            "Admin {} is the last admin in the system, can't delete them",
                            user.email
                        );
                        continue;
                    }
                    info!(
                        "Deleting admin {} because they are not present in the directory",
                        user.email
                    );
                    let sync_ldap = ldap_sync_allowed_for_user(&user, &mut *transaction).await?;
                    usermgr
                        .delete_user_and_cleanup_devices(&user, &mut transaction)
                        .await
                        .map_err(|err| {
                            DirectorySyncError::UserUpdateError(format!(
                                "Failed to delete admin during directory synchronization: {err}"
                            ))
                        })?;
                    if sync_ldap {
                        deleted_users.push(user.clone());
                    }
                    dirsync_events.push(DirectorySyncEventType::UserDeleted { user });
                    admin_count -= 1;
                }
            }
        } else {
            match user_behavior {
                DirectorySyncUserBehavior::Keep => {
                    debug!(
                        "Keeping user {} despite not being present in the directory",
                        user.email
                    );
                }
                DirectorySyncUserBehavior::Disable => {
                    if user.is_active {
                        info!(
                            "Disabling user {} because they are not present in the directory and \
                            the user behavior setting is set to disable",
                            user.email
                        );
                        usermgr.disable_user(&mut user, &mut transaction).await.map_err(|err| {
                            DirectorySyncError::UserUpdateError(format!(
                                "Failed to disable user {} during directory synchronization: {err}",
                                user.email
                            ))
                        })?;
                        dirsync_events
                            .push(DirectorySyncEventType::UserDisabled { user: user.clone() });
                        modified_users.push(user);
                    } else {
                        debug!(
                            "User {} is already disabled in Defguard, skipping",
                            user.email
                        );
                    }
                }
                DirectorySyncUserBehavior::Delete => {
                    info!(
                        "Deleting user {} because they are not present in the directory",
                        user.email
                    );
                    let sync_ldap = ldap_sync_allowed_for_user(&user, &mut *transaction).await?;
                    usermgr
                        .delete_user_and_cleanup_devices(&user, &mut transaction)
                        .await
                        .map_err(|err| {
                            DirectorySyncError::UserUpdateError(format!(
                                "Failed to delete user during directory synchronization: {err}"
                            ))
                        })?;
                    if sync_ldap {
                        deleted_users.push(user.clone());
                    }
                    dirsync_events.push(DirectorySyncEventType::UserDeleted { user });
                }
            }
        }
    }
    debug!("Done processing missing users");

    transaction.commit().await?;
    usermgr.send(gateway_tx);

    if users_reenabled {
        match pool.acquire().await {
            Ok(mut conn) => match LocationManager::sync_all_networks(&mut conn).await {
                Ok(locmgr) => locmgr.send(gateway_tx),
                Err(err) => {
                    error!("Failed to sync all networks after directory user re-enablement: {err}");
                }
            },
            Err(err) => {
                error!(
                    "Failed to acquire a connection to sync networks after directory user \
                    re-enablement: {err}"
                );
            }
        }
    }

    update_counts(pool).await?;

    emit_directory_sync_events(dirsync_tx, &settings.name, dirsync_events);

    // trigger LDAP sync
    ldap_delete_users(deleted_users.iter().collect::<Vec<_>>(), pool, ldap_tx).await;
    Box::pin(ldap_update_users_state(
        modified_users.iter_mut().collect::<Vec<_>>(),
        pool,
        gateway_tx,
        ldap_tx,
    ))
    .await;
    Box::pin(ldap_update_users_state(
        created_users.iter_mut().collect::<Vec<_>>(),
        pool,
        gateway_tx,
        ldap_tx,
    ))
    .await;

    info!("Syncing all users' state with the directory done");

    Ok(())
}

async fn sync_inactive_directory_users(
    transaction: &mut PgConnection,
    inactive_directory_users: &[&DirectoryUser],
    modified_users: &mut Vec<User<Id>>,
    dirsync_events: &mut Vec<DirectorySyncEventType>,
    usermgr: &mut UserManager,
) -> Result<(), DirectorySyncError> {
    // find all active Defguard users disabled in directory
    let disabled_users_emails = inactive_directory_users
        .iter()
        .map(|u| u.email.as_str())
        .collect::<Vec<&str>>();
    let users_to_disable: Vec<User<Id>> =
        User::find_many_by_emails(&mut *transaction, &disabled_users_emails)
            .await?
            .into_iter()
            .filter(|user| user.is_active)
            .collect();

    debug!(
        "There are {} active Defguard users disabled in the directory. Disabling them in Defguard.",
        users_to_disable.len()
    );

    for mut user in users_to_disable {
        if user.is_active {
            debug!(
                "Disabling user {} because they are disabled in the directory",
                user.email
            );
            usermgr
                .disable_user(&mut user, transaction)
                .await
                .map_err(|err| {
                    DirectorySyncError::UserUpdateError(format!(
                        "Failed to disable user {} during directory synchronization: {err}",
                        user.email
                    ))
                })?;
            dirsync_events.push(DirectorySyncEventType::UserDisabled { user: user.clone() });
            modified_users.push(user);
        } else {
            debug!("User {} is already disabled, skipping", user.email);
        }
    }
    debug!("Done processing disabled directory users");

    Ok(())
}

async fn sync_active_directory_users(
    transaction: &mut PgConnection,
    active_directory_users: &[&DirectoryUser],
    modified_users: &mut Vec<User<Id>>,
    dirsync_events: &mut Vec<DirectorySyncEventType>,
) -> Result<bool, DirectorySyncError> {
    // find all inactive Defguard users enabled in directory
    let enabled_users_emails = active_directory_users
        .iter()
        .map(|u| u.email.as_str())
        .collect::<Vec<&str>>();
    let users_to_enable: Vec<User<Id>> =
        User::find_many_by_emails(&mut *transaction, &enabled_users_emails)
            .await?
            .into_iter()
            .filter(|user| !user.is_active)
            .collect();

    debug!(
        "There are {} inactive Defguard users enabled in the directory. Enabling them in Defguard.",
        users_to_enable.len()
    );
    let mut users_reenabled = false;
    for mut user in users_to_enable {
        if user.is_active {
            debug!("User {} is already enabled, skipping", user.email);
            continue;
        }
        debug!(
            "Enabling user {} because it is enabled in the directory and disabled in Defguard",
            user.email
        );
        user.is_active = true;
        user.save(&mut *transaction).await?;
        users_reenabled = true;
        dirsync_events.push(DirectorySyncEventType::UserEnabled { user: user.clone() });
        modified_users.push(user);
    }
    debug!("Done processing active directory users");

    Ok(users_reenabled)
}

// The default inverval for the directory sync job
const DIRECTORY_SYNC_INTERVAL: u64 = 60 * 10;

/// Used to inform the utility thread how often it should perform the directory sync job.
/// See [`run_utility_thread`] for more details.
pub(crate) async fn get_directory_sync_interval(pool: &PgPool) -> u64 {
    if let Ok(Some(provider_settings)) = OpenIdProvider::get_current(pool).await {
        provider_settings
            .directory_sync_interval
            .try_into()
            .unwrap_or(DIRECTORY_SYNC_INTERVAL)
    } else {
        DIRECTORY_SYNC_INTERVAL
    }
}

// Performs the directory sync job. This function is called by the utility thread.
pub(crate) async fn do_directory_sync(
    pool: &PgPool,
    gateway_tx: &UnboundedSender<GatewayCommand>,
    ldap_tx: &UnboundedSender<LdapSyncEventType>,
    dirsync_tx: &UnboundedSender<DirectorySyncEvent>,
) -> Result<(), DirectorySyncError> {
    if !is_business_license_active() {
        debug!("Enterprise is not enabled, skipping performing directory sync");
        return Ok(());
    }

    // TODO: Reduce the amount of times those settings are retrieved in the whole directory sync
    // process.
    let provider = OpenIdProvider::get_current(pool).await?;

    if !is_directory_sync_enabled(provider.as_ref()) {
        debug!("Directory sync is disabled, skipping performing directory sync");
        return Ok(());
    }

    let provider = provider.ok_or(DirectorySyncError::NotConfigured)?;

    let sync_target = provider.directory_sync_target;
    let provider_name = provider.name.clone();
    let user_groups_filter = provider
        .directory_sync_user_groups
        .clone()
        .unwrap_or_default();

    match DirectorySyncClient::build(pool).await {
        Ok(mut dir_sync) => {
            // TODO: Directory sync's access token is dropped every time, find a way to preserve it
            // Same goes for Etags, those could be used to reduce the amount of data transferred.
            // Some way of preserving them should be implemented.
            dir_sync.prepare().await?;

            // This is an optimization, both sync_all_users_state and sync_all_users_groups depend
            // on it so we might as well get all users once and pass it to both functions.
            let mut all_users = None;

            if matches!(
                sync_target,
                DirectorySyncTarget::All | DirectorySyncTarget::Users
            ) {
                let users = dir_sync.get_all_users().await?;

                // If a user group filter is configured, build a set of emails of users who are
                // members of those groups. Only those users are considered for syncing (state
                // updates and, when supported by the provider, prefetch/import of new users).
                // When the filter is empty we pass None and consider everyone.
                let allowed_emails = if user_groups_filter.is_empty() {
                    None
                } else {
                    let groups = dir_sync.get_groups().await?;
                    // get_groups() may itself be limited by the membership sync group filter (directory_sync_group_match),
                    // so groups configured here must also be included there if that filter is in use.
                    for group_name in &user_groups_filter {
                        if !groups.iter().any(|group| &group.name == group_name) {
                            warn!(
                                "Group '{group_name}' configured for user sync was not found among the directory groups, its members won't be synced.
                                Make sure the group name is correct and that it's also included in the membership sync group filter, if one is defined."
                            );
                        }
                    }
                    let mut emails = HashSet::new();
                    for group in groups
                        .iter()
                        .filter(|group| user_groups_filter.contains(&group.name))
                    {
                        match dir_sync.get_group_members(group, Some(&users)).await {
                            Ok(members) => {
                                debug!(
                                    "Adding {} members of group '{}' to the set of users allowed to sync",
                                    members.len(),
                                    group.name
                                );
                                emails.extend(members);
                            }
                            Err(err) => {
                                error!(
                                    "Failed to get members of group '{}' for the user sync filter, \
                                    aborting the sync to avoid acting on an incomplete list of \
                                    allowed users: {err}",
                                    group.name
                                );
                                return Err(err);
                            }
                        }
                    }
                    Some(emails)
                };

                sync_all_users_state(
                    pool,
                    gateway_tx,
                    ldap_tx,
                    dirsync_tx,
                    &users,
                    allowed_emails,
                )
                .await?;
                all_users = Some(users);
            }
            if matches!(
                sync_target,
                DirectorySyncTarget::All | DirectorySyncTarget::Groups
            ) {
                // Sometimes we don't even need to query all users, this is an optimization to
                // reduce the amount of data transferred.
                let users_to_pass = match dir_sync {
                    DirectorySyncClient::JumpCloud(_) => {
                        if all_users.is_none() {
                            // JumpCloud doesn't return emails of group members, so we need to pass
                            // all users to the get_user_groups method to map ids to emails.
                            Some(dir_sync.get_all_users().await?)
                        } else {
                            all_users
                        }
                    }
                    _ => None, // No need to pass all users for other providers, for the time being.
                };
                sync_all_users_groups(
                    &dir_sync,
                    pool,
                    gateway_tx,
                    ldap_tx,
                    dirsync_tx,
                    &provider_name,
                    users_to_pass.as_deref(),
                )
                .await?;
            }
        }
        Err(err) => {
            error!("Failed to build directory sync client: {err}");
        }
    }

    Ok(())
}

// Helpers shared between the directory sync providers

/// Parse a reqwest response and return the JSON body if the response is OK, otherwise map an error
/// to a DirectorySyncError::RequestError.
/// The context_message is used to provide more context to the error message.
async fn parse_response<T>(
    response: reqwest::Response,
    context_message: &str,
) -> Result<T, DirectorySyncError>
where
    T: serde::de::DeserializeOwned,
{
    let status = &response.status();
    match status {
        &reqwest::StatusCode::OK => {
            let json: serde_json::Value = response.json().await?;
            Ok(serde_json::from_value(json).map_err(|err| {
                DirectorySyncError::RequestError(format!("{context_message} Error: {err}"))
            })?)
        }
        _ => Err(DirectorySyncError::RequestError(format!(
            "{context_message} Code returned: {status}. Details: {}",
            response.text().await?
        ))),
    }
}

/// Make a GET request to the given URL with the given token and query parameters
async fn make_get_request(
    url: &str,
    token: &str,
    query: Option<&[(&str, &str)]>,
) -> Result<reqwest::Response, DirectorySyncError> {
    let client = reqwest::Client::new();
    let query = query.unwrap_or_default();
    let response = client
        .get(url)
        .query(query)
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await;
    match response {
        Ok(response) => {
            if response.status().is_success() {
                Ok(response)
            } else {
                Err(DirectorySyncError::RequestError(format!(
                    "Failed to make GET request to {url}. Status code: {}. Details: {}",
                    response.status(),
                    response.text().await?
                )))
            }
        }
        Err(err) => Err(DirectorySyncError::RequestError(format!(
            "Failed to make GET request to {url}: {err}"
        ))),
    }
}
