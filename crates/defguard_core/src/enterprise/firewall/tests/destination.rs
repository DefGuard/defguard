use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    ops::RangeInclusive,
};

use defguard_common::{
    db::{NoId, models::WireguardNetwork, setup_pool},
    gateway_types::{
        FirewallPolicy, IpAddress, Port, PortRange as GwPortRange, Protocol as GwProtocol,
    },
};
use defguard_proto::enterprise::firewall::Protocol as ProtoProtocol;
use rand::rng;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

use super::{create_acl_rule, create_test_users_and_devices};
use crate::enterprise::{
    db::models::acl::{
        AclAlias, AclAliasDestinationRange, AclRule, AclRuleDestinationRange, AliasKind, PortRange,
        RuleState,
    },
    firewall::{process_destination_addrs, try_get_location_firewall_config},
    license::{LicenseTier, test_support::set_test_license},
};

#[test]
fn test_process_destination_addrs_v4() {
    // Test data with mixed IPv4 and IPv6 networks
    let destination_ips = [
        "10.0.1.0/24".parse().unwrap(),
        "10.0.2.0/24".parse().unwrap(),
        "2001:db8::/64".parse().unwrap(), // Should be filtered out
        "192.168.1.0/24".parse().unwrap(),
    ];

    let destination_ranges = [
        AclRuleDestinationRange {
            start: IpAddr::V4(Ipv4Addr::new(10, 0, 3, 255)),
            end: IpAddr::V4(Ipv4Addr::new(10, 0, 4, 0)),
            ..Default::default()
        },
        AclRuleDestinationRange {
            start: IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1)), // Should be filtered out
            end: IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 100)),
            ..Default::default()
        },
    ];

    let destination_addrs = process_destination_addrs(
        &destination_ips,
        destination_ranges.iter().map(RangeInclusive::from),
    );

    assert_eq!(
        destination_addrs.0,
        [
            IpAddress::IpSubnet("10.0.1.0/24".to_owned()),
            IpAddress::IpSubnet("10.0.2.0/24".to_owned()),
            IpAddress::Ip("10.0.3.255".to_owned()),
            IpAddress::Ip("10.0.4.0".to_owned()),
            IpAddress::IpSubnet("192.168.1.0/24".to_owned()),
        ]
    );

    // Test with empty input
    let empty_addrs = process_destination_addrs(&[], std::iter::empty::<RangeInclusive<IpAddr>>());
    assert_eq!(empty_addrs.0, [] as [IpAddress; 0]);

    // Test with only IPv6 addresses - should return empty result for IPv4
    let ipv6_only = process_destination_addrs(
        &["2001:db8::/64".parse().unwrap()],
        std::iter::empty::<RangeInclusive<IpAddr>>(),
    );
    assert_eq!(ipv6_only.0, [] as [IpAddress; 0]);
}

#[test]
fn test_process_destination_addrs_v6() {
    // Test data with mixed IPv4 and IPv6 networks
    let destination_ips = vec![
        "2001:db8:1::/64".parse().unwrap(),
        "2001:db8:2::/64".parse().unwrap(),
        "10.0.1.0/24".parse().unwrap(), // Should be filtered out
        "2001:db8:3::/64".parse().unwrap(),
    ];

    let destination_ranges = [
        AclRuleDestinationRange {
            start: IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 4, 0, 0, 0, 0, 1)),
            end: IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 4, 0, 0, 0, 0, 3)),
            ..Default::default()
        },
        AclRuleDestinationRange {
            start: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), // Should be filtered out
            end: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 100)),
            ..Default::default()
        },
    ];

    let destination_addrs = process_destination_addrs(
        &destination_ips,
        destination_ranges.iter().map(RangeInclusive::from),
    );

    assert_eq!(
        destination_addrs.1,
        [
            IpAddress::IpSubnet("2001:db8:1::/64".to_owned()),
            IpAddress::IpSubnet("2001:db8:2::/64".to_owned()),
            IpAddress::IpSubnet("2001:db8:3::/64".to_owned()),
            IpAddress::Ip("2001:db8:4::1".to_owned()),
            IpAddress::IpSubnet("2001:db8:4::2/127".to_owned())
        ]
    );

    // Test with empty input
    let empty_addrs = process_destination_addrs(&[], std::iter::empty::<RangeInclusive<IpAddr>>());
    assert_eq!(empty_addrs.1, [] as [IpAddress; 0]);

    // Test with only IPv4 addresses - should return empty result for IPv6
    let ipv4_only = process_destination_addrs(
        &["192.168.1.0/24".parse().unwrap()],
        std::iter::empty::<RangeInclusive<IpAddr>>(),
    );
    assert_eq!(ipv4_only.1, [] as [IpAddress; 0]);
}

