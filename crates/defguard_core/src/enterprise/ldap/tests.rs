use std::collections::HashMap;

use defguard_common::{
    db::{
        models::{
            Device, DeviceType, User, WireguardNetwork,
            device::WireguardNetworkDevice,
            group::Permission,
            settings::{LdapSyncStatus, initialize_current_settings},
        },
        setup_pool,
    },
    secret::SecretStringWrapper,
    testing::smtp::configure_working_smtp,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::{
    migration::repair,
    model::{
        Dn, LdapEntry, UAC_ACCOUNT_DISABLE, extract_rdn_value, get_users_without_ldap_path,
        in_attrs, ldap_sync_allowed_for_user_scoped, user_as_ldap_attrs, user_from_searchentry,
    },
    sync::{
        Authority, LdapDryRunAction, compute_group_sync_changes, compute_user_sync_changes,
        extract_intersecting_users, is_ldap_desynced, set_ldap_sync_status,
    },
    test_client::{LdapEvent, Object, group_to_test_attrs, user_to_test_attrs},
    *,
};
use crate::{
    db::models::enrollment::Token,
    enterprise::{
        ldap::utils::login_through_ldap_with_connection,
        license::{
            License, LicenseTier, SupportType, set_cached_license, test_support::set_test_license,
        },
        limits::get_counts,
    },
    events::LdapSyncEventType,
    grpc::{GatewayCommand, proto::enterprise::license::LicenseLimits},
};

const PASSWORD: &str = "test_password";
const PROXY_URL: &str = "http://proxy.example.com";

fn make_test_user(
    username: &str,
    ldap_rdn: Option<String>,
    ldap_user_path: Option<String>,
) -> User {
    let mut user = User::new(
        username.to_owned(),
        Some(PASSWORD),
        "last name".to_owned(),
        "first name".to_owned(),
        format!("{username}@example.com"),
        None,
    );
    user.ldap_rdn = ldap_rdn;
    user.ldap_user_path = ldap_user_path;
    user
}

/// Save a user to Defguard and make them an active admin.
async fn make_test_admin(pool: &sqlx::PgPool, username: &str) -> User<Id> {
    let user = make_test_user(username, None, None)
        .save(pool)
        .await
        .unwrap();
    let group = Group::new("admins").save(pool).await.unwrap();
    group
        .set_permission(pool, Permission::IsAdmin, true)
        .await
        .unwrap();
    user.add_to_group(pool, &group).await.unwrap();
    user
}

fn configure_smtp_and_ldap(settings: &mut Settings) {
    settings.smtp.server = Some("smtp.example.com".into());
    settings.smtp.port = Some(587);
    settings.smtp.sender = Some("noreply@example.com".into());
    settings.ldap_url = Some("ldap://localhost".into());
    settings.ldap_bind_username = Some("cn=admin,dc=example,dc=com".into());
    settings.ldap_bind_password = Some(SecretStringWrapper::from("secret"));
    settings.ldap_username_attr = Some("uid".into());
    settings.ldap_user_search_base = Some("ou=users,dc=example,dc=com".into());
    settings.ldap_user_obj_class = Some("inetOrgPerson".into());
    settings.ldap_member_attr = Some("memberUid".into());
    settings.ldap_groupname_attr = Some("cn".into());
    settings.ldap_group_obj_class = Some("posixGroup".into());
    settings.ldap_group_member_attr = Some("memberUid".into());
    settings.ldap_group_search_base = Some("ou=groups,dc=example,dc=com".into());
}

/// Bind both halves: a dropped receiver makes `Sender::send` fail and swallow events.
fn wg_test_channel() -> (
    UnboundedSender<GatewayCommand>,
    UnboundedReceiver<GatewayCommand>,
) {
    unbounded_channel()
}

fn ldap_test_channel() -> (
    UnboundedSender<LdapSyncEventType>,
    UnboundedReceiver<LdapSyncEventType>,
) {
    unbounded_channel()
}

fn drain_ldap_sync_events(rx: &mut UnboundedReceiver<LdapSyncEventType>) -> Vec<LdapSyncEventType> {
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    events
}

fn drain_gateway_commands(rx: &mut UnboundedReceiver<GatewayCommand>) -> Vec<GatewayCommand> {
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    events
}

async fn make_test_acl_location(pool: &sqlx::PgPool) -> WireguardNetwork<Id> {
    let mut location = WireguardNetwork::default()
        .try_set_address("10.0.0.1/24")
        .unwrap();
    location.acl_enabled = true;
    location.save(pool).await.unwrap()
}

async fn make_test_device(
    pool: &sqlx::PgPool,
    user: &User<Id>,
    location: &WireguardNetwork<Id>,
) -> Device<Id> {
    let device = Device::new(
        format!("{}-device", user.username),
        format!("{}-key", user.username),
        user.id,
        DeviceType::User,
        None,
        true,
    )
    .save(pool)
    .await
    .unwrap();
    WireguardNetworkDevice {
        wireguard_network_id: location.id,
        wireguard_ips: vec!["10.0.0.2".parse().unwrap()],
        device_id: device.id,
    }
    .insert(pool)
    .await
    .unwrap();
    device
}

/// Snapshot of the Defguard-side state relevant to LDAP sync, used to assert idempotency.
/// Each entry is (username, is_active, first_name, last_name, email, sorted group names).
async fn defguard_sync_snapshot(
    pool: &PgPool,
) -> Vec<(String, bool, String, String, String, Vec<String>)> {
    let mut users = User::all(pool).await.unwrap();
    users.sort_by(|a, b| a.username.cmp(&b.username));
    let mut snapshot = Vec::new();
    for user in users {
        let mut groups = user.member_of_names(pool).await.unwrap();
        groups.sort();
        snapshot.push((
            user.username.clone(),
            user.is_active,
            user.first_name.clone(),
            user.last_name.clone(),
            user.email.clone(),
            groups,
        ));
    }
    snapshot
}

/// Asserts that an incremental (LDAP-authority) sync has reached a fixed point: running it
/// again must emit no further LDAP operations and must not change any Defguard-side state.
///
/// This is the core anti-regression invariant for the sync engine. A failure here means a sync
/// that never converges (e.g. an attribute or DN comparison that always reports a difference),
/// which in production causes perpetual write churn between Defguard and LDAP.
async fn assert_incremental_sync_converges(
    ldap_conn: &mut super::LDAPConnection,
    pool: &PgPool,
    wg_tx: &UnboundedSender<GatewayCommand>,
) {
    let before = defguard_sync_snapshot(pool).await;
    ldap_conn.test_client_mut().clear_events();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    ldap_conn.sync(pool, false, wg_tx, &ldap_tx).await.unwrap();
    let events = ldap_conn.test_client.get_events();
    assert!(
        events.is_empty(),
        "second incremental sync was not a no-op, emitted LDAP operations: {events:?}"
    );
    let after = defguard_sync_snapshot(pool).await;
    assert_eq!(
        before, after,
        "second incremental sync mutated Defguard state, sync is not idempotent"
    );
}

#[test]
fn test_get_rdn_attr() {
    // Default configuration should use 'cn' as the RDN attribute
    let config = LDAPConfig::default();
    assert_eq!(config.get_rdn_attr(), "cn");

    // Custom RDN attribute should be respected
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("uid".to_owned()),
        ..LDAPConfig::default()
    };
    assert_eq!(config.get_rdn_attr(), "uid");

    // Empty string should fall back to default 'cn'
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some(String::new()),
        ..LDAPConfig::default()
    };
    assert_eq!(config.get_rdn_attr(), "cn");

    // Whitespace-only string should also fall back to default 'cn'
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("   ".to_owned()),
        ..LDAPConfig::default()
    };
    assert_eq!(config.get_rdn_attr(), "cn");

    // Leading/trailing whitespace should be trimmed from valid attributes
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("  uid  ".to_owned()),
        ..LDAPConfig::default()
    };
    assert_eq!(config.get_rdn_attr(), "uid");
}

#[test]
fn test_user_dn_with_rdn() {
    let config = LDAPConfig::default();

    // The given RDN value replaces the stored one, and the stored path stays
    let user = make_test_user(
        "user1",
        Some("user1".to_owned()),
        Some("ou=people,dc=test,dc=org".to_owned()),
    );
    let dn = config.user_dn_with_rdn(&user, "renamed");
    assert_eq!(&*dn, "cn=renamed,ou=people,dc=test,dc=org");

    // Without a stored path, the DN uses the search base and the configured RDN attribute
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("uid".to_owned()),
        ..LDAPConfig::default()
    };
    let user = make_test_user("testuser2", None, None);
    let dn = config.user_dn_with_rdn(&user, "testuser2");
    assert_eq!(&*dn, "uid=testuser2,ou=users,dc=example,dc=com");
}

#[test]
fn test_user_dn() {
    let config = LDAPConfig::default();

    // User without stored LDAP data uses default search base
    let user = make_test_user("testuser", None, None);
    let dn = config.user_dn(&user);
    assert_eq!(&*dn, "cn=testuser,ou=users,dc=example,dc=com");

    // User with stored RDN and path uses the stored path instead of default
    let user = make_test_user(
        "testuser",
        Some("testuser".to_owned()),
        Some("ou=admins,dc=example,dc=com".to_owned()),
    );
    let dn = config.user_dn(&user);
    assert_eq!(&*dn, "cn=testuser,ou=admins,dc=example,dc=com");

    // RDN value takes precedence over username when available
    let user = make_test_user(
        "user3",
        Some("testuser3".to_owned()),
        Some("ou=people,dc=example,dc=com".to_owned()),
    );
    let dn = config.user_dn(&user);
    assert_eq!(&*dn, "cn=testuser3,ou=people,dc=example,dc=com");

    // Custom RDN attribute affects the final DN format
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("uid".to_owned()),
        ..LDAPConfig::default()
    };
    let user = make_test_user("user4", Some("testuser4".to_owned()), None);
    let dn = config.user_dn(&user);
    assert_eq!(&*dn, "uid=testuser4,ou=users,dc=example,dc=com");
}

#[test]
fn test_group_dn() {
    let config = LDAPConfig::default();

    // Groups use the default 'cn' attribute for naming
    let dn = config.group_dn("admins");
    assert_eq!(&*dn, "cn=admins,ou=groups,dc=example,dc=com");

    // Alternative naming attribute can be configured for groups
    let config = LDAPConfig {
        ldap_groupname_attr: "ou".to_owned(),
        ..LDAPConfig::default()
    };
    let dn = config.group_dn("users");
    assert_eq!(&*dn, "ou=users,ou=groups,dc=example,dc=com");

    // Different search base location can be configured for groups
    let config = LDAPConfig {
        ldap_group_search_base: "ou=roles,dc=test,dc=org".to_owned(),
        ..LDAPConfig::default()
    };
    let dn = config.group_dn("admin");
    assert_eq!(&*dn, "cn=admin,ou=roles,dc=test,dc=org");
}

#[test]
fn test_get_all_user_obj_classes() {
    // Base class plus one auxiliary class
    let config = LDAPConfig {
        ldap_user_auxiliary_obj_classes: vec!["simpleSecurityObject".to_owned()],
        ..LDAPConfig::default()
    };
    let obj_classes = config.get_all_user_obj_classes();
    assert_eq!(obj_classes.len(), 2);
    assert!(obj_classes.iter().any(|e| e == "inetOrgPerson"));
    assert!(obj_classes.iter().any(|e| e == "simpleSecurityObject"));

    // Should always include the base object class even with no auxiliaries
    let config = LDAPConfig {
        ldap_user_auxiliary_obj_classes: Vec::new(),
        ..LDAPConfig::default()
    };
    let obj_classes = config.get_all_user_obj_classes();
    assert_eq!(obj_classes.len(), 1);
    assert_eq!(obj_classes[0], "inetOrgPerson");

    // Single auxiliary class should be combined with base class
    let config = LDAPConfig {
        ldap_user_auxiliary_obj_classes: vec!["customUser".to_owned()],
        ..LDAPConfig::default()
    };
    let obj_classes = config.get_all_user_obj_classes();
    assert_eq!(obj_classes.len(), 2);
    assert!(obj_classes.iter().any(|e| e == "inetOrgPerson"));
    assert!(obj_classes.iter().any(|e| e == "customUser"));

    // Multiple auxiliary classes
    let config = LDAPConfig {
        ldap_user_auxiliary_obj_classes: vec![
            "posixAccount".to_owned(),
            "mailUser".to_owned(),
            "customAttribute".to_owned(),
        ],
        ..LDAPConfig::default()
    };
    let obj_classes = config.get_all_user_obj_classes();
    assert_eq!(obj_classes.len(), 4);
    assert!(obj_classes.iter().any(|e| e == "inetOrgPerson"));
    assert!(obj_classes.iter().any(|e| e == "posixAccount"));
    assert!(obj_classes.iter().any(|e| e == "mailUser"));
    assert!(obj_classes.iter().any(|e| e == "customAttribute"));
}

#[test]
fn test_using_username_as_rdn() {
    // Default config should use username as RDN since default is 'cn'
    let config = LDAPConfig::default();
    assert!(config.using_username_as_rdn());

    // Explicitly setting RDN to 'cn' should match username behavior
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("cn".to_owned()),
        ..LDAPConfig::default()
    };
    assert!(config.using_username_as_rdn());

    // Using different RDN attribute means username != RDN value
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("uid".to_owned()),
        ..LDAPConfig::default()
    };
    assert!(!config.using_username_as_rdn());

    // Empty RDN attribute falls back to 'cn', so username is used
    let config = LDAPConfig {
        ldap_user_rdn_attr: Some(String::new()),
        ..LDAPConfig::default()
    };
    assert!(config.using_username_as_rdn());

    // Active Directory scenario: username and RDN both use sAMAccountName
    let config = LDAPConfig {
        ldap_username_attr: "sAMAccountName".to_owned(),
        ldap_user_rdn_attr: Some("sAMAccountName".to_owned()),
        ..LDAPConfig::default()
    };
    assert!(config.using_username_as_rdn());

    // Mixed AD scenario: username from sAMAccountName but RDN uses CN
    let config = LDAPConfig {
        ldap_username_attr: "sAMAccountName".to_owned(),
        ldap_user_rdn_attr: Some("cn".to_owned()),
        ..LDAPConfig::default()
    };
    assert!(!config.using_username_as_rdn());
}

