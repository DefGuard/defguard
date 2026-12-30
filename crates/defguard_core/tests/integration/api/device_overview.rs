use std::net::{IpAddr, Ipv4Addr};

use defguard_common::{
    datetime::now_utc,
    db::{
        Id,
        models::{
            Device, DeviceState, DeviceType, DeviceVerificationStatus, User, WireguardNetwork,
            device::WireguardNetworkDevice,
            device_client_info::{DeviceClientInfo, OsType},
            device_identity::DeviceAttestationStatus,
            gateway::Gateway,
            vpn_client_session::{VpnClientSession, VpnClientSessionState},
            vpn_session_stats::VpnSessionStats,
        },
    },
};
use defguard_core::{events::ApiEventType, grpc::GatewayCommand, handlers::Auth};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use time::macros::datetime;

use super::common::{
    client::TestClient, make_network, make_test_client, set_enterprise_license, setup_pool,
};

#[sqlx::test]
async fn test_devices_overview(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (mut client, client_state) = make_test_client(pool).await;
    set_enterprise_license();

    let user_device = Device::new(
        "work-laptop".to_owned(),
        "user-device-pubkey".to_owned(),
        client_state.test_user.id,
        DeviceType::User,
        None,
        true,
    )
    .save(&client_state.pool)
    .await
    .unwrap();
    let mut network_device = Device::new(
        "office-router".to_owned(),
        "network-device-pubkey".to_owned(),
        client_state.test_user.id,
        DeviceType::Network,
        None,
        true,
    )
    .save(&client_state.pool)
    .await
    .unwrap();
    network_device.state = DeviceState::Blocked;
    network_device.save(&client_state.pool).await.unwrap();
    DeviceClientInfo {
        device_id: user_device.id,
        client_version: Some("2.3.0".to_owned()),
        os_type: OsType::Windows,
        os_version: "10.0.26200".to_owned(),
        os_edition: Some("Windows 11 Professional".to_owned()),
        updated_at: now_utc(),
    }
    .upsert(&client_state.pool)
    .await
    .unwrap();

    let response = client.get("/api/v1/device/overview").send().await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    client.login_user("hpotter", "pass123").await;
    let response = client.get("/api/v1/device/overview").send().await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let response = client.get("/api/v1/device/overview").send().await;
    let body: Value = response.json().await;
    assert_eq!(body["data"][0]["config_available"], false);

    let mut network: WireguardNetwork<Id> = make_network(&client, "network").await.json().await;
    WireguardNetworkDevice::new(
        network.id,
        user_device.id,
        vec![IpAddr::V4(Ipv4Addr::new(10, 1, 1, 2))],
    )
    .insert(&client_state.pool)
    .await
    .unwrap();
    let earlier_connected_at = datetime!(2026-01-02 3:04:05);
    let latest_connected_at = datetime!(2026-01-03 4:05:06);
    let mut disconnected_session = VpnClientSession::new(
        network.id,
        client_state.test_user.id,
        user_device.id,
        Some(earlier_connected_at),
        false,
    );
    disconnected_session.state = VpnClientSessionState::Disconnected;
    disconnected_session.disconnected_at = Some(latest_connected_at);
    disconnected_session.save(&client_state.pool).await.unwrap();
    let latest_session = VpnClientSession::new(
        network.id,
        client_state.test_user.id,
        user_device.id,
        Some(latest_connected_at),
        false,
    )
    .save(&client_state.pool)
    .await
    .unwrap();
    let gateway = Gateway::new(network.id, "gateway", "198.51.100.1", 51820, "tester")
        .save(&client_state.pool)
        .await
        .unwrap();
    for (collected_at, endpoint) in [
        (earlier_connected_at, "198.51.100.1:51820"),
        (latest_connected_at, "[2001:db8::1]:51820"),
    ] {
        VpnSessionStats::new(
            latest_session.id,
            gateway.id,
            collected_at,
            collected_at,
            endpoint.to_owned(),
            0,
            0,
            0,
            0,
        )
        .save(&client_state.pool)
        .await
        .unwrap();
    }

    let response = client.get("/api/v1/device/overview").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await;
    assert_eq!(body["pagination"]["total_items"], 1);
    let data = body["data"].as_array().unwrap();
    assert_eq!(data[0]["id"], user_device.id);
    assert_eq!(data[0]["state"], "enabled");
    assert_eq!(data[0]["verification"], "unverified");
    assert_eq!(data[0]["attestation_status"], "not_attested");
    assert_eq!(data[0]["user_id"], client_state.test_user.id);
    assert_eq!(data[0]["username"], client_state.test_user.username);
    assert_eq!(data[0]["os_type"], "windows");
    assert_eq!(data[0]["os_version"], "10.0.26200");
    assert_eq!(data[0]["os_edition"], "Windows 11 Professional");
    assert_eq!(data[0]["client_version"], "2.3.0");
    assert_eq!(data[0]["connected"], true);
    assert_eq!(data[0]["last_connected_at"], "2026-01-03T04:05:06");
    assert_eq!(data[0]["last_connected_ip"], "2001:db8::1");
    assert_eq!(data[0]["last_connected_location"], "network");
    assert_eq!(data[0]["config_available"], true);

    network.mfa_enabled = true;
    network.save(&client_state.pool).await.unwrap();
    let response = client.get("/api/v1/device/overview").send().await;
    let body: Value = response.json().await;
    assert_eq!(body["data"][0]["config_available"], false);

    network.mfa_enabled = false;
    network.save(&client_state.pool).await.unwrap();
    sqlx::query(
        "WITH posture AS (INSERT INTO device_posture (name) VALUES ('posture') RETURNING id) \
        INSERT INTO device_posture_location (posture_id, location_id) \
        SELECT id, $1 FROM posture",
    )
    .bind(network.id)
    .execute(&client_state.pool)
    .await
    .unwrap();
    let response = client.get("/api/v1/device/overview").send().await;
    let body: Value = response.json().await;
    assert_eq!(body["data"][0]["config_available"], false);

    let response = client
        .get("/api/v1/device/overview?search=LAPTOP&page=1&per_page=1")
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await;
    assert_eq!(body["pagination"]["total_items"], 1);
    assert_eq!(body["data"][0]["id"], user_device.id);
}

