use defguard_common::{
    datetime::UNIX_EPOCH,
    db::{models::WireguardNetwork, setup_pool},
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use time::PrimitiveDateTime;

use crate::enterprise::{
    db::models::acl::{AclRule, AclRuleNetwork, RuleState},
    firewall::try_get_location_firewall_config,
    license::{LicenseTier, test_support::set_test_license},
};

#[sqlx::test]
async fn test_expired_acl_rules_ipv4(_: PgPoolOptions, options: PgConnectOptions) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;
    // Create test location
    let mut location = WireguardNetwork::default();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    // create expired ACL rules
    let mut acl_rule_1 = AclRule {
        expires: Some(UNIX_EPOCH),
        enabled: true,
        state: RuleState::Applied,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();
    let mut acl_rule_2 = AclRule {
        expires: Some(UNIX_EPOCH),
        enabled: true,
        state: RuleState::Applied,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    // assign rules to location
    for rule in [&acl_rule_1, &acl_rule_2] {
        AclRuleNetwork::new(rule.id, location.id)
            .save(&pool)
            .await
            .unwrap();
    }

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    // both rules were expired
    assert_eq!(generated_firewall_rules.len(), 0);

    // make both rules not expired
    acl_rule_1.expires = None;
    acl_rule_1.save(&pool).await.unwrap();

    acl_rule_2.expires = Some(PrimitiveDateTime::MAX);
    acl_rule_2.save(&pool).await.unwrap();

    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;
    assert_eq!(generated_firewall_rules.len(), 2);
}

#[sqlx::test]
async fn test_expired_acl_rules_ipv6(_: PgPoolOptions, options: PgConnectOptions) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;
    // Create test location
    let mut location = WireguardNetwork::default()
        .set_address(["fb00::1/112".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    // create expired ACL rules
    let mut acl_rule_1 = AclRule {
        expires: Some(UNIX_EPOCH),
        enabled: true,
        state: RuleState::Applied,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();
    let mut acl_rule_2 = AclRule {
        expires: Some(UNIX_EPOCH),
        enabled: true,
        state: RuleState::Applied,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    // assign rules to location
    for rule in [&acl_rule_1, &acl_rule_2] {
        AclRuleNetwork::new(rule.id, location.id)
            .save(&pool)
            .await
            .unwrap();
    }

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    // both rules were expired
    assert_eq!(generated_firewall_rules.len(), 0);

    // make both rules not expired
    acl_rule_1.expires = None;
    acl_rule_1.save(&pool).await.unwrap();

    acl_rule_2.expires = Some(PrimitiveDateTime::MAX);
    acl_rule_2.save(&pool).await.unwrap();

    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;
    assert_eq!(generated_firewall_rules.len(), 2);
}

#[sqlx::test]
async fn test_expired_acl_rules_ipv4_and_ipv6(_: PgPoolOptions, options: PgConnectOptions) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;
    // Create test location
    let mut location = WireguardNetwork::default()
        .set_address([
            "192.168.0.1/24".parse().unwrap(),
            "fb00::1/112".parse().unwrap(),
        ])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    // create expired ACL rules
    let mut acl_rule_1 = AclRule {
        expires: Some(UNIX_EPOCH),
        enabled: true,
        state: RuleState::Applied,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();
    let mut acl_rule_2 = AclRule {
        expires: Some(UNIX_EPOCH),
        enabled: true,
        state: RuleState::Applied,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    // assign rules to location
    for rule in [&acl_rule_1, &acl_rule_2] {
        AclRuleNetwork::new(rule.id, location.id)
            .save(&pool)
            .await
            .unwrap();
    }

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    // both rules were expired
    assert_eq!(generated_firewall_rules.len(), 0);

    // make both rules not expired
    acl_rule_1.expires = None;
    acl_rule_1.save(&pool).await.unwrap();

    acl_rule_2.expires = Some(PrimitiveDateTime::MAX);
    acl_rule_2.save(&pool).await.unwrap();

    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;
    assert_eq!(generated_firewall_rules.len(), 4);
}