#[sqlx::test]
async fn test_update_users_state(_: PgPoolOptions, options: PgConnectOptions) {
    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    let config = ldap_conn.config.clone();

    // active user missing from LDAP, inactive user in LDAP, active user in LDAP
    let mut active_user_not_in_ldap =
        make_test_user("active_user", Some("active_user".to_owned()), None)
            .save(&pool)
            .await
            .unwrap();

    let mut inactive_user_in_ldap =
        make_test_user("inactive_user", Some("inactive_user".to_owned()), None)
            .save(&pool)
            .await
            .unwrap();
    inactive_user_in_ldap.is_active = false;

    let mut active_user_in_ldap =
        make_test_user("existing_user", Some("existing_user".to_owned()), None)
            .save(&pool)
            .await
            .unwrap();
    active_user_in_ldap.is_active = true;

    // Populate LDAP with users that should be there
    ldap_conn
        .test_client_mut()
        .add_test_user(&inactive_user_in_ldap.clone().as_noid(), &config);
    ldap_conn
        .test_client_mut()
        .add_test_user(&active_user_in_ldap.clone().as_noid(), &config);

    // Verify initial LDAP state matches expectations
    assert!(ldap_conn.user_exists(&inactive_user_in_ldap).await.unwrap());
    assert!(ldap_conn.user_exists(&active_user_in_ldap).await.unwrap());
    assert!(
        !ldap_conn
            .user_exists(&active_user_not_in_ldap)
            .await
            .unwrap()
    );

    // Trigger state synchronization - should add missing active user and remove inactive user
    ldap_conn
        .update_users_state(
            vec![
                &mut active_user_not_in_ldap,
                &mut inactive_user_in_ldap,
                &mut active_user_in_ldap,
            ],
            &pool,
            &wg_tx,
            &ldap_tx,
        )
        .await
        .unwrap();

    // missing user added, inactive user removed
    assert!(ldap_conn.test_client.events_match(
        &[
            LdapEvent::ObjectAdded {
                dn: ldap_conn.config.user_dn(&active_user_not_in_ldap),
                attrs: user_to_test_attrs(
                    &active_user_not_in_ldap,
                    Some(PASSWORD),
                    &ldap_conn.config
                ),
            },
            LdapEvent::ObjectDeleted {
                dn: ldap_conn.config.user_dn(&inactive_user_in_ldap),
            },
        ],
        false
    ));

    ldap_conn.test_client.clear_events();

    // Test group creation when user is added to a group
    let group = Group::new("test_group").save(&pool).await.unwrap();
    active_user_in_ldap
        .add_to_group(&pool, &group)
        .await
        .unwrap();

    ldap_conn
        .update_users_state(vec![&mut active_user_in_ldap], &pool, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    // Group should be created automatically when user sync runs
    assert!(ldap_conn.test_client.events_match(
        &[LdapEvent::ObjectAdded {
            dn: ldap_conn.config.group_dn(&group.name),
            attrs: group_to_test_attrs(&group, &ldap_conn.config, Some(&[&active_user_in_ldap])),
        }],
        false
    ));

    ldap_conn.test_client.clear_events();

    // Setup for user deactivation scenario
    ldap_conn
        .test_client
        .add_test_group(&group.clone().as_noid(), &config);
    ldap_conn.test_client.add_test_membership(
        &group.clone().as_noid(),
        &active_user_in_ldap.clone().as_noid(),
        &config,
    );

    active_user_in_ldap.is_active = false;
    ldap_conn
        .update_users_state(vec![&mut active_user_in_ldap], &pool, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    // When last member is deactivated, both group and user should be deleted
    assert!(ldap_conn.test_client.events_match(
        &[
            LdapEvent::ObjectDeleted {
                dn: ldap_conn.config.group_dn(&group.name),
            },
            LdapEvent::ObjectDeleted {
                dn: ldap_conn.config.user_dn(&active_user_in_ldap),
            }
        ],
        true
    ));

    ldap_conn.test_client.clear_events();

    // Test partial group membership removal when other members remain
    let mut another_active_user_in_ldap = make_test_user(
        "another_active_user",
        Some("another_active_user".to_owned()),
        None,
    )
    .save(&pool)
    .await
    .unwrap();

    ldap_conn
        .test_client_mut()
        .add_test_user(&another_active_user_in_ldap.clone().as_noid(), &config);
    ldap_conn.test_client.add_test_membership(
        &group.clone().as_noid(),
        &another_active_user_in_ldap.clone().as_noid(),
        &config,
    );

    another_active_user_in_ldap.is_active = false;
    active_user_in_ldap.is_active = false;

    ldap_conn
        .update_users_state(vec![&mut active_user_in_ldap], &pool, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    // Group should be modified to remove member, not deleted since other members exist
    assert!(ldap_conn.test_client.events_match(
        &[
            LdapEvent::ObjectModified {
                old_dn: ldap_conn.config.group_dn(&group.name),
                new_dn: ldap_conn.config.group_dn(&group.name),
                mods: vec![Mod::Delete(
                    ldap_conn.config.ldap_group_member_attr.clone(),
                    hashset![ldap_conn.config.user_dn(&active_user_in_ldap).to_string()],
                )],
            },
            LdapEvent::ObjectDeleted {
                dn: ldap_conn.config.user_dn(&active_user_in_ldap),
            },
        ],
        true,
    ));

    ldap_conn.test_client.clear_events();

    // Manually clean up LDAP state to simulate previous operations
    ldap_conn.test_client_mut().remove_test_membership(
        &group.clone().as_noid(),
        &active_user_in_ldap.clone().as_noid(),
        &config,
    );
    ldap_conn
        .test_client_mut()
        .remove_test_user(&active_user_in_ldap.clone().as_noid(), &config);

    ldap_conn
        .update_users_state(
            vec![&mut another_active_user_in_ldap],
            &pool,
            &wg_tx,
            &ldap_tx,
        )
        .await
        .unwrap();

    // Now removing the last member should delete both group and user
    assert!(ldap_conn.test_client.events_match(
        &[
            LdapEvent::ObjectDeleted {
                dn: ldap_conn.config.group_dn(&group.name),
            },
            LdapEvent::ObjectDeleted {
                dn: ldap_conn.config.user_dn(&another_active_user_in_ldap),
            },
        ],
        true,
    ));
}

#[tokio::test]
async fn test_get_user() {
    let mut ldap_conn = LDAPConnection::create().await.unwrap();

    ldap_conn.config = LDAPConfig {
        ldap_user_auxiliary_obj_classes: vec![UserObjectClass::InetOrgPerson.name().to_owned()],
        ..ldap_conn.config
    };

    let config = ldap_conn.config.clone();

    let test_user = make_test_user("testuser", None, None);
    ldap_conn
        .test_client_mut()
        .add_test_user(&test_user, &config);
    let search_base = ldap_conn.config.ldap_user_search_base.clone();

    // Helper to verify user data integrity after LDAP retrieval
    let check = |result: User| {
        assert_eq!(result.username, test_user.username);
        assert_eq!(result.first_name, test_user.first_name);
        assert_eq!(result.last_name, test_user.last_name);
        assert_eq!(result.email, test_user.email);
        assert!(result.from_ldap);
        assert_eq!(
            result.ldap_rdn.as_ref(),
            Some(&test_user.ldap_rdn_value().to_owned())
        );
        assert_eq!(result.ldap_user_path.as_ref(), Some(&search_base));
    };

    // By username
    let result = ldap_conn
        .get_user_by_username(&test_user.username)
        .await
        .unwrap();
    check(result);

    // By DN
    let result = ldap_conn.get_user_by_dn(&test_user).await.unwrap();
    check(result);

    // Non-existent user
    let non_existent_user = make_test_user("nonexistent", None, None);
    let result = ldap_conn
        .get_user_by_username(&non_existent_user.username)
        .await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_user_in_ldap_sync_groups() {
    // Empty sync groups configuration = sync all users regardless of group membership
    {
        let mut ldap_conn = LDAPConnection::create().await.unwrap();
        ldap_conn.config.ldap_sync_groups = Vec::new();
        let test_user = make_test_user("user1", None, None);

        let result = ldap_conn
            .user_in_ldap_sync_groups(&test_user)
            .await
            .unwrap();
        assert!(result);
    }

    // User that doesn't exist in LDAP cannot be in any sync groups
    {
        let mut ldap_conn = LDAPConnection::create().await.unwrap();
        ldap_conn.config.ldap_sync_groups = vec!["group1".to_owned(), "group2".to_owned()];
        let test_user = make_test_user("nonexistent", None, None);

        let result = ldap_conn
            .user_in_ldap_sync_groups(&test_user)
            .await
            .unwrap();
        assert!(!result);
    }

    // User exists and is member of at least one configured sync group
    {
        let mut ldap_conn = LDAPConnection::create().await.unwrap();
        let config = ldap_conn.config.clone();
        ldap_conn.config.ldap_sync_groups = vec!["developers".to_owned(), "admins".to_owned()];

        let test_user = make_test_user("user2", None, None);
        ldap_conn
            .test_client_mut()
            .add_test_user(&test_user, &config);

        let developers_group = Group::new("developers");
        let other_group = Group::new("othergroup");

        ldap_conn
            .test_client_mut()
            .add_test_group(&developers_group, &config);
        ldap_conn
            .test_client_mut()
            .add_test_group(&other_group, &config);

        ldap_conn
            .test_client_mut()
            .add_test_membership(&developers_group, &test_user, &config);
        ldap_conn
            .test_client_mut()
            .add_test_membership(&other_group, &test_user, &config);

        let result = ldap_conn
            .user_in_ldap_sync_groups(&test_user)
            .await
            .unwrap();
        assert!(result);
    }

    // User exists but only belongs to groups not in sync configuration
    {
        let mut ldap_conn = LDAPConnection::create().await.unwrap();
        let config = ldap_conn.config.clone();
        ldap_conn.config.ldap_sync_groups = vec!["developers".to_owned(), "admins".to_owned()];

        let test_user = make_test_user("user3", None, None);
        ldap_conn
            .test_client_mut()
            .add_test_user(&test_user, &config);

        let marketing_group = Group::new("marketing");
        let sales_group = Group::new("sales");

        ldap_conn
            .test_client_mut()
            .add_test_group(&marketing_group, &config);
        ldap_conn
            .test_client_mut()
            .add_test_group(&sales_group, &config);

        ldap_conn
            .test_client_mut()
            .add_test_membership(&marketing_group, &test_user, &config);
        ldap_conn
            .test_client_mut()
            .add_test_membership(&sales_group, &test_user, &config);

        let result = ldap_conn
            .user_in_ldap_sync_groups(&test_user)
            .await
            .unwrap();
        assert!(!result);
    }

    // User belongs to multiple sync groups (should still return true)
    {
        let mut ldap_conn = LDAPConnection::create().await.unwrap();
        let config = ldap_conn.config.clone();
        ldap_conn.config.ldap_sync_groups = vec![
            "developers".to_owned(),
            "admins".to_owned(),
            "qa".to_owned(),
        ];

        let test_user = make_test_user("user4", None, None);
        ldap_conn
            .test_client_mut()
            .add_test_user(&test_user, &config);

        let developers_group = Group::new("developers");
        let admins_group = Group::new("admins");
        let marketing_group = Group::new("marketing");

        ldap_conn
            .test_client_mut()
            .add_test_group(&developers_group, &config);
        ldap_conn
            .test_client_mut()
            .add_test_group(&admins_group, &config);
        ldap_conn
            .test_client_mut()
            .add_test_group(&marketing_group, &config);

        ldap_conn
            .test_client_mut()
            .add_test_membership(&developers_group, &test_user, &config);
        ldap_conn
            .test_client_mut()
            .add_test_membership(&admins_group, &test_user, &config);
        ldap_conn
            .test_client_mut()
            .add_test_membership(&marketing_group, &test_user, &config);

        let result = ldap_conn
            .user_in_ldap_sync_groups(&test_user)
            .await
            .unwrap();
        assert!(result);
    }

    // User exists in LDAP but has no group memberships at all
    {
        let mut ldap_conn = LDAPConnection::create().await.unwrap();
        let config = ldap_conn.config.clone();
        ldap_conn.config.ldap_sync_groups = vec!["developers".to_owned(), "admins".to_owned()];

        let test_user = make_test_user("user5", None, None);
        ldap_conn
            .test_client_mut()
            .add_test_user(&test_user, &config);

        let result = ldap_conn
            .user_in_ldap_sync_groups(&test_user)
            .await
            .unwrap();
        assert!(!result);
    }
}

#[test]
fn test_compute_user_sync_changes_empty_lists() {
    let mut ldap_users = Vec::new();
    let mut defguard_users = Vec::new();

    let changes = compute_user_sync_changes(
        &mut ldap_users,
        &mut defguard_users,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // No users in either system, should result in no changes
    assert_eq!(changes.delete_defguard, [] as [User<Id>; 0]);
    assert_eq!(changes.add_defguard, [] as [User; 0]);
    assert_eq!(changes.delete_ldap, [] as [User; 0]);
    assert_eq!(changes.add_ldap, [] as [User<Id>; 0]);
}

#[test]
fn test_ldap_authority_add_to_defguard() {
    let ldap_user = User::new(
        "test_user",
        Some("test_password"),
        "last name",
        "first name",
        "email@email.com",
        None,
    );

    let mut ldap_users = vec![ldap_user];
    let mut defguard_users = Vec::new();

    let changes = compute_user_sync_changes(
        &mut ldap_users,
        &mut defguard_users,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // When LDAP is authoritative, users in LDAP but not Defguard should be added to Defguard
    assert_eq!(changes.delete_defguard, [] as [User<Id>; 0]);
    assert_eq!(changes.add_defguard.len(), 1);
    assert_eq!(changes.add_defguard[0].username, "test_user");
    assert_eq!(changes.delete_ldap, [] as [User; 0]);
    assert_eq!(changes.add_ldap, [] as [User<Id>; 0]);
}

#[sqlx::test]
fn test_ldap_authority_delete_from_defguard(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;

    let defguard_user = User::new(
        "test_user",
        Some("test_password"),
        "last name",
        "first name",
        "email@email.com",
        None,
    )
    .save(&pool)
    .await
    .unwrap();

    let mut ldap_users = Vec::new();
    let mut defguard_users = vec![defguard_user];

    let changes = compute_user_sync_changes(
        &mut ldap_users,
        &mut defguard_users,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // When LDAP is authoritative, users in Defguard but not LDAP should be removed from Defguard
    assert_eq!(changes.delete_defguard.len(), 1);
    assert_eq!(changes.delete_defguard[0].username, "test_user");
    assert_eq!(changes.add_defguard, [] as [User; 0]);
    assert_eq!(changes.delete_ldap, [] as [User; 0]);
    assert_eq!(changes.add_ldap, [] as [User<Id>; 0]);
}

#[sqlx::test]
fn test_defguard_authority_add_to_ldap(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;

    let defguard_user = User::new(
        "test_user",
        Some("test_password"),
        "last name",
        "first name",
        "email@email.com",
        None,
    )
    .save(&pool)
    .await
    .unwrap();

    let mut ldap_users = Vec::new();
    let mut defguard_users = vec![defguard_user];

    let changes = compute_user_sync_changes(
        &mut ldap_users,
        &mut defguard_users,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    // When Defguard is authoritative, users in Defguard but not LDAP should be added to LDAP
    assert_eq!(changes.delete_defguard, [] as [User<Id>; 0]);
    assert_eq!(changes.add_defguard, [] as [User; 0]);
    assert_eq!(changes.delete_ldap, [] as [User; 0]);
    assert_eq!(changes.add_ldap.len(), 1);
    assert_eq!(changes.add_ldap[0].username, "test_user");
}

#[test]
fn test_defguard_authority_delete_from_ldap() {
    let ldap_user = User::new(
        "test_user",
        Some("test_password"),
        "last name",
        "first name",
        "email@email.com",
        None,
    );

    let mut ldap_users = vec![ldap_user];
    let mut defguard_users = Vec::new();

    let changes = compute_user_sync_changes(
        &mut ldap_users,
        &mut defguard_users,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    // When Defguard is authoritative, users in LDAP but not Defguard should be removed from LDAP
    assert_eq!(changes.delete_defguard, [] as [User<Id>; 0]);
    assert_eq!(changes.add_defguard, [] as [User; 0]);
    assert_eq!(changes.delete_ldap.len(), 1);
    assert_eq!(changes.delete_ldap[0].username, "test_user");
    assert_eq!(changes.add_ldap, [] as [User<Id>; 0]);
}

#[sqlx::test]
fn test_matching_users_no_changes(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;

    let ldap_user = User::new(
        "test_user",
        Some("test_password"),
        "last name",
        "first name",
        "email@email.com",
        None,
    );

    let defguard_user = User::new(
        "test_user",
        Some("test_password"),
        "last name",
        "first name",
        "email@email.com",
        None,
    )
    .save(&pool)
    .await
    .unwrap();

    let mut ldap_users = vec![ldap_user];
    let mut defguard_users = vec![defguard_user];

    // Test both authority directions with identical users
    let changes_ldap = compute_user_sync_changes(
        &mut ldap_users.clone(),
        &mut defguard_users.clone(),
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // Identical users should result in no sync changes regardless of authority
    assert_eq!(changes_ldap.delete_defguard, [] as [User<Id>; 0]);
    assert_eq!(changes_ldap.add_defguard, [] as [User; 0]);
    assert_eq!(changes_ldap.delete_ldap, [] as [User; 0]);
    assert_eq!(changes_ldap.add_ldap, [] as [User<Id>; 0]);

    let changes_defguard = compute_user_sync_changes(
        &mut ldap_users,
        &mut defguard_users,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    assert_eq!(changes_defguard.delete_defguard, [] as [User<Id>; 0]);
    assert_eq!(changes_defguard.add_defguard, [] as [User; 0]);
    assert_eq!(changes_defguard.delete_ldap, [] as [User; 0]);
    assert_eq!(changes_defguard.add_ldap, [] as [User<Id>; 0]);
}

#[test]
fn test_compute_group_sync_changes_empty_maps() {
    let defguard_memberships = HashMap::new();
    let ldap_memberships = HashMap::new();

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // No groups in either system, should result in no changes
    assert!(changes.delete_defguard.is_empty());
    assert!(changes.add_defguard.is_empty());
    assert!(changes.delete_ldap.is_empty());
    assert!(changes.add_ldap.is_empty());
}

#[test]
fn test_ldap_authority_add_group_to_defguard() {
    let defguard_memberships = HashMap::new();
    let mut ldap_memberships = HashMap::new();
    let test_user = make_test_user("user1", None, None);
    ldap_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![&test_user]),
    );

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // When LDAP is authoritative, groups in LDAP but not Defguard should be added to Defguard
    assert!(changes.delete_defguard.is_empty());
    assert_eq!(changes.add_defguard.len(), 1);
    assert!(changes.add_defguard.contains_key("test_group"));
    assert_eq!(changes.add_defguard["test_group"].len(), 1);
    assert!(changes.add_defguard["test_group"].contains(&test_user));
    assert!(changes.delete_ldap.is_empty());
    assert!(changes.add_ldap.is_empty());
}

#[sqlx::test]
fn test_ldap_authority_delete_group_from_defguard(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let mut defguard_memberships = HashMap::new();
    let test_user = make_test_user("user1", None, None)
        .save(&pool)
        .await
        .unwrap();
    defguard_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![test_user.clone()]),
    );
    let ldap_memberships = HashMap::new();

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // When LDAP is authoritative, groups in Defguard but not LDAP should be removed from Defguard
    assert_eq!(changes.delete_defguard.len(), 1);
    assert!(changes.delete_defguard.contains_key("test_group"));
    assert_eq!(changes.delete_defguard["test_group"].len(), 1);
    assert!(changes.delete_defguard["test_group"].contains(&test_user));
    assert!(changes.add_defguard.is_empty());
    assert!(changes.delete_ldap.is_empty());
    assert!(changes.add_ldap.is_empty());
}

#[sqlx::test]
fn test_defguard_authority_add_group_to_ldap(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let mut defguard_memberships = HashMap::new();
    let test_user = make_test_user("user1", None, None)
        .save(&pool)
        .await
        .unwrap();
    defguard_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![test_user.clone()]),
    );
    let ldap_memberships = HashMap::new();

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    // When Defguard is authoritative, groups in Defguard but not LDAP should be added to LDAP
    assert!(changes.delete_defguard.is_empty());
    assert!(changes.add_defguard.is_empty());
    assert!(changes.delete_ldap.is_empty());
    assert_eq!(changes.add_ldap.len(), 1);
    assert!(changes.add_ldap.contains_key("test_group"));
    assert_eq!(changes.add_ldap["test_group"].len(), 1);
    assert!(changes.add_ldap["test_group"].contains(&test_user));
}

#[test]
fn test_defguard_authority_delete_group_from_ldap() {
    let defguard_memberships = HashMap::new();
    let mut ldap_memberships = HashMap::new();
    let test_user = make_test_user("user1", None, None);
    ldap_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![&test_user]),
    );

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    // When Defguard is authoritative, groups in LDAP but not Defguard should be removed from LDAP
    assert!(changes.delete_defguard.is_empty());
    assert!(changes.add_defguard.is_empty());
    assert_eq!(changes.delete_ldap.len(), 1);
    assert!(changes.delete_ldap.contains_key("test_group"));
    assert_eq!(changes.delete_ldap["test_group"].len(), 1);
    assert!(changes.delete_ldap["test_group"].contains(&test_user));
    assert!(changes.add_ldap.is_empty());
}

#[sqlx::test]
fn test_matching_groups_no_changes(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let mut defguard_memberships = HashMap::new();
    let test_user = make_test_user("user1", None, None);
    let test_user_id = test_user.clone().save(&pool).await.unwrap();
    defguard_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![test_user_id]),
    );
    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![&test_user]),
    );

    // Test both authority directions with identical group memberships
    let changes_ldap = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships.clone(),
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // Identical group memberships should result in no changes regardless of authority
    assert!(
        changes_ldap.delete_defguard.is_empty()
            || changes_ldap.delete_defguard["test_group"].is_empty()
    );
    assert!(
        changes_ldap.add_defguard.is_empty() || changes_ldap.add_defguard["test_group"].is_empty()
    );
    assert!(
        changes_ldap.delete_ldap.is_empty() || changes_ldap.delete_ldap["test_group"].is_empty()
    );
    assert!(changes_ldap.add_ldap.is_empty() || changes_ldap.add_ldap["test_group"].is_empty());

    let changes_defguard = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    assert!(
        changes_defguard.delete_defguard.is_empty()
            || changes_defguard.delete_defguard["test_group"].is_empty()
    );
    assert!(
        changes_defguard.add_defguard.is_empty()
            || changes_defguard.add_defguard["test_group"].is_empty()
    );
    assert!(
        changes_defguard.delete_ldap.is_empty()
            || changes_defguard.delete_ldap["test_group"].is_empty()
    );
    assert!(
        changes_defguard.add_ldap.is_empty() || changes_defguard.add_ldap["test_group"].is_empty()
    );
}

#[sqlx::test]
fn test_ldap_authority_add_users_to_group(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let test_user = make_test_user("user1", None, None);
    let test_user_id = test_user.clone().save(&pool).await.unwrap();
    let test_user2 = make_test_user("user2", None, None);
    let mut defguard_memberships = HashMap::new();
    defguard_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![test_user_id]),
    );
    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![&test_user, &test_user2]),
    );

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // LDAP has additional user that should be added to Defguard group
    assert!(changes.add_defguard.contains_key("test_group"));
    assert_eq!(changes.add_defguard["test_group"].len(), 1);
    assert!(changes.add_defguard["test_group"].contains(&test_user2));
}

#[sqlx::test]
fn test_ldap_authority_remove_users_from_group(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let mut defguard_memberships = HashMap::new();
    let user1 = make_test_user("user1", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user2 = make_test_user("user2", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user1_noid = user1.clone().as_noid();
    defguard_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![user1, user2.clone()]),
    );
    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![&user1_noid]),
    );

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // Defguard has additional user that should be removed to match LDAP
    assert!(changes.delete_defguard.contains_key("test_group"));
    assert_eq!(changes.delete_defguard["test_group"].len(), 1);
    assert!(changes.delete_defguard["test_group"].contains(&user2));
}