async fn overview_ids(client: &TestClient, query: &str) -> Vec<Id> {
    let response = client
        .get(format!("/api/v1/device/overview?{query}"))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK, "query: {query}");
    let body: Value = response.json().await;
    let ids: Vec<Id> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| device["id"].as_i64().unwrap())
        .collect();
    assert_eq!(
        body["pagination"]["total_items"],
        ids.len(),
        "query: {query}"
    );
    ids
}

#[sqlx::test]
async fn test_devices_overview_filters_and_sorting(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (mut client, client_state) = make_test_client(pool).await;
    set_enterprise_license();
    let pool = &client_state.pool;
    client.login_user("admin", "pass123").await;

    let harry = client_state.test_user.id;
    let albus = User::new(
        "adumbledore",
        Some("pass123"),
        "Dumbledore",
        "Albus",
        "a.dumbledore@hogwart.edu.uk",
        None,
    )
    .save(pool)
    .await
    .unwrap()
    .id;

    let mut phone = make_device(pool, "a-phone", harry).await;
    phone.verification = DeviceVerificationStatus::Verified;
    phone.save(pool).await.unwrap();
    let mut laptop = make_device(pool, "b-laptop", albus).await;
    laptop.attestation_status = DeviceAttestationStatus::Attested;
    laptop.save(pool).await.unwrap();
    let mut router = Device::new(
        "c-router".to_owned(),
        "c-router-pubkey".to_owned(),
        harry,
        DeviceType::Network,
        None,
        true,
    )
    .save(pool)
    .await
    .unwrap();
    router.state = DeviceState::Blocked;
    router.save(pool).await.unwrap();
    let desktop = make_device(pool, "d-desktop", albus).await;

    for (device_id, os_type) in [(phone.id, OsType::Android), (laptop.id, OsType::Windows)] {
        DeviceClientInfo {
            device_id,
            client_version: None,
            os_type,
            os_version: "1".to_owned(),
            os_edition: None,
            updated_at: now_utc(),
        }
        .upsert(pool)
        .await
        .unwrap();
    }
    let network: WireguardNetwork<Id> = make_network(&client, "network").await.json().await;
    VpnClientSession::new(network.id, harry, phone.id, Some(now_utc()), false)
        .save(pool)
        .await
        .unwrap();

    let (a, b, d) = (phone.id, laptop.id, desktop.id);
    let cases: &[(&str, Vec<Id>)] = &[
        ("", vec![a, b, d]),
        ("sort_by=name&sort_order=desc", vec![d, b, a]),
        ("sort_by=user&sort_order=asc", vec![b, d, a]),
        ("sort_by=user&sort_order=desc", vec![a, d, b]),
        ("state=blocked", vec![]),
        ("state=enabled&state=blocked", vec![a, b, d]),
        ("verification=verified", vec![a]),
        ("attestation_status=attested", vec![b]),
        ("platform=mobile", vec![a]),
        ("platform=desktop", vec![b]),
        ("platform=unknown", vec![d]),
        ("platform=mobile&platform=unknown", vec![a, d]),
        ("system=windows", vec![b]),
        ("system=unknown", vec![d]),
        ("system=android&system=windows", vec![a, b]),
        ("connected=true", vec![a]),
        ("connected=false", vec![b, d]),
        ("platform=unknown&state=enabled", vec![d]),
        ("search=laptop", vec![b]),
        ("search=ADUMBLEDORE", vec![b, d]),
        ("search=albus", vec![b, d]),
        ("search=dumbledore&platform=unknown", vec![d]),
        ("search=hpotter", vec![a]),
        ("search=harry%20potter", vec![a]),
        ("search=router", vec![]),
    ];
    for (query, expected) in cases {
        assert_eq!(
            &overview_ids(&client, query).await,
            expected,
            "query: {query}"
        );
    }

    let response = client
        .get("/api/v1/device/overview?connected=false&sort_by=user&page=1&per_page=2")
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await;
    assert_eq!(body["pagination"]["total_items"], 2);
    assert_eq!(body["data"][0]["id"], b);
    assert_eq!(body["data"][1]["id"], d);

    let mut owner = desktop.get_owner(pool).await.unwrap();
    owner.is_active = false;
    owner.save(pool).await.unwrap();
    assert_eq!(overview_ids(&client, "").await, vec![a]);
    assert!(overview_ids(&client, "search=albus").await.is_empty());

    owner.is_active = true;
    owner.save(pool).await.unwrap();
    assert_eq!(overview_ids(&client, "").await, vec![a, b, d]);
}

