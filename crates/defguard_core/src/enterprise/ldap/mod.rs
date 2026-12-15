use std::{collections::HashSet, future::Future};

use defguard_common::db::{
    Id,
    models::{
        Settings, User,
        group::Group,
        settings::{LdapSyncStatus, update_current_settings},
    },
};
#[cfg(not(test))]
use ldap3::Ldap;
use ldap3::{Mod, dn_escape, ldap_escape};
use model::UserObjectClass;
use rand::Rng;
use sqlx::PgPool;
use sync::{get_ldap_sync_status, is_ldap_desynced, set_ldap_sync_status};
use tokio::sync::mpsc::UnboundedSender;

use self::error::LdapError;
use crate::{
    enterprise::{
        is_business_license_active,
        ldap::{
            dn::unescape_value,
            model::{
                Dn, UAC_NORMAL_ACCOUNT, extract_dn_path, group_in_list, has_obj_class,
                ldap_sync_allowed_for_user, split_first_rdn, uac_from_entry, uac_with_active,
                user_as_ldap_attrs, user_as_ldap_mod, user_from_searchentry,
            },
        },
        limits::update_counts,
    },
    events::LdapSyncEventType,
    grpc::GatewayCommand,
};

#[cfg(not(test))]
pub mod client;
pub mod dn;
pub mod error;
pub mod hash;
pub mod migration;
pub mod model;
pub mod sync;
#[cfg(test)]
pub mod test_client;
pub mod utils;

/// Performs LDAP synchronization if enabled and enterprise features are available.
///
/// This function may trigger either full and incremental sync based on the current sync status.
/// Sets LDAP sync status to OutOfSync if any errors occur during the process.
pub(crate) async fn do_ldap_sync(
    pool: &PgPool,
    wg_tx: &UnboundedSender<GatewayCommand>,
    ldap_tx: &UnboundedSender<LdapSyncEventType>,
) -> Result<(), LdapError> {
    debug!("Starting LDAP sync, if enabled");
    let mut settings = Settings::get_current_settings();

    // Mark as out of sync only if we can't propagate changes to LDAP, as it
    // doesn't matter for the sync status if we can't pull changes.
    if !settings.ldap_enabled {
        debug!("LDAP is disabled, not performing LDAP sync");
        if get_ldap_sync_status() == LdapSyncStatus::InSync {
            set_ldap_sync_status(LdapSyncStatus::OutOfSync, pool).await?;
        }
        return Ok(());
    }

    if !settings.ldap_sync_enabled {
        debug!("LDAP sync is disabled, not performing LDAP sync");
        return Ok(());
    }

    if !is_business_license_active() {
        info!(
            "Enterprise features are disabled, not performing LDAP sync and automatically \
            disabling it"
        );
        settings.ldap_sync_enabled = false;
        update_current_settings(pool, settings).await?;
        return Err(LdapError::EnterpriseDisabled("LDAP sync".to_owned()));
    }

    if is_ldap_desynced() {
        info!("LDAP is considered to be desynced, doing a full sync");
    } else {
        info!("Ldap is not considered to be desynced, doing an incremental sync");
        debug!(
            "Because of incremental sync, LDAP authority will be selected to pull changes from LDAP"
        );
    }

    let mut ldap_connection = match LDAPConnection::create().await {
        Ok(connection) => connection,
        Err(err) => {
            set_ldap_sync_status(LdapSyncStatus::OutOfSync, pool).await?;
            return Err(err);
        }
    };

    if let Err(err) = ldap_connection
        .sync(pool, is_ldap_desynced(), wg_tx, ldap_tx)
        .await
    {
        set_ldap_sync_status(LdapSyncStatus::OutOfSync, pool).await?;
        return Err(err);
    }
    set_ldap_sync_status(LdapSyncStatus::InSync, pool).await?;

    let _ = update_counts(pool).await;

    info!("LDAP sync completed");

    Ok(())
}

/// Convenience function to run a function that performs an LDAP operation and handle the result
/// appropriately, setting the LDAP sync status to Desynced if an error is encountered.
pub(crate) async fn with_ldap_status<T, F>(pool: &PgPool, f: F) -> Result<T, LdapError>
where
    F: Future<Output = Result<T, LdapError>>,
{
    let settings = Settings::get_current_settings();
    if !is_business_license_active() {
        info!("Enterprise features are disabled, not performing LDAP operation");
        set_ldap_sync_status(LdapSyncStatus::OutOfSync, pool).await?;
        return Err(LdapError::EnterpriseDisabled("LDAP".to_owned()));
    }

    if !settings.ldap_enabled {
        debug!("LDAP is disabled, not performing LDAP operation");
        set_ldap_sync_status(LdapSyncStatus::OutOfSync, pool).await?;
        return Err(LdapError::MissingSettings("LDAP is disabled".into()));
    }

    if settings.ldap_sync_enabled && get_ldap_sync_status() == LdapSyncStatus::OutOfSync {
        warn!("LDAP is considered to be desynced, not performing LDAP operation");
        return Err(LdapError::Desynced);
    }

    match f.await {
        Ok(result) => Ok(result),
        Err(e) => {
            error!("Encountered an error while performing LDAP operation: {e:?}");
            if let Err(status_err) = set_ldap_sync_status(LdapSyncStatus::OutOfSync, pool).await {
                warn!("Failed to update LDAP sync status: {status_err:?}");
            }

            Err(e)
        }
    }
}

