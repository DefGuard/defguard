use defguard_common::{
    db::{Id, models::WireguardNetwork},
    gateway_types::WireguardPeer,
    secret::SecretStringWrapper,
};
use sqlx::{PgConnection, query};

use crate::grpc::{should_prevent_mfa_location_usage, should_prevent_service_location_usage};

/// Get a list of all allowed peers for a given location
///
/// Each device is marked as allowed or not allowed in a given network,
/// which enables enforcing peer disconnect in MFA-protected networks.
///
/// If the location is a service location, only returns peers if enterprise features are enabled.
/// MFA-enabled locations only return peers backed by an active session with a runtime preshared key.
pub async fn get_location_allowed_peers(
    location: &WireguardNetwork<Id>,
    conn: &mut PgConnection,
) -> sqlx::Result<Vec<WireguardPeer>> {
    debug!("Fetching all allowed peers for location {}", location.id);

    if should_prevent_service_location_usage(location) {
        warn!(
            "Tried to use service location {} with disabled enterprise features. No clients will be allowed to connect.",
            location.name
        );
        return Ok(Vec::new());
    }

    if should_prevent_mfa_location_usage(&mut *conn, location).await? {
        warn!(
            "Location {} enforces an MFA policy above the active licence. No clients will be allowed to connect.",
            location.name
        );
        return Ok(Vec::new());
    }

    let has_postures = location.has_postures(&mut *conn).await?;
    if !location.mfa_enabled && !has_postures {
        let rows = query!(
            "SELECT d.wireguard_pubkey pubkey, \
                    d.preshared_key \"preshared_key: SecretStringWrapper\", \
                    ARRAY( \
                        SELECT host(ip) \
                        FROM unnest(wnd.wireguard_ips) AS ip \
                    ) \"allowed_ips!: Vec<String>\" \
                FROM wireguard_network_device wnd \
                JOIN device d ON wnd.device_id = d.id \
                JOIN \"user\" u ON d.user_id = u.id \
                WHERE wireguard_network_id = $1 \
                    AND d.configured \
                    AND d.state = 'enabled' \
                    AND u.is_active \
                ORDER BY d.id ASC",
            location.id,
        )
        .fetch_all(&mut *conn)
        .await?;

        return Ok(rows
            .into_iter()
            .map(|row| WireguardPeer {
                pubkey: row.pubkey,
                allowed_ips: row.allowed_ips,
                preshared_key: row.preshared_key,
                keepalive_interval: Some(location.keepalive_interval.cast_unsigned()),
            })
            .collect());
    }

    let rows = query!(
        "SELECT d.wireguard_pubkey pubkey, \
                active_session.preshared_key \"preshared_key!\", \
                ARRAY( \
                    SELECT host(ip) \
                    FROM unnest(wnd.wireguard_ips) AS ip \
                ) \"allowed_ips!: Vec<String>\" \
            FROM wireguard_network_device wnd \
            JOIN device d ON wnd.device_id = d.id \
            JOIN \"user\" u ON d.user_id = u.id \
            JOIN LATERAL ( \
                SELECT preshared_key \
                FROM vpn_client_session \
                WHERE location_id = wnd.wireguard_network_id \
                    AND device_id = wnd.device_id \
                    AND state IN ('new', 'connected') \
                    AND preshared_key IS NOT NULL \
                ORDER BY created_at DESC, id DESC \
                LIMIT 1 \
            ) active_session ON true \
            WHERE wireguard_network_id = $1 \
                AND d.configured \
                AND d.state = 'enabled' \
                AND u.is_active \
            ORDER BY d.id ASC",
        location.id,
    )
    .fetch_all(&mut *conn)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| WireguardPeer {
            pubkey: row.pubkey,
            allowed_ips: row.allowed_ips,
            preshared_key: Some(row.preshared_key.into()),
            keepalive_interval: Some(location.keepalive_interval.cast_unsigned()),
        })
        .collect())
}

#[cfg(test)]
mod test {
    use std::{net::IpAddr, str::FromStr};

    use chrono::Utc;
    use defguard_common::{
        db::{
            models::{
                Device, DeviceState, DeviceType, WireguardNetwork, device::WireguardNetworkDevice,
                user::User, vpn_client_session::VpnClientSession, wireguard::ServiceLocationMode,
            },
            setup_pool,
        },
        gateway_types::WireguardPeer,
        secret::SecretStringWrapper,
    };
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