#[sqlx::test]
async fn test_devices_overview_search_matches_wildcards_literally(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (mut client, client_state) = make_test_client(pool).await;
    set_enterprise_license();
    let pool = &client_state.pool;
    client.login_user("admin", "pass123").await;

    let user_id = client_state.test_user.id;
    let underscore = make_device(pool, "a_laptop", user_id).await.id;
    let percent = make_device(pool, "b%laptop", user_id).await.id;
    let backslash = make_device(pool, "c\\laptop", user_id).await.id;
    let plain = make_device(pool, "d-laptop", user_id).await.id;

    let cases: &[(&str, Vec<Id>)] = &[
        ("search=laptop", vec![underscore, percent, backslash, plain]),
        ("search=_", vec![underscore]),
        ("search=%25", vec![percent]),
        ("search=%5C", vec![backslash]),
        ("search=d_laptop", vec![]),
        ("search=d%25p", vec![]),
    ];
    for (query, expected) in cases {
        let mut ids = overview_ids(&client, &format!("{query}&sort_by=name&sort_order=asc")).await;
        ids.sort_unstable();
        assert_eq!(&ids, expected, "query: {query}");
    }
}

async fn make_device(pool: &PgPool, name: &str, user_id: Id) -> Device<Id> {
    Device::new(
        name.to_owned(),
        format!("{name}-pubkey"),
        user_id,
        DeviceType::User,
        None,
        true,
    )
    .save(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn test_devices_bulk_actions(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (mut client, client_state) = make_test_client(pool).await;
    set_enterprise_license();
    let pool = &client_state.pool;
    let user_id = client_state.test_user.id;
    let mut gateway_rx = client_state.gateway_rx;

    let first = make_device(pool, "first", user_id).await;
    let mut network = WireguardNetwork::default()
        .try_set_address("10.1.1.1/24")
        .unwrap();
    network.name = "bulk-location".to_owned();
    let network = network.save(pool).await.unwrap();
    WireguardNetworkDevice::new(
        network.id,
        first.id,
        vec![IpAddr::V4(Ipv4Addr::new(10, 1, 1, 2))],
    )
    .insert(pool)
    .await
    .unwrap();
    let second = make_device(pool, "second", user_id).await;
    let mut verified = make_device(pool, "verified", user_id).await;
    verified.verification = DeviceVerificationStatus::Verified;
    verified.save(pool).await.unwrap();
    let ids = json!({"devices": [first.id, second.id, verified.id]});

    client.login_user("hpotter", "pass123").await;
    for action in ["verify", "revoke-verification", "block", "enable", "delete"] {
        let response = client
            .post(format!("/api/v1/device/bulk/{action}"))
            .json(&ids)
            .send()
            .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    client.login_user("admin", "pass123").await;

    let response = client
        .post("/api/v1/device/bulk/verify")
        .json(&ids)
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let first_after = Device::find_by_id(pool, first.id).await.unwrap().unwrap();
    assert_eq!(first_after.verification, DeviceVerificationStatus::Verified);
    assert_eq!(
        first_after.attestation_status,
        DeviceAttestationStatus::NotAttested
    );
    assert!(first_after.attested_at.is_none());
    let events = client.drain_all_events();
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .all(|(event, ..)| matches!(event, ApiEventType::UserDeviceVerified { .. }))
    );

    let response = client
        .post("/api/v1/device/bulk/revoke-verification")
        .json(&json!({"devices": [first.id, verified.id]}))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    for id in [first.id, verified.id] {
        let device = Device::find_by_id(pool, id).await.unwrap().unwrap();
        assert_eq!(device.verification, DeviceVerificationStatus::Unverified);
    }
    let second_after = Device::find_by_id(pool, second.id).await.unwrap().unwrap();
    assert_eq!(
        second_after.verification,
        DeviceVerificationStatus::Verified
    );
    let events = client.drain_all_events();
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .all(|(event, ..)| matches!(event, ApiEventType::UserDeviceVerificationRevoked { .. }))
    );

    let response = client
        .post("/api/v1/device/bulk/block")
        .json(&json!({"devices": [first.id, second.id]}))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    for id in [first.id, second.id] {
        let device = Device::find_by_id(pool, id).await.unwrap().unwrap();
        assert_eq!(device.state, DeviceState::Blocked);
    }
    let events = client.drain_all_events();
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .all(|(event, ..)| matches!(event, ApiEventType::UserDeviceBlocked { .. }))
    );
    let verified_after = Device::find_by_id(pool, verified.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(verified_after.state, DeviceState::Enabled);
    let mut removed_peers = Vec::new();
    while let Ok(command) = gateway_rx.try_recv() {
        if let GatewayCommand::DeviceDeleted(device_info) = command {
            removed_peers.push(device_info);
        }
    }
    assert_eq!(removed_peers.len(), 2);
    let first_removed = removed_peers
        .iter()
        .find(|device_info| device_info.device.id == first.id)
        .unwrap();
    assert_eq!(first_removed.network_info.len(), 1);
    assert_eq!(first_removed.network_info[0].network_id, network.id);

    let response = client
        .post("/api/v1/device/bulk/enable")
        .json(&json!({"devices": [first.id, verified.id]}))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    for id in [first.id, verified.id] {
        let device = Device::find_by_id(pool, id).await.unwrap().unwrap();
        assert_eq!(device.state, DeviceState::Enabled);
    }
    let second_after = Device::find_by_id(pool, second.id).await.unwrap().unwrap();
    assert_eq!(second_after.state, DeviceState::Blocked);
    let events = client.drain_all_events();
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events[0].0,
        ApiEventType::UserDeviceEnabled { .. }
    ));
    let mut added_peers = Vec::new();
    while let Ok(command) = gateway_rx.try_recv() {
        if let GatewayCommand::DeviceCreated(device_info) = command {
            added_peers.push(device_info);
        }
    }
    assert_eq!(added_peers.len(), 1);
    assert_eq!(added_peers[0].device.id, first.id);

    let response = client
        .post("/api/v1/device/bulk/delete")
        .json(&json!({"devices": [first.id, Id::MAX]}))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(Device::find_by_id(pool, first.id).await.unwrap().is_some());

    let response = client
        .post("/api/v1/device/bulk/delete")
        .json(&json!({"devices": [first.id, second.id]}))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(Device::find_by_id(pool, first.id).await.unwrap().is_none());
    assert!(Device::find_by_id(pool, second.id).await.unwrap().is_none());
    assert!(
        Device::find_by_id(pool, verified.id)
            .await
            .unwrap()
            .is_some()
    );
    let events = client.drain_all_events();
    assert_eq!(events.len(), 2);
    assert!(
        events
            .iter()
            .all(|(event, ..)| matches!(event, ApiEventType::UserDeviceRemoved { .. }))
    );
}