#[sqlx::test]
async fn test_any_address_overwrites_manual_destination(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let acl_rule = AclRule {
        name: "any destination rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        any_address: true,
        addresses: vec!["192.168.1.0/24".parse().unwrap()],
        use_manual_destination_settings: true,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![(
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)),
        )],
        Vec::new(),
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, [] as [IpAddress; 0]);

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, [] as [IpAddress; 0]);
}

#[sqlx::test]
async fn test_any_address_overwrites_destination_alias_addrs(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let destination_alias = AclAlias {
        name: "any destination alias".to_owned(),
        kind: AliasKind::Destination,
        any_address: true,
        any_port: true,
        any_protocol: true,
        addresses: vec!["10.1.0.0/24".parse().unwrap()],
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    AclAliasDestinationRange {
        id: NoId,
        alias_id: destination_alias.id,
        start: IpAddr::V4(Ipv4Addr::new(10, 2, 0, 10)),
        end: IpAddr::V4(Ipv4Addr::new(10, 2, 0, 20)),
    }
    .save(&pool)
    .await
    .unwrap();

    let acl_rule = AclRule {
        name: "any destination alias rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        use_manual_destination_settings: false,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![destination_alias.id],
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, [] as [IpAddress; 0]);

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, [] as [IpAddress; 0]);
}

#[sqlx::test]
async fn test_manual_destination_includes_component_alias_address_range(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let component_alias = AclAlias {
        name: "component alias with destination range".to_owned(),
        kind: AliasKind::Component,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    AclAliasDestinationRange {
        id: NoId,
        alias_id: component_alias.id,
        start: IpAddr::V4(Ipv4Addr::new(10, 2, 0, 255)),
        end: IpAddr::V4(Ipv4Addr::new(10, 2, 1, 0)),
    }
    .save(&pool)
    .await
    .unwrap();

    let acl_rule = AclRule {
        name: "manual destination component alias range rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        use_manual_destination_settings: true,
        any_address: false,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![component_alias.id],
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];
    let expected_destination_addrs = [
        IpAddress::Ip("10.2.0.255".to_owned()),
        IpAddress::Ip("10.2.1.0".to_owned()),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, expected_destination_addrs);

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, expected_destination_addrs);
}

#[sqlx::test]
async fn test_manual_destination_merges_rule_and_component_alias_address_ranges(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let component_alias = AclAlias {
        name: "component alias with destination range".to_owned(),
        kind: AliasKind::Component,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    AclAliasDestinationRange {
        id: NoId,
        alias_id: component_alias.id,
        start: IpAddr::V4(Ipv4Addr::new(10, 2, 0, 255)),
        end: IpAddr::V4(Ipv4Addr::new(10, 2, 1, 0)),
    }
    .save(&pool)
    .await
    .unwrap();

    let acl_rule = AclRule {
        name: "manual destination mixed destination ranges rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        use_manual_destination_settings: true,
        any_address: false,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![(
            IpAddr::V4(Ipv4Addr::new(10, 3, 0, 255)),
            IpAddr::V4(Ipv4Addr::new(10, 3, 1, 0)),
        )],
        vec![component_alias.id],
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];
    let expected_destination_addrs = [
        IpAddress::Ip("10.2.0.255".to_owned()),
        IpAddress::Ip("10.2.1.0".to_owned()),
        IpAddress::Ip("10.3.0.255".to_owned()),
        IpAddress::Ip("10.3.1.0".to_owned()),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, expected_destination_addrs);

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, expected_destination_addrs);
}