/// Convenience macro for creating a HashSet with initial values.
/// Similar to vec! macro but for HashSet collections.
#[macro_export]
macro_rules! hashset {
    ( $( $element:expr ),* ) => {
        {
            let mut map = HashSet::new();
            $(
                map.insert($element);
            )*
            map
        }
    };
}

#[derive(Clone)]
pub struct LDAPConfig {
    pub ldap_bind_username: String,
    pub ldap_group_search_base: String,
    pub ldap_user_search_base: String,
    pub ldap_user_obj_class: String,
    pub ldap_group_obj_class: String,
    pub ldap_username_attr: String,
    pub ldap_groupname_attr: String,
    pub ldap_group_member_attr: String,
    pub ldap_member_attr: String,
    pub ldap_user_auxiliary_obj_classes: Vec<String>,
    pub ldap_uses_ad: bool,
    pub ldap_sync_account_status: bool,
    pub ldap_user_rdn_attr: Option<String>,
    pub ldap_sync_groups: Vec<String>,
    pub ldap_enrollment_token_attr: Option<String>,
}

#[cfg(test)]
impl Default for LDAPConfig {
    /// Provides default LDAP configuration values for testing purposes.
    fn default() -> Self {
        Self {
            ldap_bind_username: "admin".to_owned(),
            ldap_group_search_base: "ou=groups,dc=example,dc=com".to_owned(),
            ldap_user_search_base: "ou=users,dc=example,dc=com".to_owned(),
            ldap_user_obj_class: "inetOrgPerson".to_owned(),
            ldap_group_obj_class: "groupOfUniqueNames".to_owned(),
            ldap_username_attr: "cn".to_owned(),
            ldap_groupname_attr: "cn".to_owned(),
            ldap_group_member_attr: "uniqueMember".to_owned(),
            ldap_member_attr: "memberOf".to_owned(),
            ldap_user_auxiliary_obj_classes: Vec::new(),
            ldap_uses_ad: false,
            ldap_sync_account_status: false,
            ldap_user_rdn_attr: None,
            ldap_sync_groups: Vec::new(),
            ldap_enrollment_token_attr: None,
        }
    }
}

impl LDAPConfig {
    /// Returns the RDN attribute used for constructing user distinguished names.
    /// If the `ldap_user_rdn_attr` is not set, it defaults to `ldap_username_attr`.
    #[must_use]
    pub fn get_rdn_attr(&self) -> &str {
        let attr = self
            .ldap_user_rdn_attr
            .as_deref()
            .unwrap_or(&self.ldap_username_attr)
            .trim();

        if attr.is_empty() {
            &self.ldap_username_attr
        } else {
            attr
        }
    }

    /// Returns the DN of `user`.
    #[must_use]
    pub(crate) fn user_dn<I>(&self, user: &User<I>) -> Dn {
        self.user_dn_with_rdn(user, user.ldap_rdn_value())
    }

    /// Returns the DN that `user` has under the passed `rdn_value` (e.g. used for renames).
    #[must_use]
    pub(crate) fn user_dn_with_rdn<I>(&self, user: &User<I>, rdn_value: &str) -> Dn {
        let path = user
            .ldap_user_path
            .as_deref()
            .unwrap_or(&self.ldap_user_search_base);
        self.dn_from_parts(rdn_value, path)
    }

    /// Respells a DN the server sent the way `user_dn` builds one, for comparison.
    ///
    /// A server may escape a comma as `\,` where Defguard writes `\2c`, so a `member` value can name
    /// a user and still differ from that user's DN byte for byte.
    #[must_use]
    pub(crate) fn dn_match_key(&self, dn: &str) -> Dn {
        split_first_rdn(dn)
            .and_then(|(value, path)| Some(self.dn_from_parts(&unescape_value(value)?, path)))
            .unwrap_or_else(|| dn.into())
    }

    #[must_use]
    fn dn_from_parts(&self, rdn_value: &str, path: &str) -> Dn {
        format!("{}={},{path}", self.get_rdn_attr(), dn_escape(rdn_value)).into()
    }

    /// Constructs group distinguished name.
    ///
    /// Uses the `ldap_group_search_base` to construct the DN.
    /// Note: This may turn out to be a problem if some groups are nested and have different DN
    /// paths.
    #[must_use]
    pub(crate) fn group_dn(&self, groupname: &str) -> Dn {
        format!(
            "{}={},{}",
            self.ldap_groupname_attr,
            dn_escape(groupname),
            self.ldap_group_search_base,
        )
        .into()
    }