#[sqlx::test]
async fn test_devices_overview_business_license(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (mut client, client_state) = make_test_client(pool).await;
    let pool = &client_state.pool;
    let user_id = client_state.test_user.id;
    client.login_user("admin", "pass123").await;

    let mut verified = make_device(pool, "a-verified", user_id).await;
    verified.verification = DeviceVerificationStatus::Verified;
    verified.save(pool).await.unwrap();
    let mut attested = make_device(pool, "b-attested", user_id).await;
    attested.attestation_status = DeviceAttestationStatus::Attested;
    attested.save(pool).await.unwrap();
    let plain = make_device(pool, "c-plain", user_id).await;

    let response = client.get("/api/v1/device/overview").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await;
    for device in body["data"].as_array().unwrap() {
        assert!(device["verification"].is_null());
        assert!(device["attestation_status"].is_null());
    }

    let all = vec![verified.id, attested.id, plain.id];
    for query in ["verification=verified", "attestation_status=attested"] {
        assert_eq!(overview_ids(&client, query).await, all, "query: {query}");
    }

    let ids = json!({"devices": [plain.id]});
    for action in ["verify", "revoke-verification"] {
        let response = client
            .post(format!("/api/v1/device/bulk/{action}"))
            .json(&ids)
            .send()
            .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "action: {action}");
    }
    let plain_after = Device::find_by_id(pool, plain.id).await.unwrap().unwrap();
    assert_eq!(
        plain_after.verification,
        DeviceVerificationStatus::Unverified
    );

    for action in ["block", "delete"] {
        let response = client
            .post(format!("/api/v1/device/bulk/{action}"))
            .json(&ids)
            .send()
            .await;
        assert_eq!(response.status(), StatusCode::OK, "action: {action}");
    }
    assert!(Device::find_by_id(pool, plain.id).await.unwrap().is_none());
}