#[sqlx::test]
fn test_multiple_groups_ldap_authority(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let user1 = make_test_user("user1", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user2 = make_test_user("user2", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user3 = make_test_user("user3", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user4 = make_test_user("user4", None, None);
    let user5 = make_test_user("user5", None, None);
    let user6 = make_test_user("user6", None, None);
    let user1_noid = user1.clone().as_noid();
    let mut defguard_memberships = HashMap::new();
    defguard_memberships.insert(
        "group1".to_owned(),
        HashSet::from_iter(vec![user1.clone(), user2.clone()]),
    );
    defguard_memberships.insert("group2".to_owned(), HashSet::from_iter(vec![user3.clone()]));

    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert(
        "group1".to_owned(),
        HashSet::from_iter(vec![&user1_noid, &user4]),
    );
    ldap_memberships.insert(
        "group3".to_owned(),
        HashSet::from_iter(vec![&user5, &user6]),
    );

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // Complex multi-group scenario with LDAP as authority:
    // group1: remove user2, add user4 (partial membership sync)
    assert!(changes.delete_defguard.contains_key("group1"));
    assert_eq!(changes.delete_defguard["group1"].len(), 1);
    assert!(changes.delete_defguard["group1"].contains(&user2));
    assert!(changes.add_defguard.contains_key("group1"));
    assert_eq!(changes.add_defguard["group1"].len(), 1);
    assert!(changes.add_defguard["group1"].contains(&user4));

    // group2: delete entirely from Defguard (not in LDAP)
    assert!(changes.delete_defguard.contains_key("group2"));
    assert_eq!(changes.delete_defguard["group2"].len(), 1);
    assert!(changes.delete_defguard["group2"].contains(&user3));

    // group3: add entirely to Defguard (new in LDAP)
    assert!(changes.add_defguard.contains_key("group3"));
    assert_eq!(changes.add_defguard["group3"].len(), 2);
    assert!(changes.add_defguard["group3"].contains(&user5));
    assert!(changes.add_defguard["group3"].contains(&user6));

    // LDAP should not be modified when it's the authority
    assert!(changes.delete_ldap.is_empty());
    assert!(changes.add_ldap.is_empty());
}

#[sqlx::test]
fn test_multiple_groups_defguard_authority(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let user1 = make_test_user("user1", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user2 = make_test_user("user2", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user5 = make_test_user("user5", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user6 = make_test_user("user6", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user1_noid = user1.clone().as_noid();
    let user4 = make_test_user("user4", None, None);
    let user3 = make_test_user("user3", None, None);
    let mut defguard_memberships = HashMap::new();
    defguard_memberships.insert(
        "group1".to_owned(),
        HashSet::from_iter(vec![user1.clone(), user2.clone()]),
    );
    defguard_memberships.insert(
        "group3".to_owned(),
        HashSet::from_iter(vec![user5.clone(), user6.clone()]),
    );

    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert(
        "group1".to_owned(),
        HashSet::from_iter(vec![&user1_noid, &user4]),
    );
    ldap_memberships.insert("group2".to_owned(), HashSet::from_iter(vec![&user3]));

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    assert!(changes.delete_defguard.is_empty());
    assert!(changes.add_defguard.is_empty());

    // group1: add user2, remove user4
    assert!(changes.add_ldap.contains_key("group1"));
    assert_eq!(changes.add_ldap["group1"].len(), 1);
    assert!(changes.add_ldap["group1"].contains(&user2));
    assert!(changes.delete_ldap.contains_key("group1"));
    assert_eq!(changes.delete_ldap["group1"].len(), 1);
    assert!(changes.delete_ldap["group1"].contains(&user4));

    // group2: should be deleted entirely
    assert!(changes.delete_ldap.contains_key("group2"));
    assert_eq!(changes.delete_ldap["group2"].len(), 1);
    assert!(changes.delete_ldap["group2"].contains(&user3));

    // group3: should be added entirely to LDAP
    assert!(changes.add_ldap.contains_key("group3"));
    assert_eq!(changes.add_ldap["group3"].len(), 2);
    assert!(changes.add_ldap["group3"].contains(&user5));
    assert!(changes.add_ldap["group3"].contains(&user6));
}

#[test]
fn test_empty_groups() {
    let mut defguard_memberships = HashMap::new();
    defguard_memberships.insert("empty_group1".to_owned(), HashSet::new());

    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert("empty_group2".to_owned(), HashSet::new());

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // empty_group1 should be deleted from defguard (it's not in LDAP)
    assert!(changes.delete_defguard.contains_key("empty_group1"));
    assert_eq!(changes.delete_defguard["empty_group1"].len(), 0);
    assert!(changes.delete_defguard["empty_group1"].is_empty());

    // empty_group2 should be added to defguard (it's in LDAP)
    assert!(changes.add_defguard.contains_key("empty_group2"));
    assert_eq!(changes.add_defguard["empty_group2"].len(), 0);
    assert!(changes.add_defguard["empty_group2"].is_empty());
}

#[sqlx::test]
fn test_complex_group_memberships(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let user1 = make_test_user("user1", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user2 = make_test_user("user2", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user3 = make_test_user("user3", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user4 = make_test_user("user4", None, None);
    let user5 = make_test_user("user5", None, None)
        .save(&pool)
        .await
        .unwrap();
    let user1_noid = user1.clone().as_noid();
    let user2_noid = user2.clone().as_noid();
    let user3_noid = user3.clone().as_noid();

    let mut defguard_memberships = HashMap::new();
    defguard_memberships.insert(
        "group1".to_owned(),
        HashSet::from_iter(vec![user1.clone(), user2.clone()]),
    );
    defguard_memberships.insert(
        "group2".to_owned(),
        HashSet::from_iter(vec![user1.clone(), user2.clone(), user3.clone()]),
    );
    defguard_memberships.insert(
        "group3".to_owned(),
        HashSet::from_iter(vec![user1.clone(), user5.clone()]),
    );

    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert(
        "group1".to_owned(),
        HashSet::from_iter(vec![&user1_noid, &user4]),
    );
    ldap_memberships.insert(
        "group2".to_owned(),
        HashSet::from_iter(vec![&user1_noid, &user2_noid, &user4]),
    );
    ldap_memberships.insert(
        "group4".to_owned(),
        HashSet::from_iter(vec![&user2_noid, &user3_noid]),
    );

    // Test with LDAP as authority
    let changes_ldap = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships.clone(),
        Authority::LDAP,
        &LDAPConfig::default(),
    );

    // group1: remove user2, add user4
    assert!(changes_ldap.delete_defguard.contains_key("group1"));
    assert_eq!(changes_ldap.delete_defguard["group1"].len(), 1);
    assert!(changes_ldap.delete_defguard["group1"].contains(&user2));
    assert!(changes_ldap.add_defguard.contains_key("group1"));
    assert_eq!(changes_ldap.add_defguard["group1"].len(), 1);
    assert!(changes_ldap.add_defguard["group1"].contains(&user4));

    // group2: remove user3, add user4
    assert!(changes_ldap.delete_defguard.contains_key("group2"));
    assert_eq!(changes_ldap.delete_defguard["group2"].len(), 1);
    assert!(changes_ldap.delete_defguard["group2"].contains(&user3));
    assert!(changes_ldap.add_defguard.contains_key("group2"));
    assert_eq!(changes_ldap.add_defguard["group2"].len(), 1);
    assert!(changes_ldap.add_defguard["group2"].contains(&user4));

    // group3: should be deleted entirely
    assert!(changes_ldap.delete_defguard.contains_key("group3"));
    assert_eq!(changes_ldap.delete_defguard["group3"].len(), 2);

    // group4: should be added entirely
    assert!(changes_ldap.add_defguard.contains_key("group4"));
    assert_eq!(changes_ldap.add_defguard["group4"].len(), 2);
    assert!(changes_ldap.add_defguard["group4"].contains(&user2_noid));
    assert!(changes_ldap.add_defguard["group4"].contains(&user3_noid));

    // Test with Defguard as authority
    let changes_defguard = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::Defguard,
        &LDAPConfig::default(),
    );

    // group1: add user2, remove user4
    assert!(changes_defguard.add_ldap.contains_key("group1"));
    assert_eq!(changes_defguard.add_ldap["group1"].len(), 1);
    assert!(changes_defguard.add_ldap["group1"].contains(&user2));
    assert!(changes_defguard.delete_ldap.contains_key("group1"));
    assert_eq!(changes_defguard.delete_ldap["group1"].len(), 1);
    assert!(changes_defguard.delete_ldap["group1"].contains(&user4));

    // group2: add user3, remove user4
    assert!(changes_defguard.add_ldap.contains_key("group2"));
    assert_eq!(changes_defguard.add_ldap["group2"].len(), 1);
    assert!(changes_defguard.add_ldap["group2"].contains(&user3));
    assert!(changes_defguard.delete_ldap.contains_key("group2"));
    assert_eq!(changes_defguard.delete_ldap["group2"].len(), 1);
    assert!(changes_defguard.delete_ldap["group2"].contains(&user4));

    // group3: should be added entirely to ldap
    assert!(changes_defguard.add_ldap.contains_key("group3"));
    assert_eq!(changes_defguard.add_ldap["group3"].len(), 2);

    // group4: should be deleted entirely from ldap
    assert!(changes_defguard.delete_ldap.contains_key("group4"));
    assert_eq!(changes_defguard.delete_ldap["group4"].len(), 2);
    assert!(changes_defguard.delete_ldap["group4"].contains(&user2_noid));
    assert!(changes_defguard.delete_ldap["group4"].contains(&user3_noid));
}

#[test]
fn test_extract_intersecting_users_empty() {
    let mut defguard_users = Vec::<User<Id>>::new();
    let mut ldap_users = Vec::<User>::new();

    let result =
        extract_intersecting_users(&mut defguard_users, &mut ldap_users, &LDAPConfig::default());

    // Empty lists should result in no intersections and no remaining users
    assert_eq!(result, [] as [(User, User<Id>); 0]);
    assert_eq!(defguard_users, [] as [User<Id>; 0]);
    assert_eq!(ldap_users, [] as [User; 0]);
}

#[sqlx::test]
fn test_extract_intersecting_users_with_matches(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;

    let user1 = User::new(
        "user1",
        Some("password"),
        "Last1",
        "First1",
        "user1@example.com",
        None,
    )
    .save(&pool)
    .await
    .unwrap();

    let user2 = User::new(
        "user2",
        Some("password"),
        "Last2",
        "First2",
        "user2@example.com",
        None,
    )
    .save(&pool)
    .await
    .unwrap();

    let user3 = User::new(
        "user3",
        Some("password"),
        "Last3",
        "First3",
        "user3@example.com",
        None,
    )
    .save(&pool)
    .await
    .unwrap();

    // Create LDAP users with some matching and some unique usernames
    let ldap_user1 = User::new(
        "user1",
        Some("ldap_password"),
        "LdapLast1",
        "LdapFirst1",
        "ldap_user1@example.com",
        None,
    );

    let ldap_user2 = User::new(
        "user2",
        Some("ldap_password"),
        "LdapLast2",
        "LdapFirst2",
        "ldap_user2@example.com",
        None,
    );

    let ldap_user4 = User::new(
        "user4",
        Some("ldap_password"),
        "LdapLast4",
        "LdapFirst4",
        "ldap_user4@example.com",
        None,
    );

    let mut defguard_users = vec![user1, user2, user3];
    let mut ldap_users = vec![ldap_user1, ldap_user2, ldap_user4];

    let result =
        extract_intersecting_users(&mut defguard_users, &mut ldap_users, &LDAPConfig::default());

    // Should extract users with matching usernames, leaving unmatched users in original lists
    assert_eq!(result.len(), 2);

    // Verify the matched pairs are correctly identified by username
    let usernames: Vec<(&str, &str)> = result
        .iter()
        .map(|(ldap, defguard)| (ldap.username.as_str(), defguard.username.as_str()))
        .collect();

    assert!(usernames.contains(&("user1", "user1")));
    assert!(usernames.contains(&("user2", "user2")));

    // Verify unmatched users remain in their respective lists
    assert_eq!(defguard_users.len(), 1);
    assert_eq!(defguard_users[0].username, "user3");

    assert_eq!(ldap_users.len(), 1);
    assert_eq!(ldap_users[0].username, "user4");
}

#[sqlx::test]
fn test_extract_intersecting_users_no_matches(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;

    let mut defguard_users = vec![
        User::new(
            "user1",
            Some("password"),
            "Last1",
            "First1",
            "user1@example.com",
            None,
        )
        .save(&pool)
        .await
        .unwrap(),
    ];

    let mut ldap_users = vec![User::new(
        "user2",
        Some("password"),
        "Last",
        "First",
        "email@example.com",
        None,
    )];

    let result =
        extract_intersecting_users(&mut defguard_users, &mut ldap_users, &LDAPConfig::default());

    // No matching usernames should result in no intersections and all users remaining
    assert_eq!(result, [] as [(User, User<Id>); 0]);
    assert_eq!(defguard_users.len(), 1);
    assert_eq!(ldap_users.len(), 1);
}

#[sqlx::test]
async fn test_fix_missing_user_path(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    // User exists in both Defguard and LDAP with matching RDN
    {
        let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
        let config = ldap_conn.config.clone();

        let mut user1 = User::new(
            "user1",
            Some("test_password"),
            "Last",
            "First",
            "user1@example.com",
            None,
        );
        user1.ldap_rdn = Some("user1".to_owned());
        user1.ldap_user_path = None;
        user1.from_ldap = true;
        let user1 = user1.save(&pool).await.unwrap();

        let mut ldap_user = user1.clone().as_noid();
        ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user, &config);

        ldap_conn.fix_missing_user_path(&pool).await.unwrap();

        let updated_user = User::find_by_id(&pool, user1.id).await.unwrap().unwrap();
        assert_eq!(
            updated_user.ldap_user_path,
            Some("ou=users,dc=example,dc=com".to_owned())
        );
    }

    // User with mismatched RDN should not be updated
    {
        let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
        let config = ldap_conn.config.clone();

        let mut user2 = User::new(
            "user2",
            Some("test_password"),
            "Last",
            "First",
            "user2@example.com",
            None,
        );
        user2.ldap_rdn = Some("user2_defguard".to_owned());
        user2.ldap_user_path = None;
        user2.from_ldap = true;
        let user2 = user2.save(&pool).await.unwrap();

        let mut ldap_user = User::new(
            "user2",
            Some("test_password"),
            "Last",
            "First",
            "user2@example.com",
            None,
        );
        ldap_user.ldap_rdn = Some("user2_ldap".to_owned());
        ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user, &config);

        ldap_conn.fix_missing_user_path(&pool).await.unwrap();

        // path was NOT updated due to RDN mismatch
        let updated_user = User::find_by_id(&pool, user2.id).await.unwrap().unwrap();
        assert_eq!(updated_user.ldap_user_path, None);
    }

    // User not found in LDAP should remain unchanged
    {
        let mut ldap_conn = super::LDAPConnection::create().await.unwrap();

        let mut user3 = User::new(
            "user3",
            Some("test_password"),
            "Last",
            "First",
            "user3@example.com",
            None,
        );
        user3.ldap_rdn = Some("user3".to_owned());
        user3.ldap_user_path = None; // Missing path
        user3.from_ldap = true;
        let user3 = user3.save(&pool).await.unwrap();

        ldap_conn.fix_missing_user_path(&pool).await.unwrap();

        let updated_user = User::find_by_id(&pool, user3.id).await.unwrap().unwrap();
        assert_eq!(updated_user.ldap_user_path, None);
    }

    // User that already has path should not be changed
    {
        let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
        let config = ldap_conn.config.clone();

        let mut user4 = User::new(
            "user4",
            Some("test_password"),
            "Last",
            "First",
            "user4@example.com",
            None,
        );
        user4.ldap_rdn = Some("user4".to_owned());
        user4.ldap_user_path = Some("ou=existing,dc=example,dc=com".to_owned());
        user4.from_ldap = true;
        let user4 = user4.save(&pool).await.unwrap();

        let mut ldap_user = user4.clone().as_noid();
        ldap_user.ldap_user_path = Some("ou=different,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user, &config);

        ldap_conn.fix_missing_user_path(&pool).await.unwrap();

        let updated_user = User::find_by_id(&pool, user4.id).await.unwrap().unwrap();
        assert_eq!(
            updated_user.ldap_user_path,
            Some("ou=existing,dc=example,dc=com".to_owned())
        );
        assert_eq!(updated_user.id, user4.id);
    }
}

/// A group member the directory spells with `\,` must resolve to the user it names.
#[sqlx::test]
async fn test_sync_resolves_membership_for_comma_in_rdn(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    ldap_conn.config.ldap_username_attr = "uid".to_owned();
    ldap_conn.config.ldap_user_rdn_attr = Some("cn".to_owned());
    let config = ldap_conn.config.clone();

    let group = Group::new("directory-group").save(&pool).await.unwrap();
    let path = "OU=Members,DC=example,DC=com";
    let ldap_user = make_test_user(
        "jdoe",
        Some("Doe, John - jdoe".to_owned()),
        Some(path.to_owned()),
    );
    let directory_dn = format!(r"CN=Doe\, John - jdoe,{path}");
    assert_ne!(config.user_dn(&ldap_user), Dn::from(directory_dn.as_str()));

    let mut defguard_user = ldap_user.clone();
    defguard_user.from_ldap = true;
    let defguard_user = defguard_user.save(&pool).await.unwrap();

    ldap_conn
        .test_client_mut()
        .add_test_user_with_dn(&ldap_user, &directory_dn);
    let ldap_group = group.clone().as_noid();
    ldap_conn
        .test_client_mut()
        .add_test_group(&ldap_group, &config);
    ldap_conn
        .test_client_mut()
        .add_test_membership_with_dn(&ldap_group, &directory_dn, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    assert_eq!(
        group.member_usernames(&pool).await.unwrap(),
        vec![defguard_user.username]
    );
}
/// A dry run must preview the additions/removals a full sync would make while writing nothing
/// to LDAP or the Defguard database. This guards the hard "no import" requirement of the LDAP
/// setup preview.
#[sqlx::test]
async fn test_ldap_dry_run_previews_changes_without_writing(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    // Present only in Defguard: a full sync with LDAP authority would remove this user.
    make_test_user("defguard_only", Some("defguard_only".to_owned()), None)
        .save(&pool)
        .await
        .unwrap();

    // Present only in LDAP: a full sync with LDAP authority would import this user.
    let ldap_only = make_test_user("ldap_only", Some("ldap_only".to_owned()), None);
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_only, &config);

    let before = defguard_sync_snapshot(&pool).await;
    ldap_conn.test_client_mut().clear_events();

    let result = ldap_conn.dry_run(&pool, Authority::LDAP).await.unwrap();

    let added: Vec<_> = result
        .defguard
        .iter()
        .filter(|u| matches!(u.action, LdapDryRunAction::Add))
        .map(|u| u.username.as_str())
        .collect();
    let removed: Vec<_> = result
        .defguard
        .iter()
        .filter(|u| matches!(u.action, LdapDryRunAction::Remove))
        .map(|u| u.username.as_str())
        .collect();
    assert_eq!(added, vec!["ldap_only"]);
    assert_eq!(removed, vec!["defguard_only"]);

    // The dry run must not touch LDAP or the Defguard database.
    assert!(
        ldap_conn.test_client.get_events().is_empty(),
        "dry run emitted LDAP operations: {:?}",
        ldap_conn.test_client.get_events()
    );
    assert_eq!(
        before,
        defguard_sync_snapshot(&pool).await,
        "dry run mutated Defguard state"
    );
}

/// A Defguard user that exists in LDAP but has no stored LDAP path must not be previewed as
/// both removed and re-added. A real full sync backfills the missing path first (so the DNs
/// match and the user is treated as unchanged); the dry run replicates that in memory.
#[sqlx::test]
async fn test_ldap_dry_run_does_not_double_list_user_with_missing_path(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    // Locally-created user with no LDAP path yet, same RDN as the LDAP entry.
    make_test_user("shared_user", Some("shared_user".to_owned()), None)
        .save(&pool)
        .await
        .unwrap();

    // Same user in LDAP, living in an OU (so its DN differs until the path is reconciled).
    let mut ldap_user = make_test_user("shared_user", Some("shared_user".to_owned()), None);
    ldap_user.ldap_user_path = Some("ou=people,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    let result = ldap_conn.dry_run(&pool, Authority::LDAP).await.unwrap();

    let mentions: Vec<_> = result
        .defguard
        .iter()
        .chain(result.ldap.iter())
        .filter(|u| u.username == "shared_user")
        .collect();
    assert!(
        mentions.is_empty(),
        "user with a missing path was listed as a change: {mentions:?}"
    );
}

/// A disabled Defguard user that also exists in LDAP is outside the sync scope, so the change
/// computation sees them as missing from Defguard. A real sync skips such additions because
/// the username already exists in the database; the dry run must not preview them as "to be
/// added" either.
#[sqlx::test]
async fn test_ldap_dry_run_skips_disabled_users_existing_in_defguard(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut disabled_user = make_test_user("disabled_user", Some("disabled_user".to_owned()), None);
    disabled_user.is_active = false;
    disabled_user.save(&pool).await.unwrap();

    let ldap_user = make_test_user("disabled_user", Some("disabled_user".to_owned()), None);
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    let result = ldap_conn.dry_run(&pool, Authority::LDAP).await.unwrap();

    let mentions: Vec<_> = result
        .defguard
        .iter()
        .chain(result.ldap.iter())
        .filter(|u| u.username == "disabled_user")
        .collect();
    assert!(
        mentions.is_empty(),
        "disabled user already present in Defguard was listed as a change: {mentions:?}"
    );
}

/// A Defguard user outside the sync scope is filtered out of the Defguard side of the group
/// diff but not out of the LDAP side, so every run tries to add them to their groups again.
/// The insert is a no-op on an existing membership and must not produce a "group member added"
/// event, otherwise the activity log fills with repeated entries.
#[sqlx::test]
async fn test_sync_does_not_repeat_group_events_for_out_of_scope_users(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let group = Group::new("provisioning").save(&pool).await.unwrap();

    // Account status sync is off here, so a disabled user is out of the sync scope.
    let mut disabled_user = make_test_user("disabled_user", Some("disabled_user".to_owned()), None);
    disabled_user.is_active = false;
    disabled_user.from_ldap = true;
    let disabled_user = disabled_user.save(&pool).await.unwrap();
    disabled_user.add_to_group(&pool, &group).await.unwrap();

    let ldap_user = disabled_user.clone().as_noid();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);
    ldap_conn
        .test_client_mut()
        .add_test_membership(&group.clone().as_noid(), &ldap_user, &config);

    for run in 1..=2 {
        ldap_conn
            .sync(&pool, false, &wg_tx, &ldap_tx)
            .await
            .unwrap();
        let events = drain_ldap_sync_events(&mut ldap_rx);
        assert!(
            !events.iter().any(|event| matches!(
                event,
                LdapSyncEventType::GroupMemberAdded { .. }
                    | LdapSyncEventType::GroupMemberRemoved { .. }
            )),
            "sync run {run} reported a group membership change for an out of scope user: {events:?}"
        );
    }

    // The stored membership must survive, only the reporting stops.
    let members = group.member_usernames(&pool).await.unwrap();
    assert_eq!(members, vec!["disabled_user".to_owned()]);
}

#[sqlx::test]
async fn test_ldap_membership_changes_refresh_firewall_once(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, mut wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let location = make_test_acl_location(&pool).await;
    let mut user = make_test_user(
        "membership_user",
        Some("membership_user".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    user.from_ldap = true;
    let user = user.save(&pool).await.unwrap();
    make_test_device(&pool, &user, &location).await;

    let ldap_user = user.clone().as_noid();
    let group = Group::new("ldap-group");
    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);
    ldap_conn.test_client_mut().add_test_group(&group, &config);
    ldap_conn
        .test_client_mut()
        .add_test_membership(&group, &ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();
    assert_eq!(
        drain_gateway_commands(&mut wg_rx)
            .iter()
            .filter(|event| matches!(
                event,
                GatewayCommand::FirewallConfigChanged(id, _) if *id == location.id
            ))
            .count(),
        1
    );

    // Repeating an already-applied membership change must not refresh the firewall.
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();
    assert!(!drain_gateway_commands(&mut wg_rx).iter().any(
        |event| matches!(event, GatewayCommand::FirewallConfigChanged(id, _) if *id == location.id)
    ));

    ldap_conn
        .test_client_mut()
        .remove_test_membership(&group, &ldap_user, &config);
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();
    assert_eq!(
        drain_gateway_commands(&mut wg_rx)
            .iter()
            .filter(|event| matches!(
                event,
                GatewayCommand::FirewallConfigChanged(id, _) if *id == location.id
            ))
            .count(),
        1
    );
}

#[sqlx::test]
async fn test_ldap_user_deletion_cleans_up_devices(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (wg_tx, mut wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut user = make_test_user(
        "deleted_user",
        Some("deleted_user".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    user.from_ldap = true;
    let user = user.save(&pool).await.unwrap();
    let location = make_test_acl_location(&pool).await;
    let device = make_test_device(&pool, &user, &location).await;

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    assert!(User::find_by_id(&pool, user.id).await.unwrap().is_none());
    assert!(
        Device::find_by_id(&pool, device.id)
            .await
            .unwrap()
            .is_none()
    );
    let network_device = sqlx::query_scalar::<_, Id>(
        "SELECT device_id FROM wireguard_network_device WHERE device_id = $1",
    )
    .bind(device.id)
    .fetch_optional(&pool)
    .await
    .unwrap();
    assert!(network_device.is_none());
    assert!(drain_gateway_commands(&mut wg_rx).iter().any(
        |event| matches!(event, GatewayCommand::DeviceDeleted(info) if info.device.id == device.id)
    ));
}

/// The dry run previews not yet saved settings, so user scoping must follow the connection's
/// config (built from the submitted form values) instead of the globally saved settings.
/// Here the saved settings have no sync group restriction, while the submitted config limits
/// the sync to one group: only members of that group may appear in the preview.
#[sqlx::test]
async fn test_ldap_dry_run_scopes_users_by_submitted_settings(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    // Mirrors a dry run request whose form values restrict the sync to one group.
    ldap_conn.config.ldap_sync_groups = vec!["ldap_sync_group".to_owned()];

    let sync_group = Group::new("ldap_sync_group").save(&pool).await.unwrap();

    // Both users exist only in Defguard, so with LDAP authority any in-scope user is
    // previewed as removed.
    let synced_user = make_test_user("synced_user", Some("synced_user".to_owned()), None)
        .save(&pool)
        .await
        .unwrap();
    synced_user.add_to_group(&pool, &sync_group).await.unwrap();
    make_test_user("outside_user", Some("outside_user".to_owned()), None)
        .save(&pool)
        .await
        .unwrap();

    let result = ldap_conn.dry_run(&pool, Authority::LDAP).await.unwrap();

    let removed: Vec<_> = result
        .defguard
        .iter()
        .filter(|u| matches!(u.action, LdapDryRunAction::Remove))
        .map(|u| u.username.as_str())
        .collect();
    assert_eq!(
        removed,
        vec!["synced_user"],
        "preview must scope users by the submitted sync groups, not the saved settings"
    );
}

#[sqlx::test]
async fn test_sync_users_with_empty_paths_and_nested_ous(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    // user with empty path gets synced from nested OU
    {
        ldap_conn.test_client_mut().clear_events();
        let mut user1 = User::new(
            "user1",
            Some("test_password"),
            "Last",
            "First",
            "user1@example.com",
            None,
        );
        user1.ldap_rdn = Some("user1".to_owned());
        user1.ldap_user_path = None; // Empty path initially
        user1.from_ldap = true;
        let user1 = user1.save(&pool).await.unwrap();
        let original_id = user1.id;

        let mut ldap_user = user1.clone().as_noid();
        ldap_user.ldap_user_path =
            Some("ou=developers,ou=engineering,ou=users,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user, &config);

        ldap_conn
            .sync(&pool, false, &wg_tx, &ldap_tx)
            .await
            .unwrap();

        // verify that the user path was updated and ID remains the same
        let updated_user = User::find_by_id(&pool, original_id).await.unwrap().unwrap();
        assert_eq!(updated_user.id, original_id);
        assert_eq!(
            updated_user.ldap_user_path,
            Some("ou=developers,ou=engineering,ou=users,dc=example,dc=com".to_owned())
        );
        assert_eq!(updated_user.username, "user1");
        assert_eq!(ldap_conn.test_client.get_events(), []);
    }

    // user with empty path in deeply nested OU structure
    {
        ldap_conn.test_client_mut().clear_events();
        let mut user2 = User::new(
            "user2",
            Some("test_password"),
            "Last",
            "First",
            "user2@example.com",
            None,
        );
        user2.ldap_rdn = Some("user2".to_owned());
        user2.ldap_user_path = None;
        user2.from_ldap = true;
        let user2 = user2.save(&pool).await.unwrap();
        let original_id = user2.id;

        let mut ldap_user = user2.clone().as_noid();
        ldap_user.ldap_user_path =
            Some("ou=qa,ou=testers,ou=internal,ou=company,ou=users,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user, &config);

        ldap_conn
            .sync(&pool, false, &wg_tx, &ldap_tx)
            .await
            .unwrap();

        let updated_user = User::find_by_id(&pool, original_id).await.unwrap().unwrap();
        assert_eq!(updated_user.id, original_id);
        assert_eq!(
            updated_user.ldap_user_path,
            Some("ou=qa,ou=testers,ou=internal,ou=company,ou=users,dc=example,dc=com".to_owned())
        );
        assert_eq!(updated_user.username, "user2");
        assert_eq!(ldap_conn.test_client.get_events(), []);
    }

    // user exists with matching DN - should update path correctly
    {
        ldap_conn.test_client_mut().clear_events();
        let mut user3 = User::new(
            "user3",
            Some("test_password"),
            "Last",
            "First",
            "user3@example.com",
            None,
        );
        user3.ldap_rdn = Some("user3".to_owned());
        user3.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
        user3.from_ldap = true;
        let user3 = user3.save(&pool).await.unwrap();
        let original_id = user3.id;

        let mut ldap_user = user3.clone().as_noid();
        ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
        ldap_user.email = "updated3@example.com".to_owned();
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user, &config);

        ldap_conn
            .sync(&pool, false, &wg_tx, &ldap_tx)
            .await
            .unwrap();

        // verify user still exists with same ID and path remains consistent
        let updated_user = User::find_by_id(&pool, original_id).await.unwrap().unwrap();
        assert_eq!(updated_user.id, original_id);
        assert_eq!(
            updated_user.ldap_user_path,
            Some("ou=users,dc=example,dc=com".to_owned())
        );
        assert_eq!(updated_user.username, "user3");
        assert_eq!(updated_user.email, "updated3@example.com");
        assert_eq!(ldap_conn.test_client.get_events(), []);
    }

    // multiple users with empty paths in different nested OUs
    {
        ldap_conn.test_client_mut().clear_events();
        let mut user4 = User::new(
            "user4",
            Some("test_password"),
            "Last",
            "First",
            "user4@example.com",
            None,
        );
        user4.ldap_rdn = Some("user4".to_owned());
        user4.ldap_user_path = None; // Empty path
        user4.from_ldap = true;
        let user4 = user4.save(&pool).await.unwrap();
        let original_id4 = user4.id;

        let mut user5 = User::new(
            "user5",
            Some("test_password"),
            "Last",
            "First",
            "user5@example.com",
            None,
        );
        user5.ldap_rdn = Some("user5".to_owned());
        user5.ldap_user_path = None; // Empty path
        user5.from_ldap = true;
        let user5 = user5.save(&pool).await.unwrap();
        let original_id5 = user5.id;

        let mut ldap_user4 = user4.clone().as_noid();
        ldap_user4.ldap_user_path = Some("ou=admins,ou=it,ou=users,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user4, &config);

        let mut ldap_user5 = user5.clone().as_noid();
        ldap_user5.ldap_user_path =
            Some("ou=support,ou=helpdesk,ou=users,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user5, &config);

        ldap_conn
            .sync(&pool, false, &wg_tx, &ldap_tx)
            .await
            .unwrap();

        let updated_user4 = User::find_by_id(&pool, original_id4)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated_user4.id, original_id4);
        assert_eq!(
            updated_user4.ldap_user_path,
            Some("ou=admins,ou=it,ou=users,dc=example,dc=com".to_owned())
        );
        assert_eq!(updated_user4.username, "user4");

        let updated_user5 = User::find_by_id(&pool, original_id5)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated_user5.id, original_id5);
        assert_eq!(
            updated_user5.ldap_user_path,
            Some("ou=support,ou=helpdesk,ou=users,dc=example,dc=com".to_owned())
        );
        assert_eq!(updated_user5.username, "user5");
        assert_eq!(ldap_conn.test_client.get_events(), []);
    }

    // user with matching DN should get attributes synced
    {
        ldap_conn.test_client_mut().clear_events();
        let mut user6 = User::new(
            "user6",
            Some("test_password"),
            "Last",
            "First",
            "user6@example.com",
            None,
        );
        user6.ldap_rdn = Some("user6".to_owned());
        user6.ldap_user_path = Some("ou=support,ou=helpdesk,ou=users,dc=example,dc=com".to_owned());
        user6.from_ldap = true;
        let user6 = user6.save(&pool).await.unwrap();
        let original_id = user6.id;

        let mut ldap_user = user6.clone().as_noid();
        ldap_user.first_name = "UpdatedFirst".to_owned(); // Updated attribute
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_user, &config);

        ldap_conn
            .sync(&pool, false, &wg_tx, &ldap_tx)
            .await
            .unwrap();

        // verify user still exists with same ID and correct path
        let updated_user = User::find_by_id(&pool, original_id).await.unwrap().unwrap();
        assert_eq!(updated_user.id, original_id);
        assert_eq!(
            updated_user.ldap_user_path,
            Some("ou=support,ou=helpdesk,ou=users,dc=example,dc=com".to_owned())
        );
        assert_eq!(updated_user.username, "user6");
        assert_eq!(updated_user.first_name, "UpdatedFirst");
        assert_eq!(ldap_conn.test_client.get_events(), []);
    }

    // user in LDAP only should be added to Defguard
    {
        ldap_conn.test_client_mut().clear_events();
        let mut ldap_only_user = User::new(
            "ldap_only_user",
            Some("test_password"),
            "Last",
            "First",
            "ldap_only@example.com",
            None,
        );
        ldap_only_user.ldap_rdn = Some("ldap_only_user".to_owned());
        ldap_only_user.ldap_user_path =
            Some("ou=dev-team,ou=project-alpha,ou=r&d,ou=users,dc=example,dc=com".to_owned());
        ldap_conn
            .test_client_mut()
            .add_test_user(&ldap_only_user, &config);

        let users_before = User::all(&pool).await.unwrap();
        let count_before = users_before.len();

        ldap_conn
            .sync(&pool, false, &wg_tx, &ldap_tx)
            .await
            .unwrap();

        let users_after = User::all(&pool).await.unwrap();
        assert_eq!(users_after.len(), count_before + 1);

        let added_user = users_after
            .iter()
            .find(|u| u.username == "ldap_only_user")
            .expect("User should be added to Defguard");

        assert_eq!(
            added_user.ldap_user_path,
            Some("ou=dev-team,ou=project-alpha,ou=r&d,ou=users,dc=example,dc=com".to_owned())
        );
        assert_eq!(added_user.username, "ldap_only_user");
        assert!(added_user.from_ldap);
        assert_eq!(ldap_conn.test_client.get_events(), []);
    }
}

#[sqlx::test]
async fn test_sync_simple_nested_ou_changes(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let group1 = Group::new("developers").save(&pool).await.unwrap();

    let mut user1 = make_test_user("user1", None, None);
    user1.ldap_user_path = Some("ou=engineering,ou=dept,dc=example,dc=com".to_owned());
    user1.ldap_rdn = Some("user1".to_owned());
    user1.from_ldap = true;
    let user1 = user1.save(&pool).await.unwrap();
    user1.add_to_group(&pool, &group1).await.unwrap();

    let mut ldap_user1 = user1.clone().as_noid();
    ldap_user1.first_name = "UpdatedFirst1".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user1, &config);
    ldap_conn.test_client_mut().add_test_membership(
        &group1.clone().as_noid(),
        &ldap_user1,
        &config,
    );

    let mut ldap_only_user = make_test_user("user2", None, None);
    ldap_only_user.ldap_user_path =
        Some("ou=contractors,ou=external,ou=projects,ou=temp,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_only_user, &config);
    ldap_conn
        .test_client_mut()
        .add_test_group(&group1.clone().as_noid(), &config);
    ldap_conn.test_client_mut().add_test_membership(
        &group1.clone().as_noid(),
        &ldap_only_user,
        &config,
    );

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    // user1 should be updated
    let updated_user1 = User::find_by_id(&pool, user1.id).await.unwrap().unwrap();
    assert_eq!(updated_user1.first_name, "UpdatedFirst1");
    assert_eq!(updated_user1.id, user1.id);
    assert_eq!(
        updated_user1.ldap_user_path,
        Some("ou=engineering,ou=dept,dc=example,dc=com".to_owned())
    );

    // user2 should be added
    let added_user = User::find_by_username(&pool, "user2")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        added_user.ldap_user_path,
        Some("ou=contractors,ou=external,ou=projects,ou=temp,dc=example,dc=com".to_owned())
    );
    assert!(added_user.from_ldap);

    let user1_groups = updated_user1.member_of_names(&pool).await.unwrap();
    assert!(user1_groups.contains(&"developers".to_owned()));

    let user2_groups = added_user.member_of_names(&pool).await.unwrap();
    assert!(user2_groups.contains(&"developers".to_owned()));

    assert_eq!(ldap_conn.test_client.get_events(), []);

    assert_incremental_sync_converges(&mut ldap_conn, &pool, &wg_tx).await;
}

#[sqlx::test]
async fn test_sync_incremental_with_nested_ou_conflicts(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut user1 = make_test_user("user1", None, None);
    user1.ldap_user_path = Some("ou=dept,dc=example,dc=com".to_owned());
    user1.ldap_rdn = Some("user1".to_owned());
    user1.from_ldap = true;
    let user1 = user1.save(&pool).await.unwrap();

    let mut user2 = make_test_user("user2", None, None);
    user2.ldap_user_path = None;
    user2.ldap_rdn = Some("user2".to_owned());
    user2.from_ldap = true;
    let user2 = user2.save(&pool).await.unwrap();

    let mut user3 = make_test_user("user3", None, None);
    user3.ldap_user_path = Some("ou=wrong,ou=path,dc=example,dc=com".to_owned());
    user3.ldap_rdn = Some("different_rdn".to_owned());
    user3.from_ldap = true;
    let user3 = user3.save(&pool).await.unwrap();

    let mut ldap_user1 = user1.clone().as_noid();
    ldap_user1.ldap_user_path = Some("ou=dept,dc=example,dc=com".to_owned());
    ldap_user1.email = "updated1@example.com".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user1, &config);

    let mut ldap_user2 = user2.clone().as_noid();
    ldap_user2.ldap_user_path =
        Some("ou=found,ou=department,ou=division,dc=example,dc=com".to_owned());
    ldap_user2.first_name = "FoundFirst".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user2, &config);

    let mut ldap_user3 = user3.clone().as_noid();
    ldap_user3.ldap_rdn = Some("different_rdn".to_owned());
    ldap_user3.ldap_user_path = Some("ou=correct,ou=path,dc=example,dc=com".to_owned());
    ldap_user3.last_name = "UpdatedLast".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user3, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    // user1: should get updated attributes and path from intersecting users
    let updated_user1 = User::find_by_id(&pool, user1.id).await.unwrap().unwrap();
    assert_eq!(updated_user1.email, "updated1@example.com");
    assert_eq!(
        updated_user1.ldap_user_path,
        Some("ou=dept,dc=example,dc=com".to_owned())
    );

    let updated_user2 = User::find_by_id(&pool, user2.id).await.unwrap().unwrap();
    assert_eq!(updated_user2.first_name, "FoundFirst");
    assert_eq!(
        updated_user2.ldap_user_path,
        Some("ou=found,ou=department,ou=division,dc=example,dc=com".to_owned())
    );

    // user3 should be re-created as it has a different path
    let deleted_user3 = User::find_by_id(&pool, user3.id).await.unwrap();
    assert!(deleted_user3.is_none());

    let created_user3 = User::find_by_username(&pool, "different_rdn")
        .await
        .unwrap()
        .unwrap();

    assert_ne!(created_user3.id, user3.id);
    assert_eq!(created_user3.first_name, "first name");
    assert_eq!(created_user3.last_name, "UpdatedLast");
    assert_eq!(
        created_user3.ldap_user_path,
        Some("ou=correct,ou=path,dc=example,dc=com".to_owned())
    );
    assert_eq!(ldap_conn.test_client.get_events(), []);
}

#[sqlx::test]
async fn test_sync_defguard_authority_with_complex_nested_ous(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;

    let mut settings = Settings::get_current_settings();
    settings.ldap_is_authoritative = false;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let group1 = Group::new("backend-devs").save(&pool).await.unwrap();
    let group2 = Group::new("frontend-devs").save(&pool).await.unwrap();

    let mut user1 = make_test_user("user1", None, None);
    user1.ldap_user_path =
        Some("ou=backend,ou=engineering,ou=product,ou=company,dc=example,dc=com".to_owned());
    user1.ldap_rdn = Some("user1".to_owned());
    user1.from_ldap = true;
    let user1 = user1.save(&pool).await.unwrap();
    user1.add_to_group(&pool, &group1).await.unwrap();

    let mut user2 = make_test_user("user2", None, None);
    user2.ldap_user_path =
        Some("ou=frontend,ou=ui-ux,ou=design,ou=creative,dc=example,dc=com".to_owned());
    user2.ldap_rdn = Some("user2".to_owned());
    user2.from_ldap = true;
    let user2 = user2.save(&pool).await.unwrap();
    user2.add_to_group(&pool, &group2).await.unwrap();

    let mut defguard_only_user = make_test_user("user3", None, None);
    defguard_only_user.ldap_user_path =
        Some("ou=devops,ou=infrastructure,ou=operations,dc=example,dc=com".to_owned());
    defguard_only_user.from_ldap = false; // Not from LDAP initially
    let defguard_only_user = defguard_only_user.save(&pool).await.unwrap();
    defguard_only_user
        .add_to_group(&pool, &group1)
        .await
        .unwrap();
    defguard_only_user
        .add_to_group(&pool, &group2)
        .await
        .unwrap();

    let mut ldap_user1 = user1.clone().as_noid();
    ldap_user1.email = "old1@example.com".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user1, &config);
    ldap_conn.test_client_mut().add_test_membership(
        &group2.clone().as_noid(),
        &ldap_user1,
        &config,
    );

    let mut ldap_user2 = user2.clone().as_noid();
    ldap_user2.first_name = "OldFirst".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user2, &config);

    let mut ldap_only_user = make_test_user("user4", None, None);
    ldap_only_user.ldap_user_path =
        Some("ou=temp,ou=contractors,ou=external,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_only_user, &config);
    ldap_conn.test_client_mut().add_test_membership(
        &group1.clone().as_noid(),
        &ldap_only_user,
        &config,
    );

    let initial_ldap_users = ldap_conn.get_all_users().await.unwrap();
    let initial_count = initial_ldap_users.len();

    ldap_conn.sync(&pool, true, &wg_tx, &ldap_tx).await.unwrap();

    // intersecting users still exist in Defguard with same IDs
    let updated_user1 = User::find_by_id(&pool, user1.id).await.unwrap().unwrap();
    assert_eq!(updated_user1.id, user1.id);
    assert_eq!(
        updated_user1.ldap_user_path,
        Some("ou=backend,ou=engineering,ou=product,ou=company,dc=example,dc=com".to_owned())
    );
    assert_ne!(updated_user1.email, "old1@example.com"); // Should not be overridden by LDAP with Defguard authority

    let updated_user2 = User::find_by_id(&pool, user2.id).await.unwrap().unwrap();
    assert_eq!(updated_user2.id, user2.id);
    assert_eq!(
        updated_user2.ldap_user_path,
        Some("ou=frontend,ou=ui-ux,ou=design,ou=creative,dc=example,dc=com".to_owned())
    );
    assert_ne!(updated_user2.first_name, "OldFirst"); // Should not be overridden by LDAP with Defguard authority

    let updated_defguard_only = User::find_by_id(&pool, defguard_only_user.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated_defguard_only.id, defguard_only_user.id);
    assert_eq!(
        updated_defguard_only.ldap_user_path,
        Some("ou=devops,ou=infrastructure,ou=operations,dc=example,dc=com".to_owned())
    );

    // LDAP-only user was deleted from Defguard (with Defguard authority)
    let removed_user = User::find_by_username(&pool, "user4").await.unwrap();
    assert!(
        removed_user.is_none(),
        "LDAP-only user should have been deleted from Defguard with Defguard authority"
    );

    let final_ldap_users = ldap_conn.get_all_users().await.unwrap();
    assert_eq!(final_ldap_users.len(), initial_count);

    // group memberships were pushed to LDAP from Defguard
    let user1_groups = updated_user1.member_of_names(&pool).await.unwrap();
    assert!(user1_groups.contains(&"backend-devs".to_owned()));

    let user2_groups = updated_user2.member_of_names(&pool).await.unwrap();
    assert!(user2_groups.contains(&"frontend-devs".to_owned()));

    let user3_groups = updated_defguard_only.member_of_names(&pool).await.unwrap();
    assert!(user3_groups.contains(&"backend-devs".to_owned()));
    assert!(user3_groups.contains(&"frontend-devs".to_owned()));
    assert_ne!(ldap_conn.test_client.get_events(), []);

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::OutboundUserCreated { user }
            if user.username == "user3"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::OutboundUserDeleted { username }
            if username == "user4"
    )));
}

#[sqlx::test]
async fn test_sync_with_ou_path_edge_cases(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    // user with missing path and special characters in OU names
    let mut user2 = make_test_user("user2", None, None);
    user2.ldap_user_path = None;
    user2.ldap_rdn = Some("user2".to_owned());
    user2.from_ldap = true;
    let user2 = user2.save(&pool).await.unwrap();

    let mut ldap_user2 = user2.clone().as_noid();
    ldap_user2.ldap_user_path =
        Some("ou=r&d,ou=research-development,ou=company-name,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user2, &config);

    // user with missing path and minimal OU structure
    let mut user3 = make_test_user("user3", None, None);
    user3.ldap_user_path = None;
    user3.ldap_rdn = Some("user3".to_owned());
    user3.from_ldap = true;
    let user3 = user3.save(&pool).await.unwrap();

    let mut ldap_user3 = user3.clone().as_noid();
    ldap_user3.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user3, &config);

    // user with different DN structure - will be deleted and recreated
    let mut user4 = make_test_user("user4", None, None);
    user4.ldap_user_path = Some("ou=old-structure,dc=example,dc=com".to_owned());
    user4.ldap_rdn = Some("user4".to_owned());
    user4.from_ldap = true;
    let user4 = user4.save(&pool).await.unwrap();

    let mut ldap_user4 = make_test_user("user4", None, None);
    ldap_user4.ldap_user_path =
        Some("ou=new-structure,ou=reorganized,dc=example,dc=com".to_owned());
    ldap_user4.ldap_rdn = Some("user4".to_owned());
    ldap_user4.email = "updated4@example.com".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user4, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let updated_user2 = User::find_by_id(&pool, user2.id).await.unwrap().unwrap();
    assert_eq!(updated_user2.id, user2.id); // Same user
    assert_eq!(
        updated_user2.ldap_user_path,
        Some("ou=r&d,ou=research-development,ou=company-name,dc=example,dc=com".to_owned())
    );

    let updated_user3 = User::find_by_id(&pool, user3.id).await.unwrap().unwrap();
    assert_eq!(updated_user3.id, user3.id); // Same user
    assert_eq!(
        updated_user3.ldap_user_path,
        Some("ou=users,dc=example,dc=com".to_owned())
    );

    // The old user should be deleted and a new one created
    let old_user4_deleted = User::find_by_id(&pool, user4.id).await.unwrap();
    assert!(
        old_user4_deleted.is_none(),
        "Old user4 should be deleted when DN differs"
    );

    let new_user4 = User::find_by_username(&pool, "user4")
        .await
        .unwrap()
        .unwrap();
    assert_ne!(new_user4.id, user4.id, "New user4 should have different ID");
    assert_eq!(new_user4.email, "updated4@example.com");
    assert_eq!(
        new_user4.ldap_user_path,
        Some("ou=new-structure,ou=reorganized,dc=example,dc=com".to_owned())
    );
    assert_eq!(ldap_conn.test_client.get_events(), []);
}

#[sqlx::test]
async fn test_sync_group_membership_with_intersecting_users(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let group1 = Group::new("engineering").save(&pool).await.unwrap();
    let group2 = Group::new("management").save(&pool).await.unwrap();

    let mut user1 = make_test_user("user1", None, None);
    user1.ldap_user_path = Some("ou=backend,ou=engineering,dc=example,dc=com".to_owned());
    user1.ldap_rdn = Some("user1".to_owned());
    user1.from_ldap = true;
    let user1 = user1.save(&pool).await.unwrap();
    user1.add_to_group(&pool, &group1).await.unwrap();

    let mut user2 = make_test_user("user2", None, None);
    user2.ldap_user_path = Some("ou=frontend,ou=engineering,dc=example,dc=com".to_owned());
    user2.ldap_rdn = Some("user2".to_owned());
    user2.from_ldap = true;
    let user2 = user2.save(&pool).await.unwrap();
    user2.add_to_group(&pool, &group1).await.unwrap();

    let ldap_user1 = user1.clone().as_noid();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user1, &config);
    ldap_conn.test_client_mut().add_test_membership(
        &group1.clone().as_noid(),
        &ldap_user1,
        &config,
    );
    ldap_conn.test_client_mut().add_test_membership(
        &group2.clone().as_noid(),
        &ldap_user1,
        &config,
    );

    let ldap_user2 = user2.clone().as_noid();
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user2, &config);
    ldap_conn.test_client_mut().add_test_membership(
        &group2.clone().as_noid(),
        &ldap_user2,
        &config,
    );

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let updated_user1 = User::find_by_id(&pool, user1.id).await.unwrap().unwrap();
    assert_eq!(updated_user1.id, user1.id);
    assert_eq!(
        updated_user1.ldap_user_path,
        Some("ou=backend,ou=engineering,dc=example,dc=com".to_owned())
    );

    let updated_user2 = User::find_by_id(&pool, user2.id).await.unwrap().unwrap();
    assert_eq!(updated_user2.id, user2.id);
    assert_eq!(
        updated_user2.ldap_user_path,
        Some("ou=frontend,ou=engineering,dc=example,dc=com".to_owned())
    );

    let user1_groups = updated_user1.member_of_names(&pool).await.unwrap();
    assert!(user1_groups.iter().any(|e| e == "engineering"));
    assert!(user1_groups.iter().any(|e| e == "management")); // Added from LDAP

    let user2_groups = updated_user2.member_of_names(&pool).await.unwrap();
    assert!(user2_groups.iter().any(|e| e == "management"));
    assert!(!user2_groups.iter().any(|e| e == "engineering")); // Removed from LDAP
    assert_eq!(ldap_conn.test_client.get_events(), []);

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::GroupMemberAdded { group, user }
            if group.name == "management" && user.username == "user1"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::GroupMemberRemoved { group, user }
            if group.name == "engineering" && user.username == "user2"
    )));
}