    use crate::location_management::allowed_peers::get_location_allowed_peers;

    #[ignore]
    #[sqlx::test]
    async fn test_get_peers_service_location_modes(_: PgPoolOptions, options: PgConnectOptions) {
        let mut conn = setup_pool(options).await.acquire().await.unwrap();

        let user = User::new(
            "testuser",
            Some("password123"),
            "Test",
            "User",
            "test@example.com",
            None,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let device1 = Device::new(
            "device1".into(),
            "pubkey1".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let device2 = Device::new(
            "device2".into(),
            "pubkey2".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        // Normal location (service_location_mode = Disabled) should return peers
        let mut network_normal = WireguardNetwork::default()
            .try_set_address("10.1.1.1/24")
            .unwrap();
        network_normal.name = "normal-location".to_owned();
        network_normal.service_location_mode = ServiceLocationMode::Disabled;
        network_normal.mfa_enabled = false;
        let network_normal = network_normal.save(&mut *conn).await.unwrap();

        WireguardNetworkDevice::new(
            network_normal.id,
            device1.id,
            vec![IpAddr::from_str("10.1.1.2").unwrap()],
        )
        .insert(&mut *conn)
        .await
        .unwrap();

        let peers_normal = get_location_allowed_peers(&network_normal, &mut conn)
            .await
            .unwrap();
        assert_eq!(peers_normal.len(), 1, "Normal location should return peers");
        assert_eq!(peers_normal[0].pubkey, "pubkey1");

        // Service location with PreLogon mode returns peers when enterprise is enabled (test env default)
        let mut network_prelogon = WireguardNetwork::default()
            .try_set_address("10.2.1.1/24")
            .unwrap();
        network_prelogon.name = "prelogon-service-location".to_owned();
        network_prelogon.service_location_mode = ServiceLocationMode::PreLogon;
        network_prelogon.mfa_enabled = false;
        let network_prelogon = network_prelogon.save(&mut *conn).await.unwrap();

        WireguardNetworkDevice::new(
            network_prelogon.id,
            device2.id,
            vec![IpAddr::from_str("10.2.1.2").unwrap()],
        )
        .insert(&mut *conn)
        .await
        .unwrap();

        // PreLogon service location should return peers when enterprise is enabled
        let peers_prelogon = get_location_allowed_peers(&network_prelogon, &mut conn)
            .await
            .unwrap();
        assert_eq!(
            peers_prelogon.len(),
            1,
            "PreLogon service location should return peers when enterprise is enabled"
        );
        assert_eq!(peers_prelogon[0].pubkey, "pubkey2");

        // Service location with AlwaysOn mode also returns peers when enterprise is enabled
        let mut network_alwayson = WireguardNetwork::default()
            .try_set_address("10.3.1.1/24")
            .unwrap();
        network_alwayson.name = "alwayson-service-location".to_owned();
        network_alwayson.service_location_mode = ServiceLocationMode::AlwaysOn;
        network_alwayson.mfa_enabled = false;
        let network_alwayson = network_alwayson.save(&mut *conn).await.unwrap();

        let device3 = Device::new(
            "device3".into(),
            "pubkey3".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        WireguardNetworkDevice::new(
            network_alwayson.id,
            device3.id,
            vec![IpAddr::from_str("10.3.1.2").unwrap()],
        )
        .insert(&mut *conn)
        .await
        .unwrap();

        // AlwaysOn service location should return peers when enterprise is enabled
        let peers_alwayson = get_location_allowed_peers(&network_alwayson, &mut conn)
            .await
            .unwrap();
        assert_eq!(
            peers_alwayson.len(),
            1,
            "AlwaysOn service location should return peers when enterprise is enabled"
        );
        assert_eq!(peers_alwayson[0].pubkey, "pubkey3");
    }

    #[sqlx::test]
    async fn test_get_location_allowed_peers_skips_active_mfa_session_without_preshared_key(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let mut conn = setup_pool(options).await.acquire().await.unwrap();

        let user = User::new(
            "testuser",
            Some("password123"),
            "Test",
            "User",
            "test@example.com",
            None,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let device = Device::new(
            "device1".into(),
            "pubkey1".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let mut network = WireguardNetwork::default()
            .try_set_address("10.4.1.1/24")
            .unwrap();
        network.name = "mfa-location".to_owned();
        network.service_location_mode = ServiceLocationMode::Disabled;
        network.mfa_enabled = true;
        let network = network.save(&mut *conn).await.unwrap();

        let network_device = WireguardNetworkDevice::new(
            network.id,
            device.id,
            vec![IpAddr::from_str("10.4.1.2").unwrap()],
        );
        network_device.insert(&mut *conn).await.unwrap();

        VpnClientSession::new(network.id, user.id, device.id, None, false)
            .save(&mut *conn)
            .await
            .unwrap();

        let peers = get_location_allowed_peers(&network, &mut conn)
            .await
            .unwrap();

        assert_eq!(peers, [] as [WireguardPeer; 0]);
    }

    #[sqlx::test]
    async fn test_get_location_allowed_peers_keeps_non_mfa_peer_without_session_lookup_dependency(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let mut conn = setup_pool(options).await.acquire().await.unwrap();

        let user = User::new(
            "testuser",
            Some("password123"),
            "Test",
            "User",
            "test@example.com",
            None,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let device = Device::new(
            "device1".into(),
            "pubkey1".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let mut network = WireguardNetwork::default()
            .try_set_address("10.5.1.1/24")
            .unwrap();
        network.name = "non-mfa-location".to_owned();
        network.service_location_mode = ServiceLocationMode::Disabled;
        network.mfa_enabled = false;
        let network = network.save(&mut *conn).await.unwrap();

        let network_device = WireguardNetworkDevice::new(
            network.id,
            device.id,
            vec![IpAddr::from_str("10.5.1.2").unwrap()],
        );
        network_device.insert(&mut *conn).await.unwrap();

        let peers = get_location_allowed_peers(&network, &mut conn)
            .await
            .unwrap();

        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].pubkey, "pubkey1");
        assert_eq!(peers[0].preshared_key, None);
    }

    #[sqlx::test]
    async fn test_get_location_allowed_peers_includes_network_device_static_preshared_key(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let mut conn = setup_pool(options).await.acquire().await.unwrap();

        let user = User::new(
            "testuser",
            Some("password123"),
            "Test",
            "User",
            "test@example.com",
            None,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let mut network = WireguardNetwork::default()
            .try_set_address("10.5.1.1/24")
            .unwrap();
        network.name = "non-mfa-location".to_owned();
        network.service_location_mode = ServiceLocationMode::Disabled;
        network.mfa_enabled = false;
        let network = network.save(&mut *conn).await.unwrap();

        for (index, preshared_key) in [Some("static-psk"), None].into_iter().enumerate() {
            let device = Device::new(
                format!("network-device-{index}"),
                format!("pubkey-{index}"),
                user.id,
                DeviceType::Network,
                None,
                true,
            )
            .save(&mut *conn)
            .await
            .unwrap();
            device
                .set_preshared_key(&mut *conn, preshared_key.map(Into::into).as_ref())
                .await
                .unwrap();
            WireguardNetworkDevice::new(
                network.id,
                device.id,
                vec![IpAddr::from_str(&format!("10.5.1.{}", index + 2)).unwrap()],
            )
            .insert(&mut *conn)
            .await
            .unwrap();
        }

        let peers = get_location_allowed_peers(&network, &mut conn)
            .await
            .unwrap();

        assert_eq!(
            peers
                .iter()
                .map(|peer| (
                    peer.pubkey.as_str(),
                    peer.preshared_key
                        .as_ref()
                        .map(SecretStringWrapper::expose_secret)
                ))
                .collect::<Vec<_>>(),
            [("pubkey-0", Some("static-psk")), ("pubkey-1", None)]
        );
    }

    #[sqlx::test]
    async fn test_get_location_allowed_peers_includes_active_mfa_peers_with_session_preshared_key(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let mut conn = setup_pool(options).await.acquire().await.unwrap();

        let user = User::new(
            "testuser",
            Some("password123"),
            "Test",
            "User",
            "test@example.com",
            None,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let new_device = Device::new(
            "device-new".into(),
            "pubkey-new".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let connected_device = Device::new(
            "device-connected".into(),
            "pubkey-connected".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let mut network = WireguardNetwork::default()
            .try_set_address("10.6.1.1/24")
            .unwrap();
        network.name = "mfa-location-with-session-psk".to_owned();
        network.service_location_mode = ServiceLocationMode::Disabled;
        network.mfa_enabled = true;
        let network = network.save(&mut *conn).await.unwrap();

        WireguardNetworkDevice::new(
            network.id,
            new_device.id,
            vec![IpAddr::from_str("10.6.1.2").unwrap()],
        )
        .insert(&mut *conn)
        .await
        .unwrap();

        WireguardNetworkDevice::new(
            network.id,
            connected_device.id,
            vec![IpAddr::from_str("10.6.1.3").unwrap()],
        )
        .insert(&mut *conn)
        .await
        .unwrap();

        let mut new_session =
            VpnClientSession::new(network.id, user.id, new_device.id, None, false);
        new_session.preshared_key = Some("new-session-psk".to_owned().into());
        new_session.save(&mut *conn).await.unwrap();

        let mut connected_session = VpnClientSession::new(
            network.id,
            user.id,
            connected_device.id,
            Some(Utc::now().naive_utc()),
            false,
        );
        connected_session.preshared_key = Some("connected-session-psk".to_owned().into());
        connected_session.save(&mut *conn).await.unwrap();

        let peers = get_location_allowed_peers(&network, &mut conn)
            .await
            .unwrap();

        assert_eq!(peers.len(), 2);
        assert_eq!(
            peers
                .iter()
                .map(|peer| {
                    (
                        peer.pubkey.as_str(),
                        peer.preshared_key
                            .as_ref()
                            .map(SecretStringWrapper::expose_secret),
                    )
                })
                .collect::<Vec<_>>(),
            vec![
                ("pubkey-new", Some("new-session-psk")),
                ("pubkey-connected", Some("connected-session-psk")),
            ]
        );
    }

    #[sqlx::test]
    async fn test_get_location_allowed_peers_skips_blocked_devices(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let mut conn = setup_pool(options).await.acquire().await.unwrap();

        let user = User::new(
            "testuser",
            Some("password123"),
            "Test",
            "User",
            "test@example.com",
            None,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let enabled_device = Device::new(
            "device-enabled".into(),
            "pubkey-enabled".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();

        let mut blocked_device = Device::new(
            "device-blocked".into(),
            "pubkey-blocked".into(),
            user.id,
            DeviceType::User,
            None,
            true,
        )
        .save(&mut *conn)
        .await
        .unwrap();
        blocked_device.state = DeviceState::Blocked;
        blocked_device.save(&mut *conn).await.unwrap();

        for (address, device_ips, mfa_enabled) in [
            ("10.7.1.1/24", ["10.7.1.2", "10.7.1.3"], false),
            ("10.8.1.1/24", ["10.8.1.2", "10.8.1.3"], true),
        ] {
            let mut network = WireguardNetwork::default()
                .try_set_address(address)
                .unwrap();
            network.name = format!("location-mfa-{mfa_enabled}");
            network.service_location_mode = ServiceLocationMode::Disabled;
            network.mfa_enabled = mfa_enabled;
            let network = network.save(&mut *conn).await.unwrap();

            for (device, ip) in [&enabled_device, &blocked_device]
                .into_iter()
                .zip(device_ips)
            {
                WireguardNetworkDevice::new(
                    network.id,
                    device.id,
                    vec![IpAddr::from_str(ip).unwrap()],
                )
                .insert(&mut *conn)
                .await
                .unwrap();

                let mut session = VpnClientSession::new(
                    network.id,
                    user.id,
                    device.id,
                    Some(Utc::now().naive_utc()),
                    false,
                );
                session.preshared_key = Some(format!("psk-{}", device.id).into());
                session.save(&mut *conn).await.unwrap();
            }

            let peers = get_location_allowed_peers(&network, &mut conn)
                .await
                .unwrap();

            assert_eq!(peers.len(), 1, "mfa_enabled: {mfa_enabled}");
            assert_eq!(peers[0].pubkey, "pubkey-enabled");
        }
    }
}