#[sqlx::test]
async fn test_users_display(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (mut client, client_state) = make_test_client(pool).await;

    client.login_user("hpotter", "pass123").await;
    let response = client.get("/api/v1/user-display").send().await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    client.login_user("admin", "pass123").await;
    let response = client.get("/api/v1/user-display").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await;
    let users = body.as_array().unwrap();
    assert!(users.contains(&json!({
        "id": client_state.test_user.id,
        "display": "Harry Potter",
    })));
}

#[sqlx::test]
async fn test_enable_device_of_disabled_user_fails(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (mut client, client_state) = make_test_client(pool).await;
    let pool = &client_state.pool;
    let mut gateway_rx = client_state.gateway_rx;

    let admin = User::find_by_username(pool, "admin")
        .await
        .unwrap()
        .unwrap();
    let mut active_owner_device = make_device(pool, "active-owner", admin.id).await;
    active_owner_device.state = DeviceState::Blocked;
    active_owner_device.save(pool).await.unwrap();
    let mut disabled_owner_device =
        make_device(pool, "disabled-owner", client_state.test_user.id).await;
    disabled_owner_device.state = DeviceState::Blocked;
    disabled_owner_device.save(pool).await.unwrap();
    let mut owner = disabled_owner_device.get_owner(pool).await.unwrap();
    owner.is_active = false;
    owner.save(pool).await.unwrap();

    client.login_user("admin", "pass123").await;
    client.drain_all_events();
    let response = client
        .post("/api/v1/device/bulk/enable")
        .json(&json!({"devices": [active_owner_device.id, disabled_owner_device.id]}))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    for id in [active_owner_device.id, disabled_owner_device.id] {
        let device = Device::find_by_id(pool, id).await.unwrap().unwrap();
        assert_eq!(device.state, DeviceState::Blocked);
    }
    assert!(client.drain_all_events().is_empty());
    while let Ok(command) = gateway_rx.try_recv() {
        assert!(!matches!(command, GatewayCommand::DeviceCreated(_)));
    }

    let response = client
        .post("/api/v1/device/bulk/enable")
        .json(&json!({"devices": [active_owner_device.id]}))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
}