#[sqlx::test]
async fn test_sync_ldap_to_defguard_does_not_exceed_user_license_limit(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;

    let user_limit = 1;
    // set license with some limits
    let license = License::new(
        "test".to_owned(),
        false,
        None,
        Some(LicenseLimits {
            users: user_limit,
            devices: 100,
            locations: 100,
            network_devices: Some(100),
        }),
        None,
        LicenseTier::Business,
        SupportType::Basic,
        Vec::new(),
    );
    set_cached_license(Some(license));

    let existing_user = make_test_user("existing_user", None, None);
    existing_user.save(&pool).await.unwrap();

    crate::enterprise::limits::update_counts(&pool)
        .await
        .unwrap();

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_only_user = make_test_user("ldap_only_user_limit", None, None);
    ldap_only_user.ldap_rdn = Some("ldap_only_user_limit".to_owned());
    ldap_only_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_only_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let user_count_after_sync = get_counts().user();

    assert!(
        user_count_after_sync <= user_limit,
        "LDAP sync exceeded user license limit: users={user_count_after_sync}, limit={user_limit}"
    );

    let skipped_user = User::find_by_username(&pool, "ldap_only_user_limit")
        .await
        .unwrap();
    assert!(skipped_user.is_none());

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert!(!events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::UserCreated { user }
            if user.username == "ldap_only_user_limit"
    )));
}