    /// Returns all user object classes, including the main one (structural) and auxiliary classes.
    #[must_use]
    pub(crate) fn get_all_user_obj_classes(&self) -> Vec<String> {
        let mut obj_classes = vec![self.ldap_user_obj_class.clone()];
        obj_classes.extend(self.ldap_user_auxiliary_obj_classes.clone());
        obj_classes
    }

    /// Returns the attribute in which enrollment tokens are stored, if one is configured.
    #[must_use]
    pub(crate) fn enrollment_token_attr(&self) -> Option<&str> {
        self.ldap_enrollment_token_attr
            .as_deref()
            .filter(|attr| !attr.is_empty())
    }

    /// Checks if the LDAP configuration uses the username as the RDN.
    /// This happens if the user RDN attribute is not set or is empty,
    pub(crate) fn using_username_as_rdn(&self) -> bool {
        // RDN not set = username is used as RDN
        // RDN set = username is used as RDN if they are the same
        self.ldap_user_rdn_attr
            .as_deref()
            .is_none_or(|rdn| rdn.eq_ignore_ascii_case(&self.ldap_username_attr) || rdn.is_empty())
    }
}

impl TryFrom<Settings> for LDAPConfig {
    type Error = LdapError;

    /// Converts Settings to LDAPConfig, validating all required LDAP settings.
    /// This is to scope the full Settings struct to only the LDAP-related settings.
    ///
    /// TODO: Since settings are now a global singleton, it may be better to do this differently.
    fn try_from(settings: Settings) -> Result<Self, LdapError> {
        /// Helper function to validate non-empty string settings.
        /// Returns an error if the setting is None or is an empty string.
        /// This is to prevent constructing an invalid LDAPConfig.
        fn validate_string_setting(
            value: Option<String>,
            setting_name: &str,
        ) -> Result<String, LdapError> {
            match value {
                Some(s) if !s.is_empty() => Ok(s),
                Some(_) => Err(LdapError::MissingSettings(format!(
                    "Setting {setting_name} cannot be empty for LDAP configuration to work",
                ))),
                None => Err(LdapError::MissingSettings(format!(
                    "Setting {setting_name} is required for LDAP configuration to work"
                ))),
            }
        }

        Ok(Self {
            ldap_member_attr: validate_string_setting(
                settings.ldap_member_attr,
                "ldap_member_attr",
            )?,
            ldap_group_member_attr: validate_string_setting(
                settings.ldap_group_member_attr,
                "ldap_group_member_attr",
            )?,
            ldap_groupname_attr: validate_string_setting(
                settings.ldap_groupname_attr,
                "ldap_groupname_attr",
            )?,
            ldap_username_attr: validate_string_setting(
                settings.ldap_username_attr,
                "ldap_username_attr",
            )?,
            ldap_group_obj_class: validate_string_setting(
                settings.ldap_group_obj_class,
                "ldap_group_obj_class",
            )?,
            ldap_user_obj_class: validate_string_setting(
                settings.ldap_user_obj_class,
                "ldap_user_obj_class",
            )?,
            ldap_user_search_base: validate_string_setting(
                settings.ldap_user_search_base,
                "ldap_user_search_base",
            )?,
            ldap_bind_username: validate_string_setting(
                settings.ldap_bind_username,
                "ldap_bind_username",
            )?,
            ldap_group_search_base: validate_string_setting(
                settings.ldap_group_search_base,
                "ldap_group_search_base",
            )?,
            ldap_user_auxiliary_obj_classes: settings.ldap_user_auxiliary_obj_classes,
            ldap_uses_ad: settings.ldap_uses_ad,
            ldap_sync_account_status: settings.ldap_sync_account_status,
            ldap_user_rdn_attr: settings.ldap_user_rdn_attr,
            ldap_sync_groups: settings.ldap_sync_groups,
            ldap_enrollment_token_attr: settings.ldap_enrollment_token_attr,
        })
    }
}

#[derive(Serialize)]
struct EnrollmentData<'a> {
    #[serde(rename = "enrollmentToken")]
    token: &'a str,
    #[serde(rename = "enrollmentUrl")]
    url: &'a str,
}