#[sqlx::test]
async fn test_any_port_preserves_destination_addresses_and_protocols(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let acl_rule = AclRule {
        name: "any port manual destination rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        addresses: vec!["192.168.50.0/24".parse().unwrap()],
        ports: vec![
            PortRange::new(22, 22).into(),
            PortRange::new(443, 443).into(),
        ],
        protocols: vec![ProtoProtocol::Tcp as i32, ProtoProtocol::Udp as i32],
        any_address: false,
        any_port: true,
        any_protocol: false,
        use_manual_destination_settings: true,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![(
            IpAddr::V4(Ipv4Addr::new(192, 168, 60, 10)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 60, 20)),
        )],
        Vec::new(),
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];
    let expected_destination_addrs = [
        IpAddress::IpSubnet("192.168.50.0/24".to_owned()),
        IpAddress::Ip("192.168.60.10".to_owned()),
        IpAddress::Ip("192.168.60.11".to_owned()),
        IpAddress::IpSubnet("192.168.60.12/30".to_owned()),
        IpAddress::IpSubnet("192.168.60.16/30".to_owned()),
        IpAddress::Ip("192.168.60.20".to_owned()),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(
        allow_rule.destination_ports,
        [] as [defguard_common::gateway_types::Port; 0]
    );
    assert_eq!(allow_rule.protocols, [GwProtocol::Tcp, GwProtocol::Udp]);

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(
        deny_rule.destination_ports,
        [] as [defguard_common::gateway_types::Port; 0]
    );
    assert_eq!(
        deny_rule.protocols,
        [] as [defguard_common::gateway_types::Protocol; 0]
    );
}

#[sqlx::test]
async fn test_any_protocol_preserves_destination_addresses_and_ports(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let acl_rule = AclRule {
        name: "any protocol manual destination rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        addresses: vec![
            "192.168.70.0/24".parse().unwrap(),
            "192.168.80.1/32".parse().unwrap(),
        ],
        ports: vec![
            crate::enterprise::db::models::acl::PortRange::new(80, 80).into(),
            crate::enterprise::db::models::acl::PortRange::new(1000, 1005).into(),
        ],
        protocols: vec![ProtoProtocol::Tcp as i32, ProtoProtocol::Udp as i32],
        any_address: false,
        any_port: false,
        any_protocol: true,
        use_manual_destination_settings: true,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];
    let expected_destination_addrs = [
        IpAddress::IpSubnet("192.168.70.0/24".to_owned()),
        IpAddress::Ip("192.168.80.1".to_owned()),
    ];
    let expected_ports = [
        Port::Single(80),
        Port::Range(GwPortRange {
            start: 1000,
            end: 1005,
        }),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(allow_rule.destination_ports, expected_ports);
    assert_eq!(
        allow_rule.protocols,
        [] as [defguard_common::gateway_types::Protocol; 0]
    );

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(
        deny_rule.destination_ports,
        [] as [defguard_common::gateway_types::Port; 0]
    );
    assert_eq!(
        deny_rule.protocols,
        [] as [defguard_common::gateway_types::Protocol; 0]
    );
}