/// Two directory accounts sharing one email (e.g. a personal and an admin account) must not
/// abort the whole sync: one of them is skipped and the rest of the run is applied.
#[sqlx::test]
async fn test_sync_skips_new_ldap_user_with_duplicate_email(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();
    let path = "ou=users,dc=example,dc=com";

    let alice = make_test_user("alice", Some("alice".to_owned()), Some(path.to_owned()));
    let mut alice_admin = make_test_user(
        "alice_admin",
        Some("alice_admin".to_owned()),
        Some(path.to_owned()),
    );
    alice_admin.email = alice.email.clone();
    let bob = make_test_user("bob", Some("bob".to_owned()), Some(path.to_owned()));
    for user in [&alice, &alice_admin, &bob] {
        ldap_conn.test_client_mut().add_test_user(user, &config);
    }

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let imported = User::all(&pool).await.unwrap();
    let with_shared_email = imported
        .iter()
        .filter(|user| user.email == alice.email)
        .count();
    assert_eq!(with_shared_email, 1);
    assert!(
        User::find_by_username(&pool, "bob")
            .await
            .unwrap()
            .is_some()
    );

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::UserCreated { user } if user.username == "bob"
    )));
}

/// An email change in LDAP to an address another Defguard user already has must skip that user
/// instead of failing the whole sync.
#[sqlx::test]
async fn test_sync_skips_ldap_email_change_to_taken_email(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();
    let path = "ou=users,dc=example,dc=com";

    let mut carol = make_test_user("carol", Some("carol".to_owned()), Some(path.to_owned()));
    carol.from_ldap = true;
    let mut dave = make_test_user("dave", Some("dave".to_owned()), Some(path.to_owned()));
    dave.from_ldap = true;
    let carol = carol.save(&pool).await.unwrap();
    let dave = dave.save(&pool).await.unwrap();

    let mut ldap_carol = carol.clone().as_noid();
    ldap_carol.email = dave.email.clone();
    let erin = make_test_user("erin", Some("erin".to_owned()), Some(path.to_owned()));
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_carol, &config);
    ldap_conn
        .test_client_mut()
        .add_test_user(&dave.clone().as_noid(), &config);
    ldap_conn.test_client_mut().add_test_user(&erin, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let carol_after = User::find_by_id(&pool, carol.id).await.unwrap().unwrap();
    assert_eq!(carol_after.email, carol.email);
    let dave_after = User::find_by_id(&pool, dave.id).await.unwrap().unwrap();
    assert_eq!(dave_after.email, dave.email);
    assert!(
        User::find_by_username(&pool, "erin")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn test_ldap_rejects_empty_password_without_binding_user() {
    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();
    let username = "ldap_empty_password";
    let user = make_test_user(
        username,
        Some(username.to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    ldap_conn.test_client_mut().add_test_user(&user, &config);

    let result = ldap_conn.get_user_by_credentials(username, "").await;

    assert!(
        !ldap_conn
            .test_client_mut()
            .get_events()
            .iter()
            .any(|event| matches!(event, LdapEvent::UserBound { .. })),
        "LDAP credential validation must not attempt a user bind for an empty password"
    );
    assert!(result.is_err(), "An empty LDAP password must be rejected");
}

#[sqlx::test]
async fn test_ldap_login_does_not_create_user_when_user_license_limit_is_reached(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let user_limit = 1;
    let license = License::new(
        "test".to_owned(),
        false,
        None,
        Some(LicenseLimits {
            users: user_limit,
            devices: 100,
            locations: 100,
            network_devices: Some(100),
        }),
        None,
        LicenseTier::Business,
        SupportType::Basic,
        Vec::new(),
    );
    set_cached_license(Some(license));

    let existing_user = make_test_user("existing_user_ldap_login", None, None);
    existing_user.save(&pool).await.unwrap();
    crate::enterprise::limits::update_counts(&pool)
        .await
        .unwrap();

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_only_user = make_test_user("ldap_login_only_user_limit", None, None);
    ldap_only_user.ldap_rdn = Some("ldap_login_only_user_limit".to_owned());
    ldap_only_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_only_user, &config);

    let login_result = super::utils::login_through_ldap_with_connection(
        &pool,
        &mut ldap_conn,
        "ldap_login_only_user_limit",
        PASSWORD,
    )
    .await;

    assert!(
        matches!(
            login_result,
            Err(LdapError::LicenseUserLimitReached(count, limit))
                if count == user_limit && limit == user_limit
        ),
        "Expected LDAP login to fail with license limit reached, got: {login_result:?}"
    );

    let skipped_user = User::find_by_username(&pool, "ldap_login_only_user_limit")
        .await
        .unwrap();
    assert!(skipped_user.is_none());
}

#[sqlx::test]
async fn test_get_empty_user_path(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    let user = make_test_user("testuser", None, None);
    let user = user.save(&pool).await.unwrap();

    let mut users = get_users_without_ldap_path(&pool).await.unwrap();
    let user_found = users.pop().unwrap();
    assert_eq!(user_found.username, user.username);
}

#[test]
fn test_dn_match_key_reconciles_escape_spellings() {
    let config = LDAPConfig {
        ldap_username_attr: "uid".to_owned(),
        ldap_user_rdn_attr: Some("cn".to_owned()),
        ..LDAPConfig::default()
    };
    let path = "OU=Members,DC=example,DC=com";
    let user = make_test_user(
        "jdoe",
        Some("Doe, John - jdoe".to_owned()),
        Some(path.to_owned()),
    );

    let member_dn = format!(r"CN=Doe\, John - jdoe,{path}");
    let rebuilt = config.user_dn(&user);
    assert_ne!(Dn::from(member_dn.as_str()), rebuilt);
    assert_eq!(config.dn_match_key(&member_dn), rebuilt);

    // Either spelling a server may choose lands on one key.
    let hexpair_dn = format!(r"CN=Doe\2c John - jdoe,{path}");
    assert_eq!(
        config.dn_match_key(&hexpair_dn),
        config.dn_match_key(&member_dn)
    );

    assert_eq!(config.dn_match_key("value"), Dn::from("value"));
}

#[test]
fn test_extract_dn_value() {
    assert_eq!(
        extract_rdn_value("cn=testuser,dc=example,dc=com"),
        Some("testuser".to_owned())
    );
    assert_eq!(
        extract_rdn_value("cn=Test User,dc=example,dc=com"),
        Some("Test User".to_owned())
    );
    assert_eq!(
        extract_rdn_value("cn=user.name+123,dc=example,dc=com"),
        Some("user.name+123".to_owned())
    );
    assert_eq!(extract_rdn_value("invalid-dn"), None);
    assert_eq!(extract_rdn_value("cn=onlyvalue"), None);
    assert_eq!(
        extract_rdn_value("cn=,dc=example,dc=com"),
        Some(String::new())
    );
    assert_eq!(extract_rdn_value(""), None);
}

#[test]
fn test_from_searchentry() {
    // all attributes
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);
        attrs.insert("mobile".to_owned(), vec!["1234567890".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let user =
            user_from_searchentry(&entry, "user1", Some("password123"), &LDAPConfig::default())
                .unwrap();

        assert_eq!(user.username, "user1");
        assert_eq!(user.last_name, "lastname1");
        assert_eq!(user.first_name, "firstname1");
        assert_eq!(user.email, "user1@example.com");
        assert_eq!(user.phone, Some("1234567890".to_owned()));
        assert!(user.from_ldap);
    }

    // without mobile
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let user = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default()).unwrap();

        assert_eq!(user.username, "user1");
        assert_eq!(user.last_name, "lastname1");
        assert_eq!(user.first_name, "firstname1");
        assert_eq!(user.email, "user1@example.com");
        assert_eq!(user.phone, None);
        assert!(user.from_ldap);
    }

    // missing givenName attribute
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let result = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default());
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            LdapError::MissingAttribute(attr) if attr == "givenName"
        ));
    }

    // missing sn attribute
    {
        let mut attrs = HashMap::new();
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let result = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default());
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            LdapError::MissingAttribute(attr) if attr == "sn"
        ));
    }

    // missing mail attribute
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let result = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default());
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            LdapError::MissingAttribute(attr) if attr == "mail"
        ));
    }

    // empty attribute values
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), Vec::new());
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let result = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default());
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            LdapError::MissingAttribute(attr) if attr == "sn"
        ));
    }

    // invalid DN
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        // No comma, invalid DN
        let entry = LdapEntry::new("cn=user1".into(), attrs);

        let result = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default());
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            LdapError::InvalidDN(dn) if dn == "cn=user1"
        ));

        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        // No equals sign in RDN
        let entry = LdapEntry::new("user1,dc=example,dc=com".into(), attrs);

        let result = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default());
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            LdapError::InvalidDN(dn) if dn == "user1,dc=example,dc=com"
        ));
    }

    // escaped RDN value
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new(
            r"cn=Doe\, John,ou=users,dc=example,dc=com".into(),
            attrs.clone(),
        );
        let user = user_from_searchentry(&entry, "jdoe", None, &LDAPConfig::default()).unwrap();
        assert_eq!(user.ldap_rdn.as_deref(), Some("Doe, John"));
        assert_eq!(
            user.ldap_user_path.as_deref(),
            Some("ou=users,dc=example,dc=com")
        );

        let entry = LdapEntry::new(r"cn=bad\ff,dc=example,dc=com".into(), attrs);
        assert!(matches!(
            user_from_searchentry(&entry, "jdoe", None, &LDAPConfig::default()),
            Err(LdapError::InvalidDN(_))
        ));
    }

    // invalid username
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        // Test with invalid username (contains special characters)
        let result = user_from_searchentry(&entry, "user@#$%", None, &LDAPConfig::default());
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            LdapError::InvalidUsername(username) if username == "user@#$%"
        ));
    }

    // complex DN
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);
        attrs.insert("mobile".to_owned(), vec!["1234567890".to_owned()]);

        let entry = LdapEntry::new(
            "uid=user1,ou=People,ou=Department,dc=example,dc=com".into(),
            attrs,
        );

        let user =
            user_from_searchentry(&entry, "user1", Some("password123"), &LDAPConfig::default())
                .unwrap();

        assert_eq!(user.username, "user1");
        assert_eq!(user.last_name, "lastname1");
        assert_eq!(user.first_name, "firstname1");
        assert_eq!(user.email, "user1@example.com");
        assert_eq!(user.phone, Some("1234567890".to_owned()));
        assert!(user.from_ldap);
        assert_eq!(user.ldap_rdn, Some("user1".to_owned()));
        assert_eq!(
            user.ldap_user_path,
            Some("ou=People,ou=Department,dc=example,dc=com".to_owned())
        );
    }

    // with password
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let user =
            user_from_searchentry(&entry, "user1", Some("mypassword"), &LDAPConfig::default())
                .unwrap();

        assert_eq!(user.username, "user1");
        assert!(user.password_hash.is_some());
        assert!(user.from_ldap);
    }

    // multiple attribute values
    {
        let mut attrs = HashMap::new();
        attrs.insert(
            "sn".to_owned(),
            vec!["lastname1".to_owned(), "lastname2".to_owned()],
        );
        attrs.insert(
            "givenName".to_owned(),
            vec!["firstname1".to_owned(), "firstname2".to_owned()],
        );
        attrs.insert(
            "mail".to_owned(),
            vec!["user1@example.com".to_owned(), "user1@other.com".to_owned()],
        );
        attrs.insert(
            "mobile".to_owned(),
            vec!["1234567890".to_owned(), "0987654321".to_owned()],
        );

        let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

        let user = user_from_searchentry(&entry, "user1", None, &LDAPConfig::default()).unwrap();

        // Should use the first value when multiple values are present
        assert_eq!(user.last_name, "lastname1");
        assert_eq!(user.first_name, "firstname1");
        assert_eq!(user.email, "user1@example.com");
        assert_eq!(user.phone, Some("1234567890".to_owned()));
        assert!(user.from_ldap);
    }

    // fields properly set
    {
        let mut attrs = HashMap::new();
        attrs.insert("sn".to_owned(), vec!["lastname1".to_owned()]);
        attrs.insert("givenName".to_owned(), vec!["firstname1".to_owned()]);
        attrs.insert("mail".to_owned(), vec!["user1@example.com".to_owned()]);

        let entry = LdapEntry::new("cn=testuser,ou=users,dc=example,dc=com".into(), attrs);

        let user = user_from_searchentry(&entry, "testuser", None, &LDAPConfig::default()).unwrap();

        // Verify LDAP-specific fields are properly set
        assert!(user.from_ldap);
        assert_eq!(user.ldap_rdn, Some("testuser".to_owned()));
        assert_eq!(
            user.ldap_user_path,
            Some("ou=users,dc=example,dc=com".to_owned())
        );
    }
}