impl<'a> EnrollmentData<'a> {
    #[must_use]
    pub fn new(token: &'a str, url: &'a str) -> Self {
        Self { token, url }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

pub struct LDAPConnection {
    pub config: LDAPConfig,
    pub url: String,
    #[cfg(not(test))]
    pub ldap: Ldap,
    #[cfg(test)]
    pub test_client: test_client::TestClient,
}

impl LDAPConnection {
    /// Updates user state in LDAP based on the following rules:
    /// - If the user is disabled in Defguard, he will be removed from LDAP.
    /// - If there are no sync groups defined, or the user is in them but doesn't exist yet in LDAP,
    ///   the user will be added to LDAP and assigned to its groups.
    ///
    /// Make sure to call this every time one of the above conditions changes (e.g. group addition,
    /// user disabling).
    pub(crate) async fn update_users_state(
        &mut self,
        users: Vec<&mut User<Id>>,
        pool: &PgPool,
        wg_tx: &UnboundedSender<GatewayCommand>,
        ldap_tx: &UnboundedSender<LdapSyncEventType>,
    ) -> Result<(), LdapError> {
        debug!("Updating users state in LDAP");

        let sync_account_status = self.config.ldap_uses_ad && self.config.ldap_sync_account_status;

        for user in users {
            let user_sync_allowed = ldap_sync_allowed_for_user(user, pool).await?;
            let user_exists_in_ldap = self.user_exists(user).await?;
            let user_groups = user.member_of_names(pool).await?;
            let user_in_sync_groups = self.user_in_ldap_sync_groups(user).await?;

            // An in-scope LDAP user who has just been disabled in Defguard. We detect this before
            // `user_sync_allowed` because disabled users are filtered out there, and we'd otherwise
            // miss the active->disabled transition.
            let user_disabled_in_defguard = user_in_sync_groups
                && user_exists_in_ldap
                && user.is_enrolled_or_from_ldap()
                && !user.is_active;

            if user_disabled_in_defguard {
                if sync_account_status {
                    debug!("User {user} is disabled in Defguard, flagging AD account as disabled");
                    self.set_ad_account_status(user, false).await?;
                } else {
                    debug!("User {user} is disabled in Defguard, removing from LDAP");
                    self.delete_user(user).await?;
                }
                continue;
            }

            // An in-scope LDAP user who has just been re-enabled in Defguard. Push the enable to
            // AD here so the data sync below doesn't see a still-disabled AD account and revert
            // Defguard back to disabled under LDAP authority.
            let user_enabled_in_defguard = sync_account_status
                && user_in_sync_groups
                && user_exists_in_ldap
                && user.is_enrolled_or_from_ldap()
                && user.is_active;

            if user_enabled_in_defguard {
                debug!("User {user} is enabled in Defguard, flagging AD account as enabled");
                self.set_ad_account_status(user, true).await?;
            }

            if !user_sync_allowed {
                debug!("User {user} is not allowed to be synced, skipping");
                continue;
            }

            if !user_exists_in_ldap {
                // With account status sync, disabled users stay in sync scope but must not be
                // freshly created in LDAP as enabled accounts.
                if !user.is_active && !sync_account_status {
                    debug!("User {user} is disabled in Defguard and absent from LDAP, skipping");
                    continue;
                }
                debug!("User {user} is not in LDAP, adding to LDAP");
                self.add_user(user, None, pool).await?;
                for group in user_groups {
                    self.add_user_to_group(user, &group).await?;
                }
                continue;
            }

            // We may bring user into the synchronization scope, sync his data (email, groups, etc.)
            // based on the authority. Account-status reconciliation also happens inside
            // sync_user_data via apply_user_modifications.
            if user_exists_in_ldap {
                debug!(
                    "User {user} is in LDAP and is allowed to be synced, synchronizing his data"
                );
                self.sync_user_data(user, pool, wg_tx, ldap_tx).await?;
                debug!("User {user} data synchronized");
            }
        }

        Ok(())
    }

    /// Checks if user belongs to one of the defined sync groups in the LDAP server.
    /// Returns `true` if no sync groups are defined (sync all users) or if user is in at least one
    /// sync group.
    async fn user_in_ldap_sync_groups<I>(&mut self, user: &User<I>) -> Result<bool, LdapError> {
        debug!("Checking if user {user} is in LDAP sync groups");

        // Sync groups are empty, we should sync all users.
        if self.config.ldap_sync_groups.is_empty() {
            debug!("Sync groups are not defined, user {user} will be synced");
            return Ok(true);
        }

        let dn = self.config.user_dn(user);

        if !self.user_exists(user).await? {
            debug!("User {user} does not exist, not syncing user");
            return Ok(false);
        }

        let user_groups = self.get_user_groups(&dn).await?;
        debug!(
            "User groups: {user_groups:?}, sync groups: {:?}",
            self.config.ldap_sync_groups
        );

        if user_groups
            .iter()
            .any(|group| group_in_list(&self.config.ldap_sync_groups, group))
        {
            debug!("User {user} is in sync groups, syncing user");
            Ok(true)
        } else {
            debug!("User {user} is not in sync groups, not syncing user");
            Ok(false)
        }
    }

    /// Checks if a group with the given name exists in LDAP.
    async fn group_exists(&mut self, groupname: &str) -> Result<bool, LdapError> {
        let groupname_attr = self.config.ldap_groupname_attr.clone();
        let groupname_escaped = ldap_escape(groupname);
        let res = self
            .search_groups(format!("({groupname_attr}={groupname_escaped})").as_str())
            .await?;

        Ok(!res.is_empty())
    }

    /// Checks if a user with the given username exists in LDAP.
    async fn user_exists_by_username(&mut self, username: &str) -> Result<bool, LdapError> {
        let username_attr = self.config.ldap_username_attr.clone();
        let username_escaped = ldap_escape(username);
        let res = self
            .search_users(format!("({username_attr}={username_escaped})").as_str())
            .await?;

        Ok(!res.is_empty())
    }

    /// Checks if a user with the given RDN (Relative Distinguished Name) exists in LDAP.
    ///
    /// Example:
    /// If the user's DN is `cn=test,ou=users,dc=example,dc=com`,
    /// the RDN would be `test` (assuming `cn` is the RDN attribute).
    async fn user_exists_by_rdn(&mut self, rdn: &str) -> Result<bool, LdapError> {
        let rdn_attr = self.config.get_rdn_attr();
        let rdn_escaped = ldap_escape(rdn);
        let res = self
            .search_users(format!("({rdn_attr}={rdn_escaped})").as_str())
            .await?;

        Ok(!res.is_empty())
    }

    /// Checks if a user with the given DN (Distinguished Name) exists in LDAP.
    async fn user_exists_by_dn(&mut self, dn: &str) -> Result<bool, LdapError> {
        Ok(self.get(dn).await?.is_some())
    }

    /// Checks if a user exists in LDAP by either username or DN.
    /// Returns true if the user is found by either method.
    ///
    /// We must check the username because we don't want to create duplicate
    /// usernames which Defguard doesn't handle well.
    async fn user_exists<I>(&mut self, user: &User<I>) -> Result<bool, LdapError> {
        let username = &user.username;
        let dn = self.config.user_dn(user);
        let username_exists = self.user_exists_by_username(username).await?;
        let dn_exists = self.user_exists_by_dn(&dn).await?;
        Ok(username_exists || dn_exists)
    }

    /// Checks if a username is available (not taken) in LDAP.
    /// Returns true if no user with the given username exists.
    pub async fn is_username_available(&mut self, username: &str) -> Result<bool, LdapError> {
        debug!("Checking if username {username} is available");
        let username_escape = ldap_escape(username);
        let users = self
            .search_users(&format!(
                "(&({}={username_escape})(|(objectClass={})))",
                self.config.ldap_username_attr, self.config.ldap_user_obj_class
            ))
            .await?;
        debug!("Found {} users with username {username}", users.len());
        Ok(users.is_empty())
    }

    /// Retrieves user from LDAP using credentials and validates the password.
    /// Returns an error if multiple users are found or if authentication fails.
    pub async fn get_user_by_credentials(
        &mut self,
        username: &str,
        password: &str,
    ) -> Result<User, LdapError> {
        // LDAP can accept a bind with an empty password without authenticating the user.
        if password.is_empty() {
            return Err(LdapError::EmptyPassword);
        }
        debug!("Performing LDAP user search: {username}");
        let username_escape = ldap_escape(username);
        let mut entries = self
            .search_users(&format!(
                "(&({}={username_escape})(objectClass={}))",
                self.config.ldap_username_attr, self.config.ldap_user_obj_class
            ))
            .await?;
        if entries.len() > 1 {
            return Err(LdapError::TooManyObjects);
        }
        if let Some(entry) = entries.pop() {
            info!("Performed LDAP user search: {username}");
            self.test_bind_user(&entry.dn, password).await?;
            user_from_searchentry(&entry, username, Some(password), &self.config)
        } else {
            Err(LdapError::ObjectNotFound(format!(
                "User {username} not found",
            )))
        }
    }

    /// Retrieves user from LDAP by username.
    /// Returns an error if multiple users are found or if the user doesn't exist.
    pub async fn get_user_by_username(&mut self, username: &str) -> Result<User, LdapError> {
        debug!("Performing LDAP user search by username: {username}");
        let username_escape = ldap_escape(username);
        let mut entries = self
            .search_users(&format!(
                "(&({}={username_escape})(objectClass={}))",
                self.config.ldap_username_attr, self.config.ldap_user_obj_class
            ))
            .await?;
        if entries.len() > 1 {
            return Err(LdapError::TooManyObjects);
        }
        if let Some(entry) = entries.pop() {
            info!("Performed LDAP user search by username: {username}");
            user_from_searchentry(&entry, username, None, &self.config)
        } else {
            Err(LdapError::ObjectNotFound(format!(
                "User {username} not found"
            )))
        }
    }

    /// Retrieves user from LDAP by DN (Distinguished Name).
    /// Returns an error if the user doesn't exist at the specified DN.
    pub async fn get_user_by_dn<I>(&mut self, user: &User<I>) -> Result<User, LdapError> {
        let dn = self.config.user_dn(user);
        debug!("Trying to retrieve LDAP user with the following DN: {dn}");
        match self.get(&dn).await? {
            Some(entry) => {
                info!("Found LDAP user with DN: {dn}");
                user_from_searchentry(&entry, &user.username, None, &self.config)
            }
            None => Err(LdapError::ObjectNotFound(format!("User {dn} not found"))),
        }
    }

    /// Adds user to LDAP with optional password.
    /// If no password is provided, generates a random one and marks it as randomized.
    /// This is because we don't always have access to the user's cleartext password.
    /// For Active Directory, also activates the user account after creation.
    pub async fn add_user(
        &mut self,
        user: &mut User<Id>,
        password: Option<&str>,
        pool: &PgPool,
    ) -> Result<(), LdapError> {
        debug!("Adding LDAP user {user}");
        let user_dn = self.config.user_dn(user);
        let password_is_random = password.is_none();
        let password = if let Some(password) = password {
            debug!("Using provided password for user {user}");
            password.to_owned()
        } else {
            // LDAP may not accept no password, this is a workaround when we don't have access to
            // the user's password
            debug!("Generating random password for user {user}, as no password has been specified");
            let random_password = rand::thread_rng()
                .sample_iter(&rand::distributions::Alphanumeric)
                .take(32)
                .map(char::from)
                .collect::<String>();

            debug!("Generated random password for user {user}");
            random_password
        };
        let ssha_password = hash::salted_sha1_hash(&password);
        let nt_password = hash::nthash(&password);
        let user_obj_classes = self.config.get_all_user_obj_classes();
        let username_attr = self.config.ldap_username_attr.clone();
        let rdn_attr = self.config.get_rdn_attr().to_owned();
        if !self.is_username_available(&user.username).await?
            || self.user_exists_by_dn(&user_dn).await?
        {
            return Err(LdapError::ObjectAlreadyExists(format!(
                "User with username {} or DN {user_dn} already exists",
                user.username
            )));
        }
        self.add(
            &user_dn,
            user_as_ldap_attrs(
                user,
                &ssha_password,
                &nt_password,
                user_obj_classes.iter().map(String::as_str).collect(),
                self.config.ldap_uses_ad,
                &username_attr,
                &rdn_attr,
            ),
        )
        .await?;
        if self.config.ldap_uses_ad {
            self.set_password(user, &password).await?;
            let active = user.is_active || !self.config.ldap_sync_account_status;
            self.activate_ad_user(&user_dn, active).await?;
        }
        user.ldap_user_path = extract_dn_path(&user_dn);
        if password_is_random {
            user.ldap_pass_randomized = true;
        }
        user.save(pool).await?;
        info!("Added LDAP user {user}");
        Ok(())
    }

    /// Modifies existing LDAP user attributes and handles username/RDN changes.
    /// Updates the user's DN if the username or RDN has changed.
    pub async fn modify_user(
        &mut self,
        old_username: &str,
        user: &User<Id>,
    ) -> Result<(), LdapError> {
        debug!("Modifying user {old_username} in LDAP");
        // If we're using the username as the RDN, also update the RDN value on user if his username
        // has been changed.
        let old_rdn = if self.config.using_username_as_rdn() {
            old_username
        } else {
            user.ldap_rdn_value()
        };
        let new_rdn = if self.config.using_username_as_rdn() {
            user.username.as_str()
        } else {
            user.ldap_rdn_value()
        };
        if !self.user_exists_by_rdn(old_rdn).await? {
            return Err(LdapError::ObjectNotFound(format!(
                "User {old_username} not found in LDAP, cannot modify",
            )));
        }
        let old_dn = self.config.user_dn_with_rdn(user, old_rdn);
        let new_dn = self.config.user_dn_with_rdn(user, new_rdn);
        let mods = user_as_ldap_mod(user, &self.config);
        self.modify(&old_dn, &new_dn, mods).await?;
        info!("Modified user {old_username} in LDAP");

        Ok(())
    }

    /// Stores the user's enrollment token in the configured LDAP attribute.
    pub(crate) async fn set_user_enrollment_token(
        &mut self,
        user: &User<Id>,
        token: &str,
        enrollment_url: &str,
    ) -> Result<(), LdapError> {
        let Some(attr) = self.config.enrollment_token_attr().map(ToOwned::to_owned) else {
            return Err(LdapError::MissingSettings(
                "LDAP enrollment token attribute is not configured".into(),
            ));
        };
        let user_dn = self.config.user_dn(user);
        debug!("Storing enrollment token for user {user} in LDAP attribute {attr}");
        if !self.user_exists_by_dn(&user_dn).await? {
            return Err(LdapError::ObjectNotFound(format!(
                "User {user_dn} not found in LDAP, cannot store enrollment token",
            )));
        }
        let data = EnrollmentData::new(token, enrollment_url).to_json();
        self.modify(
            &user_dn,
            &user_dn,
            vec![Mod::Replace(attr.as_str(), hashset![data.as_str()])],
        )
        .await?;
        info!("Stored enrollment token for user {user} in LDAP");

        Ok(())
    }

    /// Deletes user from LDAP.
    /// First removes the user from all group memberships (if any), then deletes the user entry.
    pub async fn delete_user<I>(&mut self, user: &User<I>) -> Result<(), LdapError> {
        debug!("Deleting user {user}");
        let dn = self.config.user_dn(user);
        debug!("Removing group memberships first...");
        let user_groups = self.get_user_groups(&dn).await?;
        debug!("Removing user from groups: {user_groups:?}");
        for groupname in user_groups {
            debug!("Removing user from group {groupname:?}");
            self.remove_user_from_group(user, &groupname).await?;
            debug!("Removed user from group {groupname}");
        }
        self.delete(&dn).await?;
        info!("Deleted user {user}");

        Ok(())
    }

    /// Activates an Active Directory user account.
    /// Sets userAccountControl to enable the account and pwdLastSet to avoid password change
    /// requirement.
    pub(crate) async fn activate_ad_user(
        &mut self,
        user_dn: &Dn,
        active: bool,
    ) -> Result<(), LdapError> {
        let uac = uac_with_active(UAC_NORMAL_ACCOUNT, active);
        let uac_str = uac.to_string();
        debug!("Activating user {user_dn}");
        self.modify(
            user_dn,
            user_dn,
            vec![
                // Enables the user
                Mod::Replace("userAccountControl", hashset![uac_str.as_str()]),
                // The user doesn't have to change password at next login
                Mod::Replace("pwdLastSet", hashset!["-1"]),
            ],
        )
        .await?;
        info!("Activated user {user_dn}");

        Ok(())
    }

    /// Toggles only the `ACCOUNTDISABLE` bit of `userAccountControl`, preserving other flags.
    pub(crate) async fn set_ad_account_status<I>(
        &mut self,
        user: &User<I>,
        active: bool,
    ) -> Result<(), LdapError> {
        let user_dn = self.config.user_dn(user);
        let entry = self
            .get(&user_dn)
            .await?
            .ok_or_else(|| LdapError::ObjectNotFound(format!("User {user_dn} not found")))?;
        // Missing/unparseable userAccountControl falls back to the default enabled value.
        let current = uac_from_entry(&entry).unwrap_or(UAC_NORMAL_ACCOUNT);
        let new_uac = uac_with_active(current, active);
        if new_uac == current {
            debug!(
                "AD account status for {user} already up to date (userAccountControl={current})"
            );
            return Ok(());
        }
        debug!("Setting userAccountControl for {user} from {current} to {new_uac}");
        self.modify(
            &user_dn,
            &user_dn,
            vec![Mod::Replace(
                "userAccountControl".to_owned(),
                hashset![new_uac.to_string()],
            )],
        )
        .await?;
        info!("Updated AD account status for {user} (active={active})");

        Ok(())
    }

    /// Changes user password in LDAP.
    /// Handles both Active Directory (unicodePwd) and standard LDAP (userPassword/sambaNTPassword)
    /// formats.
    pub async fn set_password<I>(
        &mut self,
        user: &User<I>,
        password: &str,
    ) -> Result<(), LdapError> {
        debug!("Setting password for user {user}");
        let user_dn = self.config.user_dn(user);

        if self.config.ldap_uses_ad {
            let unicode_pwd = hash::unicode_pwd(password);
            // We need to deal with bytes here as both the attribute and value are expected to be in
            // binary
            let mods = vec![Mod::Replace(
                "unicodePwd".as_bytes(),
                hashset![unicode_pwd.as_ref()],
            )];
            self.modify(&user_dn, &user_dn, mods).await?;
            info!("Password set for user {user}");
        } else {
            let ssha_password = hash::salted_sha1_hash(password);
            let nt_password = hash::nthash(password);
            let mut mods = Vec::new();
            let aux_obj_classes: Vec<&str> = self
                .config
                .ldap_user_auxiliary_obj_classes
                .iter()
                .map(String::as_str)
                .collect();
            if has_obj_class(
                &aux_obj_classes,
                UserObjectClass::SimpleSecurityObject.name(),
            ) {
                mods.push(Mod::Replace(
                    "userPassword",
                    hashset![ssha_password.as_str()],
                ));
            }

            if has_obj_class(&aux_obj_classes, UserObjectClass::SambaSamAccount.name()) {
                mods.push(Mod::Replace(
                    "sambaNTPassword",
                    hashset![nt_password.as_str()],
                ));
            }

            if mods.is_empty() {
                return Err(LdapError::MissingSettings(format!(
                    "Can't set password as no password object class has been defined for user \
                    {user}."
                )));
            }

            self.modify(&user_dn, &user_dn, mods).await?;
            info!("Password set for user {user}");
        }

        Ok(())
    }

    /// Creates LDAP group with initial members.
    /// This exists as some LDAP servers (like OpenLDAP) don't allow creating empty groups.
    pub async fn add_group_with_members<I>(
        &mut self,
        group_name: &str,
        members: &[&User<I>],
    ) -> Result<(), LdapError> {
        debug!("Adding LDAP group {group_name}");
        let dn = self.config.group_dn(group_name);
        let group_obj_class = self.config.ldap_group_obj_class.clone();
        let groupname_attr = self.config.ldap_groupname_attr.clone();
        let mut group_attrs = vec![
            ("objectClass", hashset![group_obj_class.as_str()]),
            (groupname_attr.as_str(), hashset![group_name]),
        ];
        // Extend the group attr with multiple members.
        let member_dns = members
            .iter()
            .map(|member| self.config.user_dn(member).to_string())
            .collect::<Vec<_>>();
        let member_group_attr = self.config.ldap_group_member_attr.clone();
        let member_refs = member_dns
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();

        // All member DNs must go into a single attribute entry; LDAP rejects an add request that
        // lists the same attribute description more than once.
        if !member_refs.is_empty() {
            group_attrs.push((member_group_attr.as_str(), member_refs));
        }

        self.add(&dn, group_attrs).await?;
        info!(
            "Added LDAP group {group_name} with members {}",
            member_dns.join(", ")
        );

        Ok(())
    }

    /// Modifies LDAP group name and updates its DN accordingly.
    /// Does not check if the group exists before modification.
    pub async fn modify_group(
        &mut self,
        groupname: &str,
        group: &Group<Id>,
    ) -> Result<(), LdapError> {
        debug!("Modifying LDAP group {groupname}");
        let old_dn = self.config.group_dn(groupname);
        let new_dn = self.config.group_dn(&group.name);
        let groupname_attr = self.config.ldap_groupname_attr.clone();
        self.modify(
            &old_dn,
            &new_dn,
            vec![Mod::Replace(
                groupname_attr.as_str(),
                hashset![group.name.as_str()],
            )],
        )
        .await?;
        info!("Modified LDAP group {groupname}");

        Ok(())
    }

    /// Deletes LDAP group by name.
    /// Does not check if the group exists before deletion.
    pub async fn delete_group(&mut self, groupname: &str) -> Result<(), LdapError> {
        debug!("Deleting LDAP group {groupname}");
        let dn = self.config.group_dn(groupname);
        self.delete(&dn).await?;
        info!("Deleted LDAP group {groupname}");

        Ok(())
    }

    /// Add user to a group.
    ///
    /// - If the group does not exist, it will be created with the single user as a member.
    /// - If the user is already a member of the group, the addition will be skipped.
    pub async fn add_user_to_group<I>(
        &mut self,
        user: &User<I>,
        groupname: &str,
    ) -> Result<(), LdapError> {
        debug!("Adding user {user} to group {groupname} in LDAP, checking if that group exists...");
        let user_dn = self.config.user_dn(user);
        if self.is_member_of(&user_dn, groupname).await? {
            debug!("User {user} is already a member of group {groupname}, skipping");
            return Ok(());
        }
        if self.group_exists(groupname).await? {
            debug!("Group {groupname} exists in LDAP, adding user {user} to it");
            let group_dn = self.config.group_dn(groupname);
            self.modify(
                &group_dn,
                &group_dn,
                vec![Mod::Add(
                    self.config.ldap_group_member_attr.clone(),
                    hashset![user_dn.to_string()],
                )],
            )
            .await?;
            debug!("Added user {user} to group {groupname} in LDAP");
        } else {
            debug!("Group {groupname} doesn't exist in LDAP, creating it");
            self.add_group_with_members(groupname, &[user]).await?;
            debug!("Group {groupname} created and member added in LDAP");
        }
        info!("Added user {user} to group {groupname} in LDAP");
        Ok(())
    }

    /// Remove user from a group.
    ///
    /// If the user is the only member of the group, the group will be deleted.
    pub async fn remove_user_from_group<I>(
        &mut self,
        user: &User<I>,
        groupname: &str,
    ) -> Result<(), LdapError> {
        debug!("Removing user {user} from group {groupname} in LDAP");
        let user_dn = self.config.user_dn(user);
        if !self.is_member_of(&user_dn, groupname).await? {
            debug!("User {user} is not a member of group {groupname}, skipping");
            return Ok(());
        }
        let members = self.get_group_members(groupname).await?;
        if members.len() > 1 {
            let group_dn = self.config.group_dn(groupname);
            self.modify(
                &group_dn,
                &group_dn,
                vec![Mod::Delete(
                    self.config.ldap_group_member_attr.clone(),
                    hashset![user_dn.to_string()],
                )],
            )
            .await?;
            debug!("Removed user {user} from group {groupname} in LDAP");
        } else {
            debug!("Group {groupname} has only one member, removing the whole group",);
            self.delete_group(groupname).await?;
            debug!("Removed group {groupname} from LDAP");
        }

        info!("Removed user {user} from group {groupname} in LDAP");

        Ok(())
    }
}

#[cfg(test)]
mod tests;