#[sqlx::test]
async fn test_destination_alias_any_port_preserves_addresses_and_protocols(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let destination_alias = AclAlias {
        name: "any port destination alias".to_owned(),
        kind: AliasKind::Destination,
        addresses: vec!["192.168.90.0/24".parse().unwrap()],
        ports: vec![
            crate::enterprise::db::models::acl::PortRange::new(22, 22).into(),
            crate::enterprise::db::models::acl::PortRange::new(443, 443).into(),
        ],
        protocols: vec![ProtoProtocol::Tcp as i32, ProtoProtocol::Udp as i32],
        any_address: false,
        any_port: true,
        any_protocol: false,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    AclAliasDestinationRange {
        id: NoId,
        alias_id: destination_alias.id,
        start: IpAddr::V4(Ipv4Addr::new(192, 168, 91, 10)),
        end: IpAddr::V4(Ipv4Addr::new(192, 168, 91, 20)),
    }
    .save(&pool)
    .await
    .unwrap();

    let acl_rule = AclRule {
        name: "any port destination alias rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        use_manual_destination_settings: false,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![destination_alias.id],
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];
    let expected_destination_addrs = [
        IpAddress::IpSubnet("192.168.90.0/24".to_owned()),
        IpAddress::Ip("192.168.91.10".to_owned()),
        IpAddress::Ip("192.168.91.11".to_owned()),
        IpAddress::IpSubnet("192.168.91.12/30".to_owned()),
        IpAddress::IpSubnet("192.168.91.16/30".to_owned()),
        IpAddress::Ip("192.168.91.20".to_owned()),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(
        allow_rule.destination_ports,
        [] as [defguard_common::gateway_types::Port; 0]
    );
    assert_eq!(allow_rule.protocols, [GwProtocol::Tcp, GwProtocol::Udp]);

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(
        deny_rule.destination_ports,
        [] as [defguard_common::gateway_types::Port; 0]
    );
    assert_eq!(
        deny_rule.protocols,
        [] as [defguard_common::gateway_types::Protocol; 0]
    );
}

#[sqlx::test]
async fn test_destination_alias_any_protocol_preserves_addresses_and_ports(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    let destination_alias = AclAlias {
        name: "any protocol destination alias".to_owned(),
        kind: AliasKind::Destination,
        addresses: vec![
            "192.168.110.0/24".parse().unwrap(),
            "192.168.120.1/32".parse().unwrap(),
        ],
        ports: vec![
            crate::enterprise::db::models::acl::PortRange::new(80, 80).into(),
            crate::enterprise::db::models::acl::PortRange::new(1000, 1005).into(),
        ],
        protocols: vec![ProtoProtocol::Tcp as i32, ProtoProtocol::Udp as i32],
        any_address: false,
        any_port: false,
        any_protocol: true,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    let acl_rule = AclRule {
        name: "any protocol destination alias rule".to_owned(),
        state: RuleState::Applied,
        allow_all_users: true,
        use_manual_destination_settings: false,
        ..Default::default()
    };

    create_acl_rule(
        &pool,
        acl_rule,
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![destination_alias.id],
    )
    .await;

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    let expected_source_addrs = [
        IpAddress::Ip("10.0.1.1".to_owned()),
        IpAddress::Ip("10.0.1.2".to_owned()),
        IpAddress::Ip("10.0.2.1".to_owned()),
        IpAddress::Ip("10.0.2.2".to_owned()),
    ];
    let expected_destination_addrs = [
        IpAddress::IpSubnet("192.168.110.0/24".to_owned()),
        IpAddress::Ip("192.168.120.1".to_owned()),
    ];
    let expected_ports = [
        Port::Single(80),
        Port::Range(GwPortRange {
            start: 1000,
            end: 1005,
        }),
    ];

    assert_eq!(generated_firewall_rules.len(), 2);

    let allow_rule = &generated_firewall_rules[0];
    assert_eq!(allow_rule.verdict, FirewallPolicy::Allow);
    assert_eq!(allow_rule.source_addrs, expected_source_addrs);
    assert_eq!(allow_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(allow_rule.destination_ports, expected_ports);
    assert_eq!(
        allow_rule.protocols,
        [] as [defguard_common::gateway_types::Protocol; 0]
    );

    let deny_rule = &generated_firewall_rules[1];
    assert_eq!(deny_rule.verdict, FirewallPolicy::Deny);
    assert_eq!(deny_rule.source_addrs, [] as [IpAddress; 0]);
    assert_eq!(deny_rule.destination_addrs, expected_destination_addrs);
    assert_eq!(
        deny_rule.destination_ports,
        [] as [defguard_common::gateway_types::Port; 0]
    );
    assert_eq!(
        deny_rule.protocols,
        [] as [defguard_common::gateway_types::Protocol; 0]
    );
}

#[sqlx::test]
async fn test_destination_alias_rules_use_acl_rule_id(_: PgPoolOptions, options: PgConnectOptions) {
    set_test_license(LicenseTier::Business);
    let pool = setup_pool(options).await;

    let mut rng = rng();

    let mut location = WireguardNetwork::default()
        .set_address(["10.0.0.1/16".parse().unwrap()])
        .unwrap();
    location.acl_enabled = true;
    let location = location.save(&pool).await.unwrap();

    create_test_users_and_devices(&mut rng, &pool, vec![&location]).await;

    // Otherwise the alias and rule would both get ID 1.
    AclAlias {
        name: "unused alias".to_owned(),
        kind: AliasKind::Destination,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();
    let destination_alias = AclAlias {
        name: "destination alias".to_owned(),
        kind: AliasKind::Destination,
        addresses: vec!["10.1.0.0/24".parse().unwrap()],
        any_port: true,
        any_protocol: true,
        ..Default::default()
    }
    .save(&pool)
    .await
    .unwrap();

    let acl_rule = create_acl_rule(
        &pool,
        AclRule {
            name: "destination alias rule".to_owned(),
            state: RuleState::Applied,
            allow_all_users: true,
            use_manual_destination_settings: false,
            ..Default::default()
        },
        vec![location.id],
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![destination_alias.id],
    )
    .await;
    assert_ne!(acl_rule.id, destination_alias.id);

    let mut conn = pool.acquire().await.unwrap();
    let generated_firewall_rules = try_get_location_firewall_config(&location, &mut conn)
        .await
        .unwrap()
        .unwrap()
        .rules;

    assert_eq!(generated_firewall_rules.len(), 2);
    for rule in generated_firewall_rules {
        assert_eq!(rule.id, acl_rule.id);
    }
}