#[test]
fn test_as_ldap_attrs() {
    let user = User::new(
        "testuser".to_owned(),
        Some("password123"),
        "Smith".to_owned(),
        "John".to_owned(),
        "john.smith@example.com".to_owned(),
        Some("5551234".to_owned()),
    );

    // Basic test with InetOrgPerson
    let attrs = user_as_ldap_attrs(
        &user,
        "{SSHA}hashedpw",
        "NT_HASH",
        hashset![UserObjectClass::InetOrgPerson.name()],
        false,
        "uid",
        "cn",
    );

    assert!(attrs.contains(&("cn", hashset!["testuser"])));
    assert!(attrs.contains(&("sn", hashset!["Smith"])));
    assert!(attrs.contains(&("givenName", hashset!["John"])));
    assert!(attrs.contains(&("mail", hashset!["john.smith@example.com"])));
    assert!(attrs.contains(&("mobile", hashset!["5551234"])));
    assert!(attrs.contains(&("objectClass", hashset!["inetOrgPerson"])));

    // Test with ActiveDirectory
    let attrs = user_as_ldap_attrs(
        &user,
        "{SSHA}hashedpw",
        "NT_HASH",
        hashset![UserObjectClass::User.name()],
        true,
        "uid",
        "cn",
    );

    assert!(attrs.contains(&("sAMAccountName", hashset!["testuser"])));

    // Test with SimpleSecurityObject and SambaSamAccount
    let attrs = user_as_ldap_attrs(
        &user,
        "{SSHA}hashedpw",
        "NT_HASH",
        hashset![
            UserObjectClass::SimpleSecurityObject.name(),
            UserObjectClass::SambaSamAccount.name()
        ],
        false,
        "uid",
        "uid",
    );

    assert!(attrs.contains(&("userPassword", hashset!["{SSHA}hashedpw"])));
    assert!(attrs.contains(&("sambaSID", hashset!["0"])));
    assert!(attrs.contains(&("sambaNTPassword", hashset!["NT_HASH"])));

    // Test with custom RDN attribute
    let attrs = user_as_ldap_attrs(
        &user,
        "{SSHA}hashedpw",
        "NT_HASH",
        hashset![UserObjectClass::User.name()],
        false,
        "uid",
        "customRDN",
    );

    assert!(attrs.contains(&("customRDN", hashset![user.ldap_rdn_value()])));
    assert!(attrs.contains(&("uid", hashset!["testuser"])));

    // Test with empty phone
    let user_no_phone = User::new(
        "testuser".to_owned(),
        Some("password123"),
        "Smith".to_owned(),
        "John".to_owned(),
        "john.smith@example.com".to_owned(),
        Some(String::new()),
    );

    let attrs = user_as_ldap_attrs(
        &user_no_phone,
        "{SSHA}hashedpw",
        "NT_HASH",
        hashset![UserObjectClass::InetOrgPerson.name()],
        false,
        "uid",
        "cn",
    );

    assert!(
        !attrs
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("mobile"))
    );
}

#[test]
fn test_as_ldap_mod_inetorgperson() {
    let user = User::new(
        "testuser".to_owned(),
        Some("password123"),
        "Smith".to_owned(),
        "John".to_owned(),
        "john.smith@example.com".to_owned(),
        Some("5551234".to_owned()),
    );

    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("cn".to_owned()),
        ldap_username_attr: "uid".to_owned(),
        ..Default::default()
    };

    let mods = user_as_ldap_mod(&user, &config);
    assert!(mods.contains(&Mod::Replace("sn".to_owned(), hashset!["Smith".to_owned()],)));
    assert!(mods.contains(&Mod::Replace(
        "givenName".to_owned(),
        hashset!["John".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "mail".to_owned(),
        hashset!["john.smith@example.com".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "mobile".to_owned(),
        hashset!["5551234".to_owned()],
    )));
}

#[test]
fn test_as_ldap_mod_with_empty_phone() {
    let user = User::new(
        "testuser".to_owned(),
        Some("password123"),
        "Smith".to_owned(),
        "John".to_owned(),
        "john.smith@example.com".to_owned(),
        Some(String::new()),
    );

    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("cn".to_owned()),
        ldap_username_attr: "uid".to_owned(),
        ..Default::default()
    };

    let mods = user_as_ldap_mod(&user, &config);

    assert!(mods.contains(&Mod::Replace("sn".to_owned(), hashset!["Smith".to_owned()],)));
    assert!(mods.contains(&Mod::Replace(
        "givenName".to_owned(),
        hashset!["John".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "mail".to_owned(),
        hashset!["john.smith@example.com".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace("mobile".to_owned(), HashSet::new(),)));
}

#[test]
fn test_as_ldap_mod_with_active_directory() {
    let user = User::new(
        "testuser".to_owned(),
        Some("password123"),
        "Smith".to_owned(),
        "John".to_owned(),
        "john.smith@example.com".to_owned(),
        Some("5551234".to_owned()),
    );

    let config = LDAPConfig {
        ldap_user_obj_class: "user".to_owned(),
        ldap_user_rdn_attr: Some("cn".to_owned()),
        ldap_username_attr: "sAMAccountName".to_owned(),
        ldap_uses_ad: true,
        ..Default::default()
    };

    let mods = user_as_ldap_mod(&user, &config);

    assert!(mods.contains(&Mod::Replace("sn".to_owned(), hashset!["Smith".to_owned()],)));
    assert!(mods.contains(&Mod::Replace(
        "givenName".to_owned(),
        hashset!["John".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "mail".to_owned(),
        hashset!["john.smith@example.com".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "sAMAccountName".to_owned(),
        hashset!["testuser".to_owned()],
    )));
}

#[test]
fn test_as_ldap_mod_with_custom_rdn() {
    let user = User::new(
        "testuser".to_owned(),
        Some("password123"),
        "Smith".to_owned(),
        "John".to_owned(),
        "john.smith@example.com".to_owned(),
        Some("5551234".to_owned()),
    );

    let config = LDAPConfig {
        ldap_user_rdn_attr: Some("customRDN".to_owned()),
        ldap_username_attr: "uid".to_owned(),
        ldap_uses_ad: true,
        ..Default::default()
    };

    let mods = user_as_ldap_mod(&user, &config);

    assert!(mods.contains(&Mod::Replace("sn".to_owned(), hashset!["Smith".to_owned()],)));
    assert!(mods.contains(&Mod::Replace(
        "givenName".to_owned(),
        hashset!["John".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "mail".to_owned(),
        hashset!["john.smith@example.com".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "cn".to_owned(),
        hashset!["testuser".to_owned()],
    )));
    assert!(mods.contains(&Mod::Replace(
        "sAMAccountName".to_owned(),
        hashset!["testuser".to_owned()],
    )));
}

#[test]
fn test_extract_dn_path_various_cases() {
    assert_eq!(
        extract_dn_path("cn=testuser,dc=example,dc=com"),
        Some("dc=example,dc=com".to_owned())
    );
    assert_eq!(
        extract_dn_path("uid=abc,ou=users,dc=example,dc=org"),
        Some("ou=users,dc=example,dc=org".to_owned())
    );
    assert_eq!(
        extract_dn_path("cn=Test User,dc=example,dc=com"),
        Some("dc=example,dc=com".to_owned())
    );
    assert_eq!(
        extract_dn_path("cn=user.name+123,ou=group,dc=example,dc=com"),
        Some("ou=group,dc=example,dc=com".to_owned())
    );

    assert_eq!(extract_dn_path("invalid-dn"), None);
    assert_eq!(extract_dn_path("value"), None);

    assert_eq!(extract_dn_path(""), None);

    assert_eq!(extract_dn_path("cn=abc,"), Some(String::new()));

    assert_eq!(
        extract_dn_path("uid=cde,ou=users,ou=staff,dc=example,dc=org"),
        Some("ou=users,ou=staff,dc=example,dc=org".to_owned())
    );

    assert_eq!(extract_dn_path("cn=abc"), None);

    assert_eq!(extract_dn_path("cn=abc"), None);

    assert_eq!(
        extract_dn_path("cn=,dc=example,dc=com"),
        Some("dc=example,dc=com".to_owned())
    );

    assert_eq!(
        extract_dn_path("cn=abc=cde,dc=example,dc=com"),
        Some("dc=example,dc=com".to_owned())
    );

    assert_eq!(
        extract_dn_path(" cn=abc ,dc=example,dc=com "),
        Some("dc=example,dc=com ".to_owned())
    );

    assert_eq!(
        extract_dn_path(r"cn=Doe\, John,ou=users,dc=example,dc=com"),
        Some("ou=users,dc=example,dc=com".to_owned())
    );
    assert_eq!(
        extract_dn_path(r"cn=Doe\2c John,ou=users,dc=example,dc=com"),
        Some("ou=users,dc=example,dc=com".to_owned())
    );
    // An escaped backslash does not protect the comma after it.
    assert_eq!(
        extract_dn_path(r"cn=a\\,dc=example,dc=com"),
        Some("dc=example,dc=com".to_owned())
    );
    assert_eq!(extract_dn_path(r"cn=Doe\,John"), None);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_with_empty_sync_groups(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = Some("hash".to_owned());
    let user = user.save(&pool).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_with_inactive_user(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = false;
    user.password_hash = Some("hash".to_owned());
    let user = user.save(&pool).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(!result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_with_unenrolled_user(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = None;
    user.openid_sub = None;
    user.from_ldap = false;
    let user = user.save(&pool).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(!result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_with_sync_groups_user_in_group(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = Some("hash".to_owned());
    let user = user.save(&pool).await.unwrap();

    let group = Group::new("ldap_sync_group").save(&pool).await.unwrap();
    user.add_to_group(&pool, &group).await.unwrap();

    let mut settings = Settings::get_current_settings();
    settings.ldap_sync_groups = vec!["ldap_sync_group".to_owned()];
    update_current_settings(&pool, settings).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_with_sync_groups_user_not_in_group(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = Some("hash".to_owned());
    let user = user.save(&pool).await.unwrap();

    let _group = Group::new("ldap_sync_group").save(&pool).await.unwrap();
    let other_group = Group::new("other_group").save(&pool).await.unwrap();
    user.add_to_group(&pool, &other_group).await.unwrap();

    let mut settings = Settings::get_current_settings();
    settings.ldap_sync_groups = vec!["ldap_sync_group".to_owned()];
    update_current_settings(&pool, settings).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(!result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_with_multiple_sync_groups(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = Some("hash".to_owned());
    let user = user.save(&pool).await.unwrap();

    let _group1 = Group::new("group1").save(&pool).await.unwrap();
    let group2 = Group::new("group2").save(&pool).await.unwrap();
    let _group3 = Group::new("group3").save(&pool).await.unwrap();

    user.add_to_group(&pool, &group2).await.unwrap();

    let mut settings = Settings::get_current_settings();
    settings.ldap_sync_groups = vec![
        "group1".to_owned(),
        "group2".to_owned(),
        "group3".to_owned(),
    ];
    update_current_settings(&pool, settings).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_enrolled_via_openid(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = None;
    user.openid_sub = Some("openid_sub".to_owned());
    user.from_ldap = false;
    let user = user.save(&pool).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_enrolled_via_ldap(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = None;
    user.openid_sub = None;
    user.from_ldap = true;
    let user = user.save(&pool).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(result);
}

/// LDAP can create users that are enrollment-pending by default. They already exist in the directory,
/// so they must stay in scope for synchronization even before they finish enrolling.
#[sqlx::test]
async fn test_ldap_sync_allowed_ldap_pending_enrollment(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = None;
    user.openid_sub = None;
    user.from_ldap = true;
    user.enrollment_pending = true;
    let user = user.save(&pool).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(result);
}

#[sqlx::test]
async fn test_ldap_sync_allowed_ldap_remote_enrollment_not_invited(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    update_current_settings(&pool, settings).await.unwrap();

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = None;
    user.openid_sub = None;
    user.from_ldap = true;
    user.enrollment_pending = false;
    user.ldap_remote_enrollment_completed = false;
    let user = user.save(&pool).await.unwrap();

    assert!(!user.is_enrolled());
    assert!(ldap_sync_allowed_for_user(&user, &pool).await.unwrap());
}

/// A non-LDAP user with pending enrollment is not yet a real account and must stay out of sync.
#[sqlx::test]
async fn test_ldap_sync_disallowed_non_ldap_pending_enrollment(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = true;
    user.password_hash = None;
    user.openid_sub = None;
    user.from_ldap = false;
    user.enrollment_pending = true;
    let user = user.save(&pool).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(!result);
}

#[sqlx::test]
async fn test_sync_matches_imported_user_with_escaped_dn(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    ldap_conn.config.ldap_username_attr = "uid".to_owned();
    ldap_conn.config.ldap_user_rdn_attr = Some("cn".to_owned());
    let mut ldap_users = [
        (
            make_test_user(
                "escaped_dn_user",
                Some("Doe, John".to_owned()),
                Some(r"ou=example\,something,dc=com".to_owned()),
            ),
            r"cn=Doe\, John,ou=example\,something,dc=com",
        ),
        (
            make_test_user(
                "hex_dn_user",
                Some("Smith, Jane".to_owned()),
                Some(r"ou=example\2Csomething,dc=com".to_owned()),
            ),
            r"cn=Smith\2C Jane,ou=example\2Csomething,dc=com",
        ),
    ];
    for (ldap_user, directory_dn) in &ldap_users {
        ldap_conn
            .test_client_mut()
            .add_test_user_with_dn(ldap_user, directory_dn);
        assert!(
            User::find_by_username(&pool, &ldap_user.username)
                .await
                .unwrap()
                .is_none()
        );
    }

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let mut imported_users = Vec::new();
    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert_eq!(events.len(), ldap_users.len());
    for (ldap_user, _) in &ldap_users {
        let imported = User::find_by_username(&pool, &ldap_user.username)
            .await
            .unwrap()
            .expect("LDAP user should be imported into Defguard");
        assert!(imported.from_ldap);
        assert_eq!(imported.ldap_rdn, ldap_user.ldap_rdn);
        assert_eq!(imported.ldap_user_path, ldap_user.ldap_user_path);
        assert!(events.iter().any(|event| matches!(
            event,
            LdapSyncEventType::UserCreated { user } if user.id == imported.id
        )));
        imported_users.push(imported);
    }

    for (ldap_user, directory_dn) in &mut ldap_users {
        ldap_user.first_name = format!("Updated {}", ldap_user.username);
        ldap_conn
            .test_client_mut()
            .add_test_user_with_dn(ldap_user, directory_dn);
    }
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert_eq!(events.len(), ldap_users.len());
    for ((ldap_user, _), imported) in ldap_users.iter().zip(&imported_users) {
        let synced = User::find_by_username(&pool, &ldap_user.username)
            .await
            .unwrap()
            .expect("Imported user should still exist after syncing again");
        assert_eq!(synced.id, imported.id);
        assert_eq!(synced.first_name, ldap_user.first_name);
        assert_eq!(synced.ldap_rdn, imported.ldap_rdn);
        assert_eq!(synced.ldap_user_path, imported.ldap_user_path);
        assert!(events.iter().any(|event| matches!(
            event,
            LdapSyncEventType::UserModified { before, after }
                if before.id == imported.id && after.id == imported.id
        )));
    }
    assert_eq!(ldap_conn.test_client.get_events(), []);
}

#[sqlx::test]
async fn test_sync_matches_migrated_user_with_escaped_dn(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut cases = [
        (
            make_test_user(
                "migrated_dn_user",
                Some("Doe, John".to_owned()),
                Some(r"ou=example\,something,dc=com".to_owned()),
            ),
            r"Doe\",
            r" John,ou=example\,something,dc=com",
            r"cn=Doe\, John,ou=example\,something,dc=com",
        ),
        (
            make_test_user(
                "migrated_hex_dn_user",
                Some("Smith, Jane".to_owned()),
                Some(r"ou=example\2Csomething,dc=com".to_owned()),
            ),
            r"Smith\2C Jane",
            r"ou=example\2Csomething,dc=com",
            r"cn=Smith\2C Jane,ou=example\2Csomething,dc=com",
        ),
    ];
    let mut legacy_ids = Vec::new();
    for (ldap_user, legacy_rdn, legacy_path, _) in &cases {
        let mut legacy_user = ldap_user.clone();
        legacy_user.ldap_rdn = Some((*legacy_rdn).to_owned());
        legacy_user.ldap_user_path = Some((*legacy_path).to_owned());
        legacy_user.from_ldap = true;
        legacy_ids.push(legacy_user.save(&pool).await.unwrap().id);
    }

    let counts = repair(&pool).await.unwrap();
    assert_eq!((counts.found, counts.migrated), (2, 2));

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    ldap_conn.config.ldap_username_attr = "uid".to_owned();
    ldap_conn.config.ldap_user_rdn_attr = Some("cn".to_owned());
    for ((ldap_user, _, _, directory_dn), id) in cases.iter_mut().zip(&legacy_ids) {
        let migrated = User::find_by_id(&pool, *id).await.unwrap().unwrap();
        assert_eq!(migrated.ldap_rdn, ldap_user.ldap_rdn);
        assert_eq!(migrated.ldap_user_path, ldap_user.ldap_user_path);
        ldap_user.first_name = format!("Updated {}", ldap_user.username);
        ldap_conn
            .test_client_mut()
            .add_test_user_with_dn(ldap_user, directory_dn);
    }
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert_eq!(events.len(), cases.len());
    for ((ldap_user, _, _, _), id) in cases.iter().zip(&legacy_ids) {
        let synced = User::find_by_username(&pool, &ldap_user.username)
            .await
            .unwrap()
            .expect("Migrated user should still exist after syncing");
        assert_eq!(synced.id, *id);
        assert_eq!(synced.first_name, ldap_user.first_name);
        assert_eq!(synced.ldap_rdn, ldap_user.ldap_rdn);
        assert_eq!(synced.ldap_user_path, ldap_user.ldap_user_path);
        assert!(events.iter().any(|event| matches!(
            event,
            LdapSyncEventType::UserModified { before, after }
                if before.id == *id && after.id == *id
        )));
    }
    assert_eq!(ldap_conn.test_client.get_events(), []);
}

#[sqlx::test]
async fn test_sync_keeps_uninvited_pending_ldap_user_in_scope(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = false;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();
    let mut ldap_user = make_test_user("pending_sync_changes", None, None);
    ldap_user.ldap_rdn = Some(ldap_user.username.clone());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let imported = User::find_by_username(&pool, &ldap_user.username)
        .await
        .unwrap()
        .expect("LDAP user should be imported into Defguard");
    assert!(imported.from_ldap);
    assert!(!imported.enrollment_pending);
    assert!(!imported.is_enrolled());

    let mut changed_ldap_user = imported.clone().as_noid();
    changed_ldap_user.email = "updated-pending@example.com".to_owned();
    let group = Group::new("pending-sync-group");
    ldap_conn
        .test_client_mut()
        .add_test_user(&changed_ldap_user, &config);
    ldap_conn.test_client_mut().add_test_group(&group, &config);
    ldap_conn
        .test_client_mut()
        .add_test_membership(&group, &changed_ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let synced = User::find_by_id(&pool, imported.id).await.unwrap().unwrap();
    assert_eq!(synced.email, "updated-pending@example.com");
    assert!(
        synced
            .member_of_names(&pool)
            .await
            .unwrap()
            .contains(&group.name)
    );
}

#[sqlx::test]
async fn test_defguard_authoritative_full_sync_keeps_uninvited_pending_user_in_ldap(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = false;
    settings.ldap_is_authoritative = false;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();
    let mut ldap_user = make_test_user("pending_sync_defguard_authority", None, None);
    ldap_user.ldap_rdn = Some(ldap_user.username.clone());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let imported = User::find_by_username(&pool, &ldap_user.username)
        .await
        .unwrap()
        .expect("LDAP user should be imported into Defguard");
    assert!(!imported.enrollment_pending);
    assert!(!imported.is_enrolled());

    ldap_conn.test_client_mut().clear_events();
    ldap_conn.sync(&pool, true, &wg_tx, &ldap_tx).await.unwrap();

    let user_dn = config.user_dn(&imported);
    assert!(
        !ldap_conn
            .test_client
            .get_events()
            .iter()
            .any(|event| matches!(event, LdapEvent::ObjectDeleted { dn } if dn == &user_dn)),
        "Defguard-authoritative full sync must not delete the pending LDAP user"
    );
    assert!(ldap_conn.user_exists(&imported).await.unwrap());
}

#[sqlx::test]
async fn test_ldap_authoritative_full_sync_deletes_uninvited_pending_user_removed_from_ldap(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = false;
    settings.ldap_is_authoritative = true;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();
    let mut ldap_user = make_test_user("pending_sync_ldap_authority", None, None);
    ldap_user.ldap_rdn = Some(ldap_user.username.clone());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".to_owned());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let imported = User::find_by_username(&pool, &ldap_user.username)
        .await
        .unwrap()
        .expect("LDAP user should be imported into Defguard");
    assert!(!imported.enrollment_pending);
    assert!(!imported.is_enrolled());

    ldap_conn
        .test_client_mut()
        .remove_test_user(&imported.clone().as_noid(), &config);
    ldap_conn.sync(&pool, true, &wg_tx, &ldap_tx).await.unwrap();

    assert!(
        User::find_by_username(&pool, &ldap_user.username)
            .await
            .unwrap()
            .is_none(),
        "LDAP-authoritative full sync should remove a pending user deleted from LDAP"
    );
}

#[sqlx::test]
async fn test_ldap_sync_allowed_all_conditions_false(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut user = make_test_user("testuser", None, None);
    user.is_active = false;
    user.password_hash = None;
    user.openid_sub = None;
    user.from_ldap = false;
    let user = user.save(&pool).await.unwrap();

    let _group = Group::new("ldap_sync_group").save(&pool).await.unwrap();

    let mut settings = Settings::get_current_settings();
    settings.ldap_sync_groups = vec!["ldap_sync_group".to_owned()];
    update_current_settings(&pool, settings).await.unwrap();

    let result = ldap_sync_allowed_for_user(&user, &pool).await.unwrap();
    assert!(!result);
}

/// When both `ldap_remote_enrollment_enabled` and `ldap_remote_enrollment_send_invite` are
/// disabled (the default), syncing new LDAP users must NOT create any enrollment tokens and
/// must NOT send any invite email - even though a working SMTP server is available.
#[sqlx::test]
async fn test_sync_does_not_send_invite_when_flags_disabled(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;

    // Working SMTP is available, so the disabled flags are the only reason no invite is sent.
    let smtp = configure_working_smtp(&pool).await;

    // Create an admin so find_admins() would have something to return - we want to prove
    // the early-return on the flag guard, not the no-admin guard.
    make_test_admin(&pool, "sync_admin_nodisabled").await;

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_user = make_test_user("sync_invite_disabled_user", None, None);
    ldap_user.ldap_rdn = Some("sync_invite_disabled_user".into());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".into());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    // User must be saved to Defguard.
    let saved = User::find_by_username(&pool, "sync_invite_disabled_user")
        .await
        .unwrap();
    assert!(saved.is_some(), "User should have been synced to Defguard");

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::UserCreated { user }
            if user.username == "sync_invite_disabled_user"
    )));

    // No enrollment token should have been created.
    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert!(
        tokens.is_empty(),
        "Expected no enrollment token when invite flags are disabled, got {tokens:?}"
    );

    // No invite email should have been sent. The invite mail is spawned only after the
    // token is created, so with no token no mail is ever dispatched to the mock server.
    assert_eq!(
        smtp.message_count(),
        0,
        "Expected no invite email when invite flags are disabled, got {:?}",
        smtp.messages()
    );
}

/// When only `ldap_remote_enrollment_enabled` is on but `ldap_remote_enrollment_send_invite`
/// is off, syncing new LDAP users must NOT create enrollment tokens.
#[sqlx::test]
async fn test_sync_invite_skipped_when_send_invite_flag_disabled(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = false;
    update_current_settings(&pool, settings).await.unwrap();

    // Point SMTP at a working mock so the disabled send-invite flag is the only reason
    // no invite is sent.
    let smtp = configure_working_smtp(&pool).await;

    make_test_admin(&pool, "sync_admin_sendoff").await;

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_user = make_test_user("sync_invite_sendoff_user", None, None);
    ldap_user.ldap_rdn = Some("sync_invite_sendoff_user".into());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".into());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let saved = User::find_by_username(&pool, "sync_invite_sendoff_user")
        .await
        .unwrap();
    assert!(saved.is_some(), "User should have been synced to Defguard");

    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert!(
        tokens.is_empty(),
        "Expected no enrollment token when send_invite flag is disabled, got {tokens:?}"
    );

    assert_eq!(
        smtp.message_count(),
        0,
        "Expected no invite email when send_invite flag is disabled, got {:?}",
        smtp.messages()
    );
}

/// Regression test for <https://github.com/DefGuard/defguard/issues/3394>.
///
/// When `ldap_remote_enrollment_send_invite` is left on but its parent
/// `ldap_remote_enrollment_enabled` toggle is off, syncing new LDAP users must NOT create
/// enrollment tokens and must NOT send an invite email. Everything else needed to send an
/// invite (a working SMTP server, LDAP, proxy URL and an admin) is configured, so the disabled
/// parent toggle is the only reason no invite is sent.
#[sqlx::test]
async fn test_sync_invite_skipped_when_remote_enrollment_disabled(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = false;
    settings.ldap_remote_enrollment_send_invite = true;
    settings.public_proxy_url = PROXY_URL.into();
    update_current_settings(&pool, settings).await.unwrap();

    // Point SMTP at a working mock so the disabled parent toggle is the only reason
    // no invite is sent.
    let smtp = configure_working_smtp(&pool).await;

    make_test_admin(&pool, "sync_admin_enrollmentoff").await;

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_user = make_test_user("sync_invite_enrollmentoff_user", None, None);
    ldap_user.ldap_rdn = Some("sync_invite_enrollmentoff_user".into());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".into());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let saved = User::find_by_username(&pool, "sync_invite_enrollmentoff_user")
        .await
        .unwrap();
    assert!(saved.is_some(), "User should have been synced to Defguard");

    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert!(
        tokens.is_empty(),
        "Expected no enrollment token when remote enrollment is disabled, got {tokens:?}"
    );

    assert_eq!(
        smtp.message_count(),
        0,
        "Expected no invite email when remote enrollment is disabled, got {:?}",
        smtp.messages()
    );
}

/// When both `ldap_remote_enrollment_enabled` and `ldap_remote_enrollment_send_invite` are on,
/// syncing a new LDAP user must create an enrollment token, set `enrollment_pending = true`,
/// and actually deliver an invite email to the user carrying the tokenized proxy link.
#[sqlx::test]
async fn test_sync_sends_invite_when_flags_enabled(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = true;
    // Provide a valid proxy URL so proxy_public_url() succeeds.
    settings.public_proxy_url = PROXY_URL.into();
    update_current_settings(&pool, settings).await.unwrap();

    // Point SMTP at a working mock so the invite email is actually delivered and captured.
    let smtp = configure_working_smtp(&pool).await;

    make_test_admin(&pool, "sync_admin_invite").await;

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_user = make_test_user("sync_invite_user", None, None);
    ldap_user.ldap_rdn = Some("sync_invite_user".into());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".into());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let saved = User::find_by_username(&pool, "sync_invite_user")
        .await
        .unwrap()
        .expect("User should have been synced to Defguard");

    assert!(
        saved.enrollment_pending,
        "enrollment_pending should be true after invite is sent"
    );

    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert_eq!(
        tokens.len(),
        1,
        "Expected exactly one enrollment token, got {tokens:?}"
    );
    assert_eq!(
        tokens[0].user_id, saved.id,
        "Token should belong to the synced user"
    );

    // The invite email (sent fire-and-forget) is delivered to the synced user and carries a
    // tokenized enrollment link pointing at the configured proxy.
    let mail = smtp
        .wait_for(|m| m.sent_to("sync_invite_user@example.com"))
        .await;
    assert!(
        mail.body_contains(&tokens[0].id),
        "invite email should contain the enrollment token"
    );
    assert!(
        mail.body_contains("proxy.example.com"),
        "invite link should point at the configured proxy URL"
    );

    // Second sync: user already exists in Defguard - must NOT create a second token.
    // An invite email is only ever dispatched together with a new enrollment token, so an
    // unchanged token count is the deterministic guard that no second invite was sent. (A
    // direct message_count() check here would be racy: mail is spawned fire-and-forget, so a
    // wrongly-sent second mail might not have reached the mock by the time we read the count.)
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert_eq!(
        tokens.len(),
        1,
        "Expected still exactly one enrollment token after second sync, got {tokens:?}"
    );
}

/// When both invite flags are on but there are no active admins in Defguard, the sync must
/// succeed and the user must be saved - the invite is silently skipped with a logged error.
#[sqlx::test]
async fn test_sync_invite_skipped_when_no_admin_exists(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = true;
    settings.public_proxy_url = PROXY_URL.into();
    update_current_settings(&pool, settings).await.unwrap();

    // Deliberately do NOT create any admin user.

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_user = make_test_user("sync_invite_noadmin_user", None, None);
    ldap_user.ldap_rdn = Some("sync_invite_noadmin_user".into());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".into());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    // Sync must succeed even with no admins.
    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    // User must still be created.
    let saved = User::find_by_username(&pool, "sync_invite_noadmin_user")
        .await
        .unwrap();
    assert!(
        saved.is_some(),
        "User should have been synced to Defguard even when invite was skipped"
    );

    // No token should have been created.
    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert!(
        tokens.is_empty(),
        "Expected no enrollment token when no admin exists, got {tokens:?}"
    );
}

/// When both invite flags are on and a user logs in through LDAP for the first time (not yet
/// in Defguard), an enrollment token must be created, `enrollment_pending` set to `true`, and
/// an invite email actually delivered to the user carrying the tokenized proxy link.
#[sqlx::test]
async fn test_ldap_login_sends_invite_when_flags_enabled(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = true;
    settings.public_proxy_url = PROXY_URL.into();
    update_current_settings(&pool, settings).await.unwrap();

    // Point SMTP at a working mock so the invite email is actually delivered and captured.
    let smtp = configure_working_smtp(&pool).await;

    make_test_admin(&pool, "login_admin_invite").await;

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut ldap_user = make_test_user("login_invite_user", None, None);
    ldap_user.ldap_rdn = Some("login_invite_user".into());
    ldap_user.ldap_user_path = Some("ou=users,dc=example,dc=com".into());
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    let result =
        login_through_ldap_with_connection(&pool, &mut ldap_conn, "login_invite_user", PASSWORD)
            .await;
    assert!(result.is_ok(), "LDAP login should succeed: {result:?}");

    let saved = User::find_by_username(&pool, "login_invite_user")
        .await
        .unwrap()
        .expect("User should have been created in Defguard");

    assert!(
        saved.enrollment_pending,
        "enrollment_pending should be true after login invite"
    );

    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert_eq!(
        tokens.len(),
        1,
        "Expected exactly one enrollment token after first LDAP login, got {tokens:?}"
    );
    assert_eq!(
        tokens[0].user_id, saved.id,
        "Token should belong to the logged-in user"
    );

    // The invite email (sent fire-and-forget) is delivered to the user and carries a
    // tokenized enrollment link pointing at the configured proxy.
    let mail = smtp
        .wait_for(|m| m.sent_to("login_invite_user@example.com"))
        .await;
    assert!(
        mail.body_contains(&tokens[0].id),
        "invite email should contain the enrollment token"
    );
    assert!(
        mail.body_contains("proxy.example.com"),
        "invite link should point at the configured proxy URL"
    );

    // Second login: user now exists in Defguard - must NOT create a second token.
    // As above, the unchanged token count is the deterministic guard that no second invite
    // was sent (mail is dispatched only alongside a new token); an instantaneous
    // message_count() check would be racy against fire-and-forget delivery.
    let result =
        login_through_ldap_with_connection(&pool, &mut ldap_conn, "login_invite_user", PASSWORD)
            .await;
    assert!(
        result.is_ok(),
        "Second LDAP login should succeed: {result:?}"
    );

    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert_eq!(
        tokens.len(),
        1,
        "Expected still exactly one enrollment token after second login, got {tokens:?}"
    );
}

/// When both invite flags are on but the LDAP user already exists in Defguard (returning user),
/// no additional enrollment token must be created and no invite email must be sent - even
/// though a working SMTP server and both flags are configured.
#[sqlx::test]
async fn test_ldap_login_does_not_send_invite_for_existing_user(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let mut settings = Settings::get_current_settings();
    configure_smtp_and_ldap(&mut settings);
    settings.ldap_remote_enrollment_enabled = true;
    settings.ldap_remote_enrollment_send_invite = true;
    settings.public_proxy_url = PROXY_URL.into();
    update_current_settings(&pool, settings).await.unwrap();

    // Point SMTP at a working mock so the returning-user guard is the only reason no invite
    // is sent, not a missing SMTP configuration.
    let smtp = configure_working_smtp(&pool).await;

    make_test_admin(&pool, "login_admin_existing").await;

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    // Pre-create the user in Defguard (simulates a returning user).
    let mut existing = make_test_user("login_existing_user", None, None);
    existing.from_ldap = true;
    existing.ldap_rdn = Some("login_existing_user".into());
    existing.ldap_user_path = Some("ou=users,dc=example,dc=com".into());
    existing.clone().save(&pool).await.unwrap();

    ldap_conn
        .test_client_mut()
        .add_test_user(&existing, &config);

    let result = super::utils::login_through_ldap_with_connection(
        &pool,
        &mut ldap_conn,
        "login_existing_user",
        PASSWORD,
    )
    .await;
    assert!(
        result.is_ok(),
        "LDAP login for existing user should succeed: {result:?}"
    );

    // No enrollment token should be created for a returning user.
    let tokens = Token::fetch_all(&pool).await.unwrap();
    assert!(
        tokens.is_empty(),
        "Expected no enrollment token for a returning LDAP user, got {tokens:?}"
    );

    assert_eq!(
        smtp.message_count(),
        0,
        "Expected no invite email for a returning LDAP user, got {:?}",
        smtp.messages()
    );
}

/// With AD account status sync enabled, an incremental sync (LDAP authority) must mirror the
/// Active Directory disabled/enabled state onto the matching Defguard user, both disabling a
/// user that was disabled in AD and re-enabling one that was re-enabled in AD.
#[sqlx::test]
async fn test_sync_ad_account_status_disable_and_reenable(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, mut ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut settings = Settings::get_current_settings();
    settings.ldap_uses_ad = true;
    settings.ldap_sync_account_status = true;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    ldap_conn.config.ldap_uses_ad = true;
    ldap_conn.config.ldap_sync_account_status = true;
    let config = ldap_conn.config.clone();

    // Active, enrolled Defguard user that also exists in AD.
    let mut user = make_test_user(
        "ad_status_user",
        Some("ad_status_user".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    user.from_ldap = true;
    user.is_active = true;
    let user = user.save(&pool).await.unwrap();

    // Represent the user as disabled in AD (userAccountControl ACCOUNTDISABLE bit set).
    let mut ldap_user = user.clone().as_noid();
    ldap_user.is_active = false;
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let synced = User::find_by_id(&pool, user.id).await.unwrap().unwrap();
    assert!(
        !synced.is_active,
        "User disabled in AD should be disabled in Defguard"
    );

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::UserDisabled { user }
            if user.username == "ad_status_user"
    )));

    // Now the user is re-enabled in AD.
    let mut ldap_user = user.clone().as_noid();
    ldap_user.is_active = true;
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let synced = User::find_by_id(&pool, user.id).await.unwrap().unwrap();
    assert!(
        synced.is_active,
        "User re-enabled in AD should be re-enabled in Defguard"
    );

    let events = drain_ldap_sync_events(&mut ldap_rx);
    assert!(events.iter().any(|event| matches!(
        event,
        LdapSyncEventType::UserEnabled { user }
            if user.username == "ad_status_user"
    )));

    assert_incremental_sync_converges(&mut ldap_conn, &pool, &wg_tx).await;
}

/// Enabling a user in Defguard must push the enabled status to AD instead of letting the
/// subsequent data sync read the still-disabled AD account and revert Defguard back to disabled
/// under LDAP authority. Regression test: previously `update_users_state` only had a branch for the
/// disable transition, so a re-enable was immediately undone and the user stayed disabled.
#[sqlx::test]
async fn test_enable_in_defguard_pushes_status_to_ad(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    // LDAP authority: this is the path where the data sync would otherwise pull the stale AD
    // status back and revert the just-enabled Defguard user.
    let mut settings = Settings::get_current_settings();
    settings.ldap_uses_ad = true;
    settings.ldap_sync_account_status = true;
    settings.ldap_sync_enabled = true;
    settings.ldap_is_authoritative = true;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    ldap_conn.config.ldap_uses_ad = true;
    ldap_conn.config.ldap_sync_account_status = true;
    let config = ldap_conn.config.clone();

    // Active, enrolled Defguard user that also exists in AD.
    let mut user = make_test_user(
        "FirstName",
        Some("FirstName".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    user.from_ldap = true;
    user.is_active = true;
    let mut user = user.save(&pool).await.unwrap();

    // The AD account is still flagged as disabled.
    let mut ldap_user = user.clone().as_noid();
    ldap_user.is_active = false;
    ldap_conn
        .test_client_mut()
        .add_test_user(&ldap_user, &config);

    ldap_conn
        .update_users_state(vec![&mut user], &pool, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let synced = User::find_by_id(&pool, user.id).await.unwrap().unwrap();
    assert!(
        synced.is_active,
        "User enabled in Defguard must not be reverted to disabled by the AD sync"
    );

    let ad_user = ldap_conn.get_user_by_dn(&user).await.unwrap();
    assert!(
        ad_user.is_active,
        "Enabling a user in Defguard must flag the AD account as enabled"
    );

    assert_incremental_sync_converges(&mut ldap_conn, &pool, &wg_tx).await;
}

/// A failing LDAP write during sync must surface as an error so the caller can mark the instance
/// `OutOfSync`; once the LDAP side recovers, the next full sync must succeed and clear the desync.
/// This exercises the damage-control path the whole sync design relies on.
#[sqlx::test]
async fn test_sync_failure_marks_desynced_and_recovers(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    // Defguard authority so the new user is pushed to LDAP, giving us a write operation to fail.
    let mut settings = Settings::get_current_settings();
    settings.ldap_is_authoritative = false;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();

    // A Defguard-only user that a full Defguard-authority sync will try to add to LDAP.
    make_test_user("recover_user", None, None)
        .save(&pool)
        .await
        .unwrap();

    set_ldap_sync_status(LdapSyncStatus::InSync, &pool)
        .await
        .unwrap();

    // Simulate a transient LDAP outage hitting the next write operation.
    ldap_conn.test_client_mut().fail_next_writes(1);

    let result = ldap_conn.sync(&pool, true, &wg_tx, &ldap_tx).await;
    assert!(
        result.is_err(),
        "sync should fail when an LDAP write operation fails"
    );

    // Mirror the do_ldap_sync wrapper: a failed sync marks the instance out of sync.
    set_ldap_sync_status(LdapSyncStatus::OutOfSync, &pool)
        .await
        .unwrap();
    assert!(
        is_ldap_desynced(),
        "instance should be desynced after a failed sync"
    );

    // LDAP has recovered: the follow-up full sync (triggered by the desync) must now succeed.
    ldap_conn
        .sync(&pool, is_ldap_desynced(), &wg_tx, &ldap_tx)
        .await
        .unwrap();
    set_ldap_sync_status(LdapSyncStatus::InSync, &pool)
        .await
        .unwrap();
    assert!(
        !is_ldap_desynced(),
        "instance should be back in sync after recovery"
    );
}

#[sqlx::test]
async fn test_disabled_user_created_as_disabled_ad_account(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut settings = Settings::get_current_settings();
    settings.ldap_uses_ad = true;
    settings.ldap_sync_account_status = true;
    update_current_settings(&pool, settings).await.unwrap();

    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    ldap_conn.config.ldap_uses_ad = true;
    ldap_conn.config.ldap_sync_account_status = true;

    let mut user = make_test_user(
        "disabled_ad_user",
        Some("disabled_ad_user".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    user.is_active = false;
    let mut user = user.save(&pool).await.unwrap();
    let user_dn = ldap_conn.config.user_dn(&user);

    ldap_conn
        .update_users_state(vec![&mut user], &pool, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let events = ldap_conn.test_client.get_events();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, LdapEvent::ObjectAdded { dn, .. } if *dn == user_dn)),
        "Disabled user should be created in AD, got events: {events:?}"
    );

    let disabled_uac = uac_with_active(UAC_NORMAL_ACCOUNT, false).to_string();
    assert!(
        events.iter().any(|event| matches!(
            event,
            LdapEvent::ObjectModified { new_dn, mods, .. }
                if *new_dn == user_dn && mods.iter().any(|modification| matches!(
                    modification,
                    Mod::Replace(attr, values)
                        if attr == "userAccountControl" && values.contains(&disabled_uac)
                ))
        )),
        "Created AD account should have the ACCOUNTDISABLE bit set, got events: {events:?}"
    );

    let mut settings = Settings::get_current_settings();
    settings.ldap_sync_account_status = false;
    update_current_settings(&pool, settings).await.unwrap();
    ldap_conn.config.ldap_sync_account_status = false;
    ldap_conn.test_client.clear_events();

    let mut other_user = make_test_user(
        "disabled_plain_user",
        Some("disabled_plain_user".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    other_user.is_active = false;
    let mut other_user = other_user.save(&pool).await.unwrap();

    ldap_conn
        .update_users_state(vec![&mut other_user], &pool, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    assert!(
        ldap_conn.test_client.get_events().is_empty(),
        "Disabled user must not be created in LDAP without account status sync, got events: {:?}",
        ldap_conn.test_client.get_events()
    );
}

/// Parses users when the server returns its own attribute case, e.g. LLDAP returns `givenname`.
/// Covers `sn`, `givenName`, `mail`, `mobile`, and `userAccountControl` (issue #3707).
#[test]
fn test_from_searchentry_with_server_chosen_attribute_case() {
    let mut attrs = HashMap::new();
    attrs.insert("SN".to_owned(), vec!["lastname1".to_owned()]);
    attrs.insert("givenname".to_owned(), vec!["firstname1".to_owned()]);
    attrs.insert("MaIl".to_owned(), vec!["user1@example.com".to_owned()]);
    attrs.insert("mobile".to_owned(), vec!["1234567890".to_owned()]);
    attrs.insert(
        "useraccountcontrol".to_owned(),
        vec![(UAC_NORMAL_ACCOUNT | UAC_ACCOUNT_DISABLE).to_string()],
    );

    let entry = LdapEntry::new("cn=user1,dc=example,dc=com".into(), attrs);

    let config = LDAPConfig {
        ldap_uses_ad: true,
        ldap_sync_account_status: true,
        ..LDAPConfig::default()
    };
    let user = user_from_searchentry(&entry, "user1", None, &config).unwrap();

    assert_eq!(user.last_name, "lastname1");
    assert_eq!(user.first_name, "firstname1");
    assert_eq!(user.email, "user1@example.com");
    assert_eq!(user.phone, Some("1234567890".to_owned()));
    assert!(
        !user.is_active,
        "userAccountControl must be read under the case the server returns"
    );
}

/// Returns the full user list when the server lowercases attribute names. Without
/// case-insensitive lookup `get_all_users` fails with `ObjectNotFound`.
#[sqlx::test]
async fn test_get_all_users_with_server_chosen_attribute_case(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let mut ldap_conn = LDAPConnection::create().await.unwrap();
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;
    let config = ldap_conn.config.clone();

    let test_user = make_test_user(
        "testuser",
        Some("testuser".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    ldap_conn
        .test_client_mut()
        .add_test_user(&test_user, &config);
    ldap_conn.test_client_mut().use_lowercase_attr_names();

    let users = ldap_conn.get_all_users().await.unwrap();

    assert_eq!(users.len(), 1);
    assert_eq!(users[0].username, "testuser");
    assert_eq!(users[0].first_name, "first name");
}

/// Syncs existing and new users when the server lowercases attribute names, e.g. LLDAP
/// answering `*` requests. Regression test for issue #3707
#[sqlx::test]
async fn test_sync_with_server_chosen_attribute_case(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let mut existing_user = make_test_user(
        "testuser",
        Some("testuser".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    existing_user.from_ldap = true;
    let existing_user = existing_user.save(&pool).await.unwrap();

    let mut existing_ldap_user = existing_user.clone().as_noid();
    existing_ldap_user.first_name = "SyncedFirst".to_owned();
    existing_ldap_user.last_name = "SyncedLast".to_owned();
    existing_ldap_user.email = "synced@example.com".to_owned();
    ldap_conn
        .test_client_mut()
        .add_test_user(&existing_ldap_user, &config);

    let new_ldap_user = make_test_user(
        "newuser",
        Some("newuser".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    ldap_conn
        .test_client_mut()
        .add_test_user(&new_ldap_user, &config);

    ldap_conn.test_client_mut().use_lowercase_attr_names();

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    let updated_user = User::find_by_username(&pool, "testuser")
        .await
        .unwrap()
        .unwrap_or_else(|| {
            panic!(
                "existing user must not be deleted when the server returns lowercased attribute names"
            )
        });
    assert_eq!(
        updated_user.id, existing_user.id,
        "sync must update the existing user in place, not delete and recreate it"
    );
    assert_eq!(updated_user.first_name, "SyncedFirst");
    assert_eq!(updated_user.last_name, "SyncedLast");
    assert_eq!(updated_user.email, "synced@example.com");

    // The LDAP-only user must be created in Defguard, not skipped.
    let created_user = User::find_by_username(&pool, "newuser")
        .await
        .unwrap()
        .unwrap_or_else(|| {
            panic!(
                "LDAP-only user must be created when the server returns lowercased attribute names"
            )
        });
    assert_eq!(created_user.first_name, "first name");
    assert_eq!(created_user.email, "newuser@example.com");
}

/// Treats DNs that differ only by case as the same user per RFC 4517 `distinguishedNameMatch`.
#[sqlx::test]
async fn test_user_sync_changes_ignore_dn_case(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let config = LDAPConfig::default();
    let mut defguard_users = vec![
        make_test_user(
            "user1",
            Some("user1".to_owned()),
            Some("ou=users,dc=example,dc=com".to_owned()),
        )
        .save(&pool)
        .await
        .unwrap(),
    ];
    let mut ldap_users = vec![make_test_user(
        "user1",
        Some("User1".to_owned()),
        Some("OU=Users,DC=example,DC=com".to_owned()),
    )];

    let changes = compute_user_sync_changes(
        &mut ldap_users,
        &mut defguard_users,
        Authority::LDAP,
        &config,
    );

    assert!(
        changes.delete_defguard.is_empty(),
        "A DN that differs only by case must not delete the Defguard user"
    );
    assert_eq!(changes.add_defguard, [] as [User; 0]);
    assert_eq!(changes.delete_ldap, [] as [User; 0]);
    assert_eq!(changes.add_ldap, [] as [User<Id>; 0]);
}

/// Treats group member DNs that differ only by case as the same member.
#[sqlx::test]
async fn test_group_sync_changes_ignore_dn_case(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let config = LDAPConfig::default();
    let defguard_user = make_test_user(
        "user1",
        Some("user1".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    )
    .save(&pool)
    .await
    .unwrap();
    let ldap_user = make_test_user(
        "user1",
        Some("USER1".to_owned()),
        Some("ou=Users,dc=Example,dc=com".to_owned()),
    );

    let mut defguard_memberships = HashMap::new();
    defguard_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![defguard_user]),
    );
    let mut ldap_memberships = HashMap::new();
    ldap_memberships.insert(
        "test_group".to_owned(),
        HashSet::from_iter(vec![&ldap_user]),
    );

    let changes = compute_group_sync_changes(
        &defguard_memberships,
        ldap_memberships,
        Authority::LDAP,
        &config,
    );

    assert!(changes.add_defguard.is_empty());
    assert!(changes.delete_defguard.is_empty());
    assert!(changes.add_ldap.is_empty());
    assert!(changes.delete_ldap.is_empty());
}

/// Keeps a group member under LDAP authority when the member DN from the server differs only
/// by case from the DN that Defguard builds, e.g. `CN=` for the configured `cn` attribute.
#[sqlx::test]
async fn test_sync_keeps_group_member_when_member_dn_case_differs(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (wg_tx, _wg_rx) = wg_test_channel();
    let (ldap_tx, _ldap_rx) = ldap_test_channel();
    let _ = initialize_current_settings(&pool).await;
    set_test_license(LicenseTier::Enterprise);

    let mut ldap_conn = super::LDAPConnection::create().await.unwrap();
    let config = ldap_conn.config.clone();

    let group = Group::new("test_group").save(&pool).await.unwrap();
    let mut user = make_test_user(
        "testuser",
        Some("testuser".to_owned()),
        Some("ou=users,dc=example,dc=com".to_owned()),
    );
    user.from_ldap = true;
    let user = user.save(&pool).await.unwrap();
    user.add_to_group(&pool, &group).await.unwrap();

    let server_dn = Dn::from("CN=testuser,OU=Users,DC=example,DC=com");
    let test_client = ldap_conn.test_client_mut();
    test_client.objects.insert(
        server_dn.clone(),
        Object::User(Box::new(user.clone().as_noid())),
    );
    test_client
        .memberships
        .insert(config.group_dn(&group.name), hashset![server_dn]);

    ldap_conn
        .sync(&pool, false, &wg_tx, &ldap_tx)
        .await
        .unwrap();

    assert!(
        user.member_of_names(&pool)
            .await
            .unwrap()
            .contains(&group.name),
        "sync must keep the member when the server spells the member DN in another case"
    );
}

/// Matches configured object classes case-insensitively per RFC 4512, e.g. `inetorgperson`.
#[test]
fn test_object_classes_are_case_insensitive() {
    let user = make_test_user("testuser", None, None);
    let attrs = user_as_ldap_attrs(
        &user,
        "ssha",
        "nt",
        HashSet::from(["inetorgperson", "SIMPLESECURITYOBJECT", "sambasamaccount"]),
        false,
        "cn",
        "cn",
    );

    for expected in ["sn", "givenName", "mail", "userPassword", "sambaNTPassword"] {
        assert!(
            in_attrs(&attrs, expected),
            "attribute {expected} is missing when the object class case differs"
        );
    }
}

/// Matches configured sync groups case-insensitively per `caseIgnoreMatch`.
#[sqlx::test]
async fn test_sync_groups_match_case_insensitively(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let _ = initialize_current_settings(&pool).await;

    let user = make_test_user("testuser", None, None)
        .save(&pool)
        .await
        .unwrap();
    let group = Group::new("admins").save(&pool).await.unwrap();
    user.add_to_group(&pool, &group).await.unwrap();

    assert!(
        ldap_sync_allowed_for_user_scoped(&user, &pool, false, &["Admins".to_owned()])
            .await
            .unwrap(),
        "A configured sync group must match the group name regardless of case"
    );
}
