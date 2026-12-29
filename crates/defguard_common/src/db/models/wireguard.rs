use std::{
    collections::{HashMap, HashSet},
    fmt,
    iter::zip,
    net::{IpAddr, Ipv4Addr},
};

use base64::prelude::{BASE64_STANDARD, Engine};
use ipnetwork::{IpNetwork, IpNetworkError, NetworkSize};
use model_derive::Model;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgExecutor, PgPool, Type, query, query_as, query_scalar};
use thiserror::Error;
use time::{Duration, PrimitiveDateTime};
use tracing::{debug, info};
use x25519_dalek::{PublicKey, StaticSecret};

use super::{
    ModelError,
    device::{Device, DeviceError, DeviceType, WireguardNetworkDevice},
    group::{Group, Permission},
    user::User,
};
use crate::{
    datetime::now_utc,
    db::{
        Id, NoId,
        models::{
            vpn_client_session::{VpnClientSession, VpnClientSessionState},
            vpn_session_stats::{VpnSessionStats, endpoint_without_port},
        },
    },
    types::user_info::UserInfo,
};

pub const DEFAULT_KEEPALIVE_INTERVAL: i32 = 25;
pub const DEFAULT_DISCONNECT_THRESHOLD: i32 = 300;
/// Default MTU for WireGuard interfaces.
pub const DEFAULT_WIREGUARD_MTU: i32 = 1420; // TODO: use u32 once sqlx supports unsigned integers.
/// RFC 791
pub const MIN_MTU_IPV4: i32 = 576;
/// RFC 8200
pub const MIN_MTU_IPV6: i32 = 1280;
const DEFAULT_FWMARK: i64 = 0; // Zero means: don't use firewall mark.

/// IPv6 minimum applies if any address is IPv6.
#[must_use]
pub fn min_mtu(addresses: &[IpNetwork]) -> i32 {
    if addresses.iter().any(IpNetwork::is_ipv6) {
        MIN_MTU_IPV6
    } else {
        MIN_MTU_IPV4
    }
}

// Used in process of importing network from WireGuard config.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MappedDevice {
    pub user_id: Id,
    pub name: String,
    pub wireguard_pubkey: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    pub wireguard_ips: Vec<IpAddr>,
}

pub const WIREGUARD_MAX_HANDSHAKE: Duration = Duration::minutes(8);
pub const PEER_STATS_LIMIT: i64 = 6 * 60;

/// Defines datetime aggregation levels
pub enum DateTimeAggregation {
    Hour,
    Minute,
}

impl DateTimeAggregation {
    /// Returns database format string for given aggregation variant
    fn fstring(&self) -> &str {
        match self {
            Self::Hour => "hour",
            Self::Minute => "minute",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize, Type)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sqlx(type_name = "location_mfa_mode", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum LocationMfaMode {
    #[default]
    Disabled,
    Internal,
    External,
}

impl fmt::Display for LocationMfaMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Disabled => "MFA disabled",
            Self::Internal => "Internal MFA",
            Self::External => "External MFA",
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize, Type)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[sqlx(type_name = "service_location_mode", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum ServiceLocationMode {
    #[default]
    Disabled,
    PreLogon,
    AlwaysOn,
}

/// Stores the configuration required to set up a WireGuard network.
#[derive(Clone, Deserialize, Eq, Hash, Model, PartialEq, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[table(wireguard_network)]
pub struct WireguardNetwork<I = NoId> {
    #[cfg_attr(feature = "openapi", schema(value_type = i64))]
    pub id: I,
    pub name: String,
    #[model(ref)]
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    address: Vec<IpNetwork>,
    pub port: i32, // Should be u16
    pub pubkey: String,
    #[serde(default, skip_serializing)]
    pub prvkey: String,
    pub endpoint: String,
    pub dns: Option<String>,
    pub mtu: i32,    // Should be u32, but sqlx won't allow that.
    pub fwmark: i64, // Should be u32, but sqlx won't allow that.
    /// If set, force MTU on Defguard Client.
    pub client_mtu: Option<i32>, // Should be Option<u32>, but sqlx won't allow that.
    #[model(ref)]
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    pub allowed_ips: Vec<IpNetwork>,
    pub allow_all_groups: bool,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub connected_at: Option<PrimitiveDateTime>,
    pub acl_enabled: bool,
    pub acl_default_allow: bool,
    pub allowed_ips_from_acl: bool,
    pub keepalive_interval: i32,
    pub peer_disconnect_threshold: i32,
    pub mfa_enabled: bool,
    #[model(enum)]
    pub service_location_mode: ServiceLocationMode,
    /// Store connection events reported by this location's Gateways.
    #[serde(default)]
    pub connection_monitoring: bool,
}

/// Client MTU for members of the listed groups.
#[derive(Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupClientMtu {
    pub client_mtu: i32, // Should be u32, but sqlx won't allow that.
    pub group_ids: Vec<Id>,
}

impl fmt::Display for WireguardNetwork<NoId> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

impl fmt::Display for WireguardNetwork<Id> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[ID {}] {}", self.id, self.name)
    }
}

impl fmt::Debug for WireguardNetwork<Id> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireguardNetwork")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("address", &self.address)
            .field("port", &self.port)
            .field("pubkey", &self.pubkey)
            .field("prvkey", &"***")
            .field("endpoint", &self.endpoint)
            .field("dns", &self.dns)
            .field("allowed_ips", &self.allowed_ips)
            .field("allow_all_groups", &self.allow_all_groups)
            .field("connected_at", &self.connected_at)
            .field("acl_enabled", &self.acl_enabled)
            .field("acl_default_allow", &self.acl_default_allow)
            .field("allowed_ips_from_acl", &self.allowed_ips_from_acl)
            .field("keepalive_interval", &self.keepalive_interval)
            .field("peer_disconnect_threshold", &self.peer_disconnect_threshold)
            .field("service_location_mode", &self.service_location_mode)
            .field("connection_monitoring", &self.connection_monitoring)
            .finish()
    }
}

#[derive(Debug, Error)]
pub enum WireguardNetworkError {
    #[error(
        "The network is too small to accommodate all devices allowed in this location (network capacity: {network_size}, devices: {device_count}). Use a larger network or change allowed groups."
    )]
    NetworkTooSmall {
        network_size: usize,
        device_count: usize,
    },
    #[error(transparent)]
    IpNetworkError(#[from] IpNetworkError),
    #[error("Database error")]
    DbError(#[from] sqlx::Error),
    #[error("Model error")]
    ModelError(#[from] ModelError),
    #[error("Unexpected error: {0}")]
    Unexpected(String),
    #[error("Invalid device pubkey: {0}")]
    InvalidDevicePubkey(String),
    #[error("Device {0} not allowed in network")]
    DeviceNotAllowed(String),
    #[error("Device error")]
    DeviceError(#[from] DeviceError),
}

#[derive(Debug, Error)]
pub enum NetworkAddressError {
    #[error(
        "Location {0} has no network that could contain IP address {1}, available networks: {2:?}"
    )]
    NoContainingNetwork(String, IpAddr, Vec<IpNetwork>),
    #[error("IP address {1} is reserved for Gateway in location {0}")]
    ReservedForGateway(String, IpAddr),
    #[error("IP address {1} is network broadcast address in location {0}")]
    IsBroadcastAddress(String, IpAddr),
    #[error("IP address {1} is network address in location {0}")]
    IsNetworkAddress(String, IpAddr),
    #[error("IP address {1} is already assigned in location {0}")]
    AddressAlreadyAssigned(String, IpAddr),
    #[error(transparent)]
    DbError(#[from] sqlx::Error),
}

impl WireguardNetwork {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new<V>(
        name: String,
        port: i32,
        endpoint: String,
        dns: Option<String>,
        allowed_ips: V,
        allow_all_groups: bool,
        acl_enabled: bool,
        acl_default_allow: bool,
        allowed_ips_from_acl: bool,
        mfa_enabled: bool,
        service_location_mode: ServiceLocationMode,
    ) -> Self
    where
        V: Into<Vec<IpNetwork>>,
    {
        let prvkey = StaticSecret::random();
        let pubkey = PublicKey::from(&prvkey);
        Self {
            id: NoId,
            name,
            address: Vec::new(),
            port,
            pubkey: BASE64_STANDARD.encode(pubkey.to_bytes()),
            prvkey: BASE64_STANDARD.encode(prvkey.to_bytes()),
            endpoint,
            dns,
            mtu: DEFAULT_WIREGUARD_MTU,
            fwmark: DEFAULT_FWMARK,
            client_mtu: None,
            allowed_ips: allowed_ips.into(),
            allow_all_groups,
            connected_at: None,
            keepalive_interval: DEFAULT_KEEPALIVE_INTERVAL,
            peer_disconnect_threshold: DEFAULT_DISCONNECT_THRESHOLD,
            acl_enabled,
            acl_default_allow,
            allowed_ips_from_acl,
            mfa_enabled,
            service_location_mode,
            connection_monitoring: false,
        }
    }
}

impl<I> WireguardNetwork<I> {
    /// Returns `true` if this location is configured as a service location.
    #[must_use]
    pub fn is_service_location(&self) -> bool {
        self.service_location_mode != ServiceLocationMode::Disabled
    }

    /// Returns `true` if a license change requires resending this location's full gateway config.
    #[must_use]
    pub fn has_license_gated_config(&self) -> bool {
        self.mfa_enabled || self.is_service_location() || self.connection_monitoring
    }

    /// Address list getter.
    pub fn address(&self) -> &[IpNetwork] {
        self.address.as_slice()
    }

    /// Address list setter.
    pub fn set_address<V>(mut self, address: V) -> Result<Self, IpNetworkError>
    where
        V: Into<Vec<IpNetwork>>,
    {
        let address = address.into();
        for addr in &address {
            if addr.prefix() == 0 {
                return Err(IpNetworkError::InvalidAddr("prefix is zero".into()));
            }
            let ip = addr.ip();
            if ip == addr.network() {
                return Err(IpNetworkError::InvalidAddr("address is network".into()));
            }
            if ip == addr.broadcast() {
                return Err(IpNetworkError::InvalidAddr("address is broadcast".into()));
            }
        }
        self.address = address;

        Ok(self)
    }

    /// Try to set `address` from comma-separated string of addresses.
    pub fn try_set_address(self, address: &str) -> Result<Self, IpNetworkError> {
        let mut parsed_addresses = Vec::new();
        for addr_str in address.split(',') {
            let addr = addr_str.trim().parse::<IpNetwork>()?;
            parsed_addresses.push(addr);
        }
        if parsed_addresses.is_empty() {
            Err(IpNetworkError::InvalidAddr("empty address".into()))
        } else {
            self.set_address(parsed_addresses)
        }
    }

    /// Check if a given number of devices can fit in the networks used by this location.
    ///
    /// The overhead of reserved addresses is computed per-subnet based on address family:
    /// - IPv4: +3 (network address + broadcast address + gateway)
    /// - IPv6: +2 (network address + gateway; IPv6 has no broadcast address)
    pub fn validate_network_size(&self, device_count: usize) -> Result<(), WireguardNetworkError> {
        debug!("Checking if {device_count} devices can fit in networks used by this location");
        // If a given location uses multiple subnets, validate devices can fit them all.
        for subnet in &self.address {
            debug!("Checking if {device_count} devices can fit in network {subnet}");
            match subnet.size() {
                NetworkSize::V4(size) => {
                    // +3: network address, broadcast address, gateway
                    let count = (device_count + 3) as u32;
                    if count > size {
                        return Err(WireguardNetworkError::NetworkTooSmall {
                            network_size: size.saturating_sub(3) as usize,
                            device_count,
                        });
                    }
                }
                NetworkSize::V6(size) => {
                    // +2: network address, gateway (IPv6 has no broadcast)
                    let count = (device_count + 2) as u128;
                    if count > size {
                        return Err(WireguardNetworkError::NetworkTooSmall {
                            network_size: size.saturating_sub(2) as usize,
                            device_count,
                        });
                    }
                }
            }
        }

        Ok(())
    }
}

impl WireguardNetwork<Id> {
    /// Try to find `WireguardNetwork` with the given name.
    pub async fn find_by_name<'e, E>(executor: E, name: &str) -> sqlx::Result<Option<Vec<Self>>>
    where
        E: PgExecutor<'e>,
    {
        let networks = query_as!(
            Self,
            "SELECT id, name, address, port, pubkey, prvkey, endpoint, dns, mtu, fwmark, \
            client_mtu, allowed_ips, allow_all_groups, connected_at, keepalive_interval, \
            peer_disconnect_threshold, acl_enabled, acl_default_allow, \
            allowed_ips_from_acl, \
            mfa_enabled \"mfa_enabled!: bool\", \
            service_location_mode \"service_location_mode: ServiceLocationMode\", \
            connection_monitoring \
            FROM wireguard_network WHERE name = $1",
            name
        )
        .fetch_all(executor)
        .await?;

        if networks.is_empty() {
            return Ok(None);
        }

        Ok(Some(networks))
    }

    /// Gets all networks of the network device.
    pub async fn find_network_device_networks<'e, E>(
        executor: E,
        device_id: Id,
    ) -> sqlx::Result<Vec<Self>>
    where
        E: PgExecutor<'e>,
    {
        query_as!(
            Self,
            "SELECT id, name, address, port, pubkey, prvkey, endpoint, dns, mtu, fwmark, \
            client_mtu, allowed_ips, allow_all_groups, connected_at,  keepalive_interval, \
            peer_disconnect_threshold, acl_enabled, acl_default_allow, \
            allowed_ips_from_acl, \
            mfa_enabled \"mfa_enabled!: bool\", \
            service_location_mode \"service_location_mode: ServiceLocationMode\", \
            connection_monitoring \
            FROM wireguard_network WHERE id IN \
            (SELECT wireguard_network_id FROM wireguard_network_device \
            WHERE device_id = $1 ORDER BY id LIMIT 1)",
            device_id
        )
        .fetch_all(executor)
        .await
    }

    /// Gets all non-MFA locations a user device is allowed to access.
    /// Locations requiring MFA (Internal/External) are excluded — their connections
    /// are managed by the defguard client and cannot be represented as a static config.
    pub async fn find_user_device_networks<'e, E>(
        executor: E,
        device_id: Id,
    ) -> sqlx::Result<Vec<Self>>
    where
        E: PgExecutor<'e>,
    {
        query_as!(
            Self,
            "SELECT id, name, address, port, pubkey, prvkey, endpoint, dns, mtu, fwmark, \
            client_mtu, allowed_ips, allow_all_groups, connected_at,  keepalive_interval, \
            peer_disconnect_threshold, acl_enabled, acl_default_allow, \
            allowed_ips_from_acl, \
            mfa_enabled \"mfa_enabled!: bool\", \
            service_location_mode \"service_location_mode: ServiceLocationMode\", \
            connection_monitoring \
            FROM wireguard_network WHERE id IN \
            (SELECT wireguard_network_id FROM wireguard_network_device \
            WHERE device_id = $1) \
            AND NOT mfa_enabled",
            device_id
        )
        .fetch_all(executor)
        .await
    }

    /// Find all for a given rule `Id`.
    pub async fn all_for_rule<'e, E>(executor: E, rule_id: Id) -> sqlx::Result<Vec<Self>>
    where
        E: PgExecutor<'e>,
    {
        query_as!(
            Self,
            "SELECT n.id, name, address, port, pubkey, prvkey, endpoint, dns, mtu, fwmark, \
            client_mtu, allowed_ips, allow_all_groups, connected_at, keepalive_interval, \
            peer_disconnect_threshold, acl_enabled, acl_default_allow, \
            allowed_ips_from_acl, \
            mfa_enabled \"mfa_enabled!: bool\", \
            service_location_mode \"service_location_mode: ServiceLocationMode\", \
            connection_monitoring \
            FROM aclrulenetwork r \
            JOIN wireguard_network n ON n.id = r.network_id \
            WHERE r.rule_id = $1",
            rule_id,
        )
        .fetch_all(executor)
        .await
    }

    /// Get a list of all devices belonging to active users in allowed groups.
    /// Admin users should always be allowed to access a network.
    /// Note: Doesn't check if the devices are really in the network.
    ///
    /// For a single device, use [`Self::is_device_allowed_in_network`] instead of
    /// fetching this whole list.
    pub async fn get_allowed_devices(
        &self,
        transaction: &mut PgConnection,
    ) -> Result<Vec<Device<Id>>, ModelError> {
        debug!("Fetching all allowed devices for network {self}");
        if self.allow_all_groups {
            return query_as!(
                Device,
                "SELECT d.id, d.name, d.wireguard_pubkey, d.user_id, d.created, d.description, \
                d.device_type \"device_type: DeviceType\", configured, d.attestation_status \"attestation_status: _\", d.attested_at, d.state \"state: _\", d.verification \"verification: _\" \
                FROM device d \
                JOIN \"user\" u ON d.user_id = u.id \
                WHERE u.is_active \
                AND d.device_type = 'user'::device_type \
                ORDER BY d.id ASC",
            )
            .fetch_all(&mut *transaction)
            .await
            .map_err(Into::into);
        }

        let allowed_groups = self.get_allowed_groups(&mut *transaction).await?;
        let devices = query_as!(
            Device,
            "SELECT DISTINCT ON (d.id) d.id, d.name, d.wireguard_pubkey, d.user_id, d.created, \
                d.description, d.device_type \"device_type: DeviceType\", configured, d.attestation_status \"attestation_status: _\", d.attested_at, d.state \"state: _\", d.verification \"verification: _\"
                FROM device d \
                JOIN \"user\" u ON d.user_id = u.id \
                JOIN group_user gu ON u.id = gu.user_id \
                JOIN \"group\" g ON gu.group_id = g.id \
                WHERE g.\"name\" IN (SELECT * FROM UNNEST($1::text[])) \
                AND u.is_active \
                AND d.device_type = 'user'::device_type \
                ORDER BY d.id ASC",
            &allowed_groups,
        )
        .fetch_all(&mut *transaction)
        .await?;
        Ok(devices)
    }

    /// Checks if a single device is allowed in this network: its user must be active
    /// and, unless the network allows all groups, a member of one of its allowed groups.
    pub async fn is_device_allowed_in_network(
        &self,
        conn: &mut PgConnection,
        device: &Device<Id>,
    ) -> Result<bool, ModelError> {
        if device.device_type != DeviceType::User {
            return Ok(false);
        }
        if self.allow_all_groups {
            let allowed = query_scalar!(
                "SELECT EXISTS(SELECT 1 FROM \"user\" u WHERE u.id = $1 AND u.is_active)",
                device.user_id
            )
            .fetch_one(&mut *conn)
            .await?;
            return Ok(allowed.unwrap_or(false));
        }

        let allowed_groups = self.get_allowed_groups(&mut *conn).await?;
        let allowed = query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM \"user\" u \
                JOIN group_user gu ON gu.user_id = u.id \
                JOIN \"group\" g ON gu.group_id = g.id \
                WHERE u.id = $1 \
                AND u.is_active \
                AND g.\"name\" IN (SELECT * FROM UNNEST($2::text[])))",
            device.user_id,
            &allowed_groups
        )
        .fetch_one(&mut *conn)
        .await?;
        Ok(allowed.unwrap_or(false))
    }

    /// Get a list of devices belonging to a user which are also in the network's allowed groups.
    /// Admin users should always be allowed to access a network.
    /// Note: Doesn't check if the devices are really in the network.
    pub async fn get_allowed_devices_for_user(
        &self,
        transaction: &mut PgConnection,
        user_id: Id,
    ) -> Result<Vec<Device<Id>>, DeviceError> {
        debug!("Fetching all allowed devices for network {self}, user ID {user_id}");
        if self.allow_all_groups {
            return query_as!(
                Device,
                "SELECT d.id, d.name, d.wireguard_pubkey, d.user_id, d.created, d.description, \
                d.device_type \"device_type: DeviceType\", configured, d.attestation_status \"attestation_status: _\", d.attested_at, d.state \"state: _\", d.verification \"verification: _\" \
                FROM device d \
                JOIN \"user\" u ON d.user_id = u.id \
                WHERE u.is_active \
                AND d.device_type = 'user'::device_type \
                AND d.user_id = $1 \
                ORDER BY d.id ASC",
                user_id
            )
            .fetch_all(&mut *transaction)
            .await
            .map_err(Into::into);
        }

        let allowed_groups = self.get_allowed_groups(&mut *transaction).await?;
        let devices = query_as!(
            Device,
            "SELECT DISTINCT ON (d.id) d.id, d.name, d.wireguard_pubkey, d.user_id, d.created, \
                d.description, d.device_type \"device_type: DeviceType\", configured, d.attestation_status \"attestation_status: _\", d.attested_at, d.state \"state: _\", d.verification \"verification: _\"
                FROM device d \
                JOIN \"user\" u ON d.user_id = u.id \
                JOIN group_user gu ON u.id = gu.user_id \
                JOIN \"group\" g ON gu.group_id = g.id \
                WHERE g.\"name\" IN (SELECT * FROM UNNEST($1::text[])) \
                AND u.is_active \
                AND d.device_type = 'user'::device_type \
                AND d.user_id = $2 \
                ORDER BY d.id ASC",
            &allowed_groups,
            user_id
        )
        .fetch_all(&mut *transaction)
        .await?;

        Ok(devices)
    }

    /// Generate network IPs for all existing devices
    /// If `allowed_groups` is set, devices should be filtered accordingly
    pub async fn add_all_allowed_devices(
        &self,
        transaction: &mut PgConnection,
    ) -> Result<(), DeviceError> {
        info!(
            "Assigning IPs in network {} for all existing devices ",
            self
        );
        let mut used_ips = self.all_used_ip_addresses(&mut *transaction).await?;
        let devices = self.get_allowed_devices(&mut *transaction).await?;
        for device in devices {
            let wireguard_network_device = device
                .assign_next_network_ip(&mut *transaction, self, &used_ips, None, None)
                .await?;
            used_ips.extend(wireguard_network_device.wireguard_ips);
        }
        Ok(())
    }

    /// Generate network IPs for a device if it's allowed in network
    pub async fn add_device_to_network(
        &self,
        conn: &mut PgConnection,
        device: &Device<Id>,
        reserved_ips: Option<&[IpAddr]>,
    ) -> Result<WireguardNetworkDevice, WireguardNetworkError> {
        info!("Assigning IP in network {self} for {device}");
        let allowed = self
            .is_device_allowed_in_network(&mut *conn, device)
            .await?;

        if allowed {
            let used_ips = self.all_used_ip_addresses(&mut *conn).await?;
            let wireguard_network_device = device
                .assign_next_network_ip(&mut *conn, self, &used_ips, reserved_ips, None)
                .await?;
            Ok(wireguard_network_device)
        } else {
            info!("Device {device} not allowed in network {self}");
            Err(WireguardNetworkError::DeviceNotAllowed(device.to_string()))
        }
    }

    /// Checks if all device addresses are contained in at least one of the network addresses
    #[must_use]
    pub fn contains_all(&self, addresses: &[IpAddr]) -> bool {
        addresses
            .iter()
            .all(|addr| self.address.iter().any(|net| net.contains(*addr)))
    }

    /// Finds [`IpNetwork`] containing given [`IpAddr`]
    #[must_use]
    pub fn get_containing_network(&self, addr: IpAddr) -> Option<IpNetwork> {
        self.address.iter().find(|net| net.contains(addr)).copied()
    }

    /// Update `connected_at` to the current time and save it to the database.
    pub async fn touch_connected<'e, E>(&mut self, executor: E) -> sqlx::Result<()>
    where
        E: PgExecutor<'e>,
    {
        self.connected_at = Some(now_utc());
        query!(
            "UPDATE wireguard_network SET connected_at = $2 WHERE name = $1",
            self.name,
            self.connected_at
        )
        .execute(executor)
        .await?;

        Ok(())
    }

    /// Retrieves stats for specified devices
    pub(crate) async fn device_stats(
        &self,
        conn: &PgPool,
        devices: &[Device<Id>],
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
    ) -> sqlx::Result<Vec<WireguardDeviceStatsRow>> {
        if devices.is_empty() {
            return Ok(Vec::new());
        }

        let device_ids = devices.iter().map(|d| d.id).collect::<Vec<Id>>();

        let stats = query_as!(
            WireguardDeviceTransferRow,
            "SELECT s.device_id, date_trunc($1, collected_at) \"collected_at!: PrimitiveDateTime\", \
            CAST(sum(download_diff) AS bigint) \"download!\", \
            CAST(sum(upload_diff) AS bigint) \"upload!\" \
			FROM vpn_session_stats \
            INNER JOIN vpn_client_session s ON session_id = s.id \
            WHERE s.device_id = ANY($2) AND collected_at >= $3 AND s.location_id = $4  \
            GROUP BY device_id, collected_at \
            ORDER BY device_id, collected_at",
            aggregation.fstring(),
            &device_ids,
            from,
            self.id,
        )
        .fetch_all(conn)
        .await?;

        // split into separate stats for each device
        let mut device_stats: HashMap<Id, Vec<WireguardDeviceTransferRow>> =
            stats.into_iter().fold(HashMap::new(), |mut acc, item| {
                acc.entry(item.device_id).or_default().push(item);
                acc
            });

        let mut result = Vec::new();
        for device in devices {
            // get public IP from latest session stats
            let maybe_latest_stats =
                VpnSessionStats::fetch_latest_for_device(conn, device.id, self.id).await?;
            let public_ip = maybe_latest_stats
                .as_ref()
                .and_then(VpnSessionStats::endpoint_without_port);

            let wireguard_ips = if let Some(device_config) =
                WireguardNetworkDevice::find(conn, self.id, self.id).await?
            {
                device_config
                    .wireguard_ips
                    .iter()
                    .map(ToString::to_string)
                    .collect()
            } else {
                Vec::new()
            };

            result.push(WireguardDeviceStatsRow {
                id: device.id,
                user_id: device.user_id,
                name: device.name.clone(),
                wireguard_ips,
                public_ip,
                connected_at: device.last_connected_at(conn, self.id).await?,
                // Filter stats for this device
                stats: device_stats.remove(&device.id).unwrap_or_default(),
            });
        }
        Ok(result)
    }

    pub async fn distinct_device_stats(
        &self,
        conn: &PgPool,
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
        device_type: DeviceType,
    ) -> sqlx::Result<Vec<WireguardDeviceStatsRow>> {
        // Retrieve currently connected devices from database
        let devices = query_as!(
            Device,
            "SELECT DISTINCT ON (d.id) d.id, d.name, d.wireguard_pubkey, d.user_id, d.created, \
            d.description, d.device_type \"device_type: DeviceType\", d.configured, d.attestation_status \"attestation_status: _\", d.attested_at, d.state \"state: _\", d.verification \"verification: _\" \
            FROM device d JOIN vpn_client_session s ON d.id = s.device_id \
            WHERE s.state = 'connected' AND s.location_id = $1 \
            AND d.device_type = $2",
            self.id,
            &device_type as &DeviceType,
        )
        .fetch_all(conn)
        .await?;

        // Retrieve data series for all active devices and assign them to users
        self.device_stats(conn, &devices, from, aggregation).await
    }

    /// Retrieves network stats grouped by currently active users since `from` timestamp.
    pub async fn user_stats(
        &self,
        conn: &PgPool,
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
    ) -> sqlx::Result<Vec<WireguardUserStatsRow>> {
        let mut user_map: HashMap<Id, Vec<WireguardDeviceStatsRow>> = HashMap::new();

        // Retrieve data series for all active devices and assign them to users
        let device_stats = self
            .distinct_device_stats(conn, from, aggregation, DeviceType::User)
            .await?;
        for stats in device_stats {
            user_map.entry(stats.user_id).or_default().push(stats);
        }

        // Reshape final result
        let mut stats = Vec::new();
        for u in user_map {
            let user = User::find_by_id(conn, u.0)
                .await?
                .ok_or(sqlx::Error::RowNotFound)?;
            stats.push(WireguardUserStatsRow {
                user: UserInfo::from_user(conn, user, false).await?,
                devices: u.1.clone(),
            });
        }

        Ok(stats)
    }

    /// Retrieves network stats for currently active users since `from` timestamp.
    pub async fn connected_users_stats(
        &self,
        conn: &PgPool,
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
        limit: u32,
        offset: u32,
    ) -> sqlx::Result<(Vec<LocationConnectedUserStats>, u32)> {
        // helper struct used to fetch connected users from the DB
        struct ConnectedUserRow {
            user_id: Id,
            first_name: String,
            last_name: String,
            connected_devices_count: i64,
            connected_at: PrimitiveDateTime,
            wireguard_ips: Vec<IpAddr>,
            endpoint: String,
        }

        // fetch currently connected users
        let connected_users = query_as!(
            ConnectedUserRow,
            "SELECT DISTINCT ON (vcs.user_id) vcs.user_id, u.first_name, u.last_name, vcs.connected_at \"connected_at!\", \
				wnd.wireguard_ips \"wireguard_ips: Vec<IpAddr>\", ss.endpoint, \
				(SELECT COUNT(DISTINCT s.device_id) \
					FROM vpn_client_session s \
					JOIN device d2 ON d2.id = s.device_id \
					WHERE s.user_id = vcs.user_id \
						AND s.location_id = vcs.location_id \
						AND s.state = 'connected' \
						AND d2.device_type = 'user') \"connected_devices_count!\" \
            FROM vpn_client_session vcs \
			JOIN LATERAL ( \
				SELECT endpoint \
				FROM vpn_session_stats \
				WHERE session_id = vcs.id \
				ORDER BY collected_at DESC \
				LIMIT 1 \
			) ss ON true \
            JOIN \"user\" u ON vcs.user_id = u.id \
            JOIN device d ON vcs.device_id = d.id \
            JOIN wireguard_network_device wnd ON vcs.device_id = wnd.device_id AND vcs.location_id = wnd.wireguard_network_id \
            WHERE vcs.location_id = $1 AND vcs.state = 'connected' AND d.device_type = 'user' \
            ORDER BY vcs.user_id, vcs.connected_at ASC \
            LIMIT $2 OFFSET $3",
            self.id,
            i64::from(limit),
            i64::from(offset)
        )
        .fetch_all(conn)
        .await?;

        // fetch traffic stats for each user
        let mut page_result = Vec::new();
        for user in connected_users {
            let full_name = format!("{} {}", user.first_name, user.last_name);

            // fetch transfer stats for all active sessions for this user within specified time window
            let stats = query_as!(
                WireguardStatsRow,
                "SELECT \
                    date_trunc($1, collected_at) \"collected_at: PrimitiveDateTime\", \
                    CAST(SUM(upload_diff) AS bigint) upload, \
                    CAST(SUM(download_diff) AS bigint) download \
                FROM vpn_session_stats \
                JOIN vpn_client_session s ON session_id = s.id \
                JOIN device d ON s.device_id = d.id \
                WHERE s.user_id = $2 \
                    AND s.location_id = $3 \
                    AND s.state = 'connected' \
                    AND d.device_type = 'user' \
                    AND collected_at >= $4 \
                GROUP BY 1 \
                ORDER BY 1 \
                LIMIT $5",
                aggregation.fstring(),
                user.user_id,
                self.id,
                from,
                PEER_STATS_LIMIT,
            )
            .fetch_all(conn)
            .await?;

            let total_upload: i64 = stats.iter().filter_map(|s| s.upload).sum();
            let total_download: i64 = stats.iter().filter_map(|s| s.download).sum();

            let connected_user = LocationConnectedUserStats {
                user_id: user.user_id,
                first_name: user.first_name,
                last_name: user.last_name,
                full_name,
                connected_devices_count: user.connected_devices_count as u16,
                public_ip: endpoint_without_port(&user.endpoint).unwrap_or_default(),
                vpn_ips: user.wireguard_ips,
                connected_at: user.connected_at,
                total_upload,
                total_download,
                stats,
            };

            page_result.push(connected_user);
        }

        // fetch total item count
        let total_items: i64 = query_scalar!(
            "SELECT COUNT(DISTINCT vcs.user_id) \
            FROM vpn_client_session vcs \
            JOIN device d ON vcs.device_id = d.id \
            WHERE vcs.location_id = $1 AND vcs.state = 'connected' AND d.device_type = 'user'",
            self.id,
        )
        .fetch_one(conn)
        .await?
        .unwrap_or(0);

        Ok((page_result, total_items as u32))
    }

    /// Retrieves network stats for currently connected network devices since `from` timestamp.
    pub async fn connected_network_devices_stats(
        &self,
        conn: &PgPool,
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
        page: u32,
        page_size: u32,
    ) -> sqlx::Result<(Vec<LocationConnectedNetworkDevice>, u32)> {
        // helper struct used to fetch connected network devices from the DB
        struct ConnectedNetworkDeviceRow {
            device_id: Id,
            device_name: String,
            connected_at: PrimitiveDateTime,
            wireguard_ips: Vec<IpAddr>,
            endpoint: String,
        }
        let limit = page_size;
        let offset = (page - 1) * page_size;

        // fetch currently connected network devices
        let connected_devices = query_as!(
            ConnectedNetworkDeviceRow,
            "SELECT DISTINCT ON (vcs.device_id) vcs.device_id, d.name \"device_name!\", \
                vcs.connected_at \"connected_at!\", \
                wnd.wireguard_ips \"wireguard_ips: Vec<IpAddr>\", ss.endpoint \
            FROM vpn_client_session vcs \
            JOIN LATERAL ( \
                SELECT endpoint \
                FROM vpn_session_stats \
                WHERE session_id = vcs.id \
                ORDER BY collected_at DESC \
                LIMIT 1 \
            ) ss ON true \
            JOIN device d ON vcs.device_id = d.id \
            JOIN wireguard_network_device wnd ON vcs.device_id = wnd.device_id \
                AND vcs.location_id = wnd.wireguard_network_id \
            WHERE vcs.location_id = $1 \
                AND vcs.state = 'connected' \
                AND d.device_type = 'network' \
            ORDER BY vcs.device_id, vcs.connected_at ASC \
            LIMIT $2 OFFSET $3",
            self.id,
            i64::from(limit),
            i64::from(offset)
        )
        .fetch_all(conn)
        .await?;

        // fetch traffic stats for each device
        let mut page_result = Vec::new();
        for device in connected_devices {
            // fetch transfer stats for this device's active session within specified time window
            let stats = query_as!(
                WireguardStatsRow,
                "SELECT \
                    date_trunc($1, collected_at) \"collected_at: PrimitiveDateTime\", \
                    CAST(SUM(upload_diff) AS bigint) upload, \
                    CAST(SUM(download_diff) AS bigint) download \
                FROM vpn_session_stats \
                JOIN vpn_client_session s ON session_id = s.id \
                WHERE s.device_id = $2 \
                    AND s.location_id = $3 \
                    AND s.state = 'connected' \
                    AND collected_at >= $4 \
                GROUP BY 1 \
                ORDER BY 1 \
                LIMIT $5",
                aggregation.fstring(),
                device.device_id,
                self.id,
                from,
                PEER_STATS_LIMIT,
            )
            .fetch_all(conn)
            .await?;

            let total_upload: i64 = stats.iter().filter_map(|s| s.upload).sum();
            let total_download: i64 = stats.iter().filter_map(|s| s.download).sum();

            let connected_device = LocationConnectedNetworkDevice {
                device_id: device.device_id,
                device_name: device.device_name,
                public_ip: endpoint_without_port(&device.endpoint).unwrap_or_default(),
                vpn_ips: device.wireguard_ips,
                connected_at: device.connected_at,
                total_upload,
                total_download,
                stats,
            };

            page_result.push(connected_device);
        }

        // fetch total item count
        let total_items: i64 = query_scalar!(
            "SELECT COUNT(DISTINCT vcs.device_id) \
            FROM vpn_client_session vcs \
            JOIN device d ON vcs.device_id = d.id \
            WHERE vcs.location_id = $1 \
                AND vcs.state = 'connected' \
                AND d.device_type = 'network'",
            self.id,
        )
        .fetch_one(conn)
        .await?
        .unwrap_or(0);

        Ok((page_result, total_items as u32))
    }

    /// Retrieves stats for all connected user devices for a specific user at this location.
    pub async fn connected_user_devices_stats(
        &self,
        conn: &PgPool,
        user_id: Id,
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
    ) -> sqlx::Result<Vec<LocationConnectedUserDevice>> {
        // helper struct used to fetch connected user devices from the DB
        struct ConnectedUserDeviceRow {
            device_id: Id,
            device_name: String,
            connected_at: PrimitiveDateTime,
            wireguard_ips: Vec<IpAddr>,
            endpoint: String,
        }

        // fetch currently connected user devices for specified user
        let connected_devices = query_as!(
            ConnectedUserDeviceRow,
            "SELECT DISTINCT ON (vcs.device_id) vcs.device_id, d.name \"device_name!\", \
                vcs.connected_at \"connected_at!\", \
                wnd.wireguard_ips \"wireguard_ips: Vec<IpAddr>\", ss.endpoint \
            FROM vpn_client_session vcs \
            JOIN LATERAL ( \
                SELECT endpoint \
                FROM vpn_session_stats \
                WHERE session_id = vcs.id \
                ORDER BY collected_at DESC \
                LIMIT 1 \
            ) ss ON true \
            JOIN device d ON vcs.device_id = d.id \
            JOIN wireguard_network_device wnd ON vcs.device_id = wnd.device_id \
                AND vcs.location_id = wnd.wireguard_network_id \
            WHERE vcs.location_id = $1 \
                AND vcs.user_id = $2 \
                AND vcs.state = 'connected' \
                AND d.device_type = 'user' \
            ORDER BY vcs.device_id, vcs.connected_at ASC",
            self.id,
            user_id,
        )
        .fetch_all(conn)
        .await?;

        // fetch traffic stats for each device
        let mut result = Vec::new();
        for device in connected_devices {
            // fetch transfer stats for this device's active session within specified time window
            let stats = query_as!(
                WireguardStatsRow,
                "SELECT \
                    date_trunc($1, collected_at) \"collected_at: PrimitiveDateTime\", \
                    CAST(SUM(upload_diff) AS bigint) upload, \
                    CAST(SUM(download_diff) AS bigint) download \
                FROM vpn_session_stats \
                JOIN vpn_client_session s ON session_id = s.id \
                WHERE s.device_id = $2 \
                    AND s.location_id = $3 \
                    AND s.state = 'connected' \
                    AND collected_at >= $4 \
                GROUP BY 1 \
                ORDER BY 1 \
                LIMIT $5",
                aggregation.fstring(),
                device.device_id,
                self.id,
                from,
                PEER_STATS_LIMIT,
            )
            .fetch_all(conn)
            .await?;

            let total_upload: i64 = stats.iter().filter_map(|s| s.upload).sum();
            let total_download: i64 = stats.iter().filter_map(|s| s.download).sum();

            let connected_device = LocationConnectedUserDevice {
                device_id: device.device_id,
                device_name: device.device_name,
                public_ip: endpoint_without_port(&device.endpoint).unwrap_or_default(),
                vpn_ips: device.wireguard_ips,
                connected_at: device.connected_at,
                total_upload,
                total_download,
                stats,
            };

            result.push(connected_device);
        }

        Ok(result)
    }

    /// Retrieves total active users/devices since `from` timestamp
    ///
    /// A user/device is considered active if a session is currently connected
    /// or it was disconnected at some point within the specified time window.
    async fn total_activity(
        &self,
        pool: &PgPool,
        from: &PrimitiveDateTime,
    ) -> sqlx::Result<WireguardNetworkActivityStats> {
        let total_activity = query_as!(
            WireguardNetworkActivityStats,
            "SELECT \
                COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN s.user_id END), 0) \"active_users!\", \
                COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN d.id END), 0) \"active_user_devices!\", \
                COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'network' THEN d.id END), 0) \"active_network_devices!\" \
            FROM vpn_client_session s \
            LEFT JOIN device d ON d.id = s.device_id \
            WHERE s.location_id = $1 AND (s.state = 'connected' OR (s.state = 'disconnected' AND s.disconnected_at >= $2))",
            self.id,
            from,
        )
        .fetch_one(pool)
        .await?;

        Ok(total_activity)
    }

    /// Retrieves currently connected sessions stats
    async fn current_activity(&self, pool: &PgPool) -> sqlx::Result<WireguardNetworkActivityStats> {
        let current_activity = query_as!(
            WireguardNetworkActivityStats,
            "SELECT \
                COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN s.user_id END), 0) \"active_users!\", \
                COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN d.id END), 0) \"active_user_devices!\", \
                COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'network' THEN d.id END), 0) \"active_network_devices!\" \
            FROM vpn_client_session s \
            LEFT JOIN device d ON d.id = s.device_id \
            WHERE s.location_id = $1 AND s.state = 'connected'",
            self.id,
        )
        .fetch_one(pool)
        .await?;

        Ok(current_activity)
    }

    /// Retrieves network upload & download time series since `from` timestamp
    /// using `aggregation` (hour/minute) aggregation level
    async fn transfer_series(
        &self,
        pool: &PgPool,
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
    ) -> sqlx::Result<Vec<WireguardStatsRow>> {
        let stats = query_as!(
            WireguardStatsRow,
            "SELECT \
                date_trunc($1, collected_at) \"collected_at: PrimitiveDateTime\", \
                cast(sum(upload_diff) AS bigint) upload, cast(sum(download_diff) AS bigint) download \
            FROM vpn_session_stats \
            JOIN vpn_client_session s ON session_id = s.id \
            WHERE collected_at >= $2 AND s.location_id = $3 \
            GROUP BY 1 \
            ORDER BY 1 \
            LIMIT $4",
            aggregation.fstring(),
            from,
            self.id,
            PEER_STATS_LIMIT,
        )
        .fetch_all(pool)
        .await?;

        Ok(stats)
    }

    /// Retrieves network stats
    pub async fn network_stats(
        &self,
        pool: &PgPool,
        from: &PrimitiveDateTime,
        aggregation: &DateTimeAggregation,
    ) -> sqlx::Result<WireguardNetworkStats> {
        let total_activity = self.total_activity(pool, from).await?;
        let current_activity = self.current_activity(pool).await?;
        let transfer_series = self.transfer_series(pool, from, aggregation).await?;
        Ok(WireguardNetworkStats {
            active_users: total_activity.active_users,
            active_network_devices: total_activity.active_network_devices,
            active_user_devices: total_activity.active_user_devices,
            current_active_network_devices: current_activity.active_network_devices,
            current_active_user_devices: current_activity.active_user_devices,
            current_active_users: current_activity.active_users,
            upload: transfer_series.iter().filter_map(|t| t.upload).sum(),
            download: transfer_series.iter().filter_map(|t| t.download).sum(),
            transfer_series,
        })
    }

    pub async fn get_devices_by_type<'e, E>(
        &self,
        executor: E,
        device_type: DeviceType,
    ) -> sqlx::Result<Vec<Device<Id>>>
    where
        E: PgExecutor<'e>,
    {
        query_as!(
            Device,
            "SELECT id, name, wireguard_pubkey, user_id, created, description, \
            device_type \"device_type: DeviceType\", configured, attestation_status \"attestation_status: _\", attested_at, state \"state: _\", verification \"verification: _\" \
            FROM device WHERE id in (SELECT device_id \
            FROM wireguard_network_device WHERE wireguard_network_id = $1) \
            AND device_type = $2",
            self.id,
            device_type as DeviceType
        )
        .fetch_all(executor)
        .await
    }

    /// Determine if a set of IP addresses can be safely assigned on this network.
    ///
    /// This method runs three categories of checks in sequence:
    /// 1. **Range validation**
    ///    Every address in `ip_addrs` must lie within one of the network's CIDR.
    ///    Fails with `NoContainingNetwork` if any IP falls outside.
    ///
    /// 2. **Reserved‐address checks**
    ///    - Rejects the network address itself (`IsNetworkAddress`).
    ///    - Rejects the broadcast address (`IsBroadcastAddress`).
    ///    - Rejects the gateway/reserved host address (`ReservedForGateway`).
    ///
    /// 3. **Conflict detection**
    ///    Queries the database to see if an IP is already claimed.
    ///    - If `device_id` is `Some(id)`, any IP already bound to that same device is exempt.
    ///    - Otherwise, or if bound to a different device, fails with `AddressAlreadyAssigned`.
    ///
    /// # Parameters
    ///
    /// - `transaction`: Open PostgreSQL transaction to check existing assignments.
    /// - `ip_addrs`: Candidate `IpAddr`s to validate.
    /// - `device_id`: If `Some(id)`, IPs already assigned to this device are treated as free;
    ///   if `None`, all existing assignments count as conflicts.
    ///
    /// # Returns
    ///
    /// - `Ok(())`: All addresses passed every check.
    /// - `Err(NetworkIpAssignmentError)`: The first failing check.
    pub async fn can_assign_ips(
        &self,
        transaction: &mut PgConnection,
        ip_addrs: &[IpAddr],
        device_id: Option<Id>,
    ) -> Result<(), NetworkAddressError> {
        // Ensure the network contains all provided IP addresses
        let networks = ip_addrs
            .iter()
            .map(|ip| self.get_containing_network(*ip).ok_or(*ip))
            .collect::<Result<Vec<IpNetwork>, IpAddr>>()
            .map_err(|ip| {
                NetworkAddressError::NoContainingNetwork(
                    self.name.clone(),
                    ip,
                    self.address.clone(),
                )
            })?;
        for (ip, network_address) in zip(ip_addrs, networks) {
            if *ip == network_address.network() {
                return Err(NetworkAddressError::IsNetworkAddress(
                    self.name.clone(),
                    *ip,
                ));
            } else if *ip == network_address.broadcast() {
                return Err(NetworkAddressError::IsBroadcastAddress(
                    self.name.clone(),
                    *ip,
                ));
            } else if *ip == network_address.ip() {
                return Err(NetworkAddressError::ReservedForGateway(
                    self.name.clone(),
                    *ip,
                ));
            }

            // Make sure the IP address is not assigned
            let device = Device::find_by_ip(&mut *transaction, *ip, self.id).await?;
            if device.is_some_and(|device| device_id != Some(device.id)) {
                return Err(NetworkAddressError::AddressAlreadyAssigned(
                    self.name.clone(),
                    *ip,
                ));
            }
        }

        Ok(())
    }

    /// Fetch all locations whose assigned flow steps include the OIDC method, whether or not MFA
    /// is currently enabled on them.
    ///
    /// This replaces a pre-flow-model query that selected on the legacy
    /// `location_mfa_mode = 'external'` column. The boolean `mfa_enabled` cannot
    /// distinguish external (OIDC) from internal MFA, so the predicate inspects
    /// the actual flow shape by joining through `location_mfa_flow` and
    /// `mfa_flow_step`.
    ///
    /// **Deliberately not filtered on `mfa_enabled`**, unlike `instance_has_internal_mfa` in
    /// `defguard_proxy_manager`. The sole caller warns an admin which locations are left with
    /// unsatisfiable flows after an OIDC provider is deleted, and an MFA-disabled location still
    /// belongs in that warning: switching MFA off preserves the assignment list, and re-enabling it
    /// checks only that a default assignment exists, never that the flow's methods are satisfiable.
    /// Such a location is one call away from refusing every user at connect time. Adding the filter
    /// would silently drop that case, so `test_oidc_predicate_includes_mfa_disabled_location`
    /// pins the behaviour.
    pub async fn all_with_oidc_in_flows<'e, E>(executor: E) -> sqlx::Result<Vec<Self>>
    where
        E: PgExecutor<'e>,
    {
        let locations = query_as!(
            WireguardNetwork,
            "SELECT DISTINCT wn.id, wn.name, wn.address, wn.port, wn.pubkey, wn.prvkey, \
             wn.endpoint, wn.dns, wn.mtu, wn.fwmark, wn.client_mtu, \
             wn.allowed_ips, wn.allow_all_groups, wn.connected_at, wn.keepalive_interval, \
             wn.peer_disconnect_threshold, wn.acl_enabled, wn.acl_default_allow, \
             wn.allowed_ips_from_acl, \
             wn.mfa_enabled \"mfa_enabled!: bool\", \
             wn.service_location_mode \"service_location_mode: ServiceLocationMode\", \
             wn.connection_monitoring \
             FROM wireguard_network wn \
             JOIN location_mfa_flow lmf ON lmf.location_id = wn.id \
             JOIN mfa_flow_step mfs ON mfs.flow_id = lmf.flow_id \
             WHERE 'oidc' = ANY(mfs.methods)",
        )
        .fetch_all(executor)
        .await?;

        Ok(locations)
    }

    /// Fetch a list of all allowed groups for a given network from DB
    pub async fn fetch_allowed_groups<'e, E>(&self, executor: E) -> sqlx::Result<Vec<String>>
    where
        E: PgExecutor<'e>,
    {
        debug!("Fetching all allowed groups for network {self}");
        let groups = query_scalar!(
            "SELECT name FROM wireguard_network_allowed_group wag \
            JOIN \"group\" g ON wag.group_id = g.id WHERE wag.network_id = $1",
            self.id
        )
        .fetch_all(executor)
        .await?;

        Ok(groups)
    }

    /// Return a list of allowed groups for a given network.
    /// Admin group should always be included.
    /// This helper method is meant for use in all business logic gating
    /// access to networks based on allowed groups.
    pub async fn get_allowed_groups(
        &self,
        conn: &mut PgConnection,
    ) -> Result<Vec<String>, ModelError> {
        debug!("Returning a list of allowed groups for network {self}");
        let admin_groups = Group::find_by_permission(&mut *conn, Permission::IsAdmin).await?;

        // get allowed groups from DB
        let mut groups = self.fetch_allowed_groups(&mut *conn).await?;

        for group in admin_groups {
            if !groups.iter().any(|name| name == &group.name) {
                groups.push(group.name);
            }
        }

        Ok(groups)
    }

    /// Set allowed groups, removing or adding groups as necessary.
    pub async fn set_allowed_groups(
        &self,
        transaction: &mut PgConnection,
        allowed_groups: &[String],
    ) -> Result<(), ModelError> {
        info!("Setting allowed groups for network {self} to: {allowed_groups:?}");
        if allowed_groups.is_empty() {
            return self.clear_allowed_groups(transaction).await;
        }

        // get list of current allowed groups
        let mut current_groups = self.fetch_allowed_groups(&mut *transaction).await?;

        // add to group if not already a member
        for group in allowed_groups {
            if !current_groups.contains(group) {
                self.add_to_group(transaction, group).await?;
            }
        }

        // remove groups which are no longer present
        current_groups.retain(|group| !allowed_groups.contains(group));
        if !current_groups.is_empty() {
            self.remove_from_groups(transaction, &current_groups)
                .await?;
        }

        Ok(())
    }

    /// Fetch group client MTU overrides, one entry per MTU value.
    pub async fn fetch_group_client_mtus<'e, E>(
        &self,
        executor: E,
    ) -> sqlx::Result<Vec<GroupClientMtu>>
    where
        E: PgExecutor<'e>,
    {
        // FIXME: group IDs are sorted to make the test pass.
        query_as!(
            GroupClientMtu,
            "SELECT client_mtu, array_agg(group_id ORDER BY group_id) \"group_ids!\" \
            FROM group_client_mtu WHERE network_id = $1 \
            GROUP BY client_mtu ORDER BY client_mtu",
            self.id
        )
        .fetch_all(executor)
        .await
    }

    /// The user's lowest group override, else the location's `client_mtu`.
    pub async fn client_mtu_for_user<'e, E>(
        &self,
        executor: E,
        user_id: Id,
    ) -> sqlx::Result<Option<i32>>
    where
        E: PgExecutor<'e>,
    {
        let group_mtu = query_scalar!(
            "SELECT min(gcm.client_mtu) FROM group_client_mtu gcm \
            JOIN group_user gu ON gu.group_id = gcm.group_id \
            WHERE gcm.network_id = $1 AND gu.user_id = $2",
            self.id,
            user_id
        )
        .fetch_one(executor)
        .await?;

        Ok(group_mtu.or(self.client_mtu))
    }

    /// Replace group client MTU overrides.
    pub async fn set_group_client_mtus(
        &self,
        conn: &mut PgConnection,
        overrides: &[GroupClientMtu],
    ) -> sqlx::Result<()> {
        query!(
            "DELETE FROM group_client_mtu WHERE network_id = $1",
            self.id
        )
        .execute(&mut *conn)
        .await?;

        let (group_ids, client_mtus): (Vec<Id>, Vec<i32>) = overrides
            .iter()
            .flat_map(|item| item.group_ids.iter().map(|id| (*id, item.client_mtu)))
            .unzip();
        if group_ids.is_empty() {
            return Ok(());
        }
        query!(
            "INSERT INTO group_client_mtu (network_id, group_id, client_mtu) \
            SELECT $1, * FROM unnest($2::bigint[], $3::integer[])",
            self.id,
            &group_ids,
            &client_mtus
        )
        .execute(&mut *conn)
        .await?;

        Ok(())
    }

    /// Add given group to the network.
    pub async fn add_to_group(
        &self,
        transaction: &mut PgConnection,
        group: &str,
    ) -> Result<(), ModelError> {
        info!("Adding allowed group {group} for network {self}");
        query!(
            "INSERT INTO wireguard_network_allowed_group (network_id, group_id) \
            SELECT $1, g.id FROM \"group\" g WHERE g.name = $2",
            self.id,
            group
        )
        .execute(transaction)
        .await?;
        Ok(())
    }

    /// Remove given groups from the network.
    pub async fn remove_from_groups(
        &self,
        transaction: &mut PgConnection,
        groups: &[String],
    ) -> Result<(), ModelError> {
        info!("Removing allowed groups {groups:?} for network {self}");
        let result = query!(
            "DELETE FROM wireguard_network_allowed_group \
            WHERE network_id = $1 AND group_id IN ( \
                SELECT id FROM \"group\" \
                WHERE name IN (SELECT * FROM UNNEST($2::text[])) \
            )",
            self.id,
            groups
        )
        .execute(transaction)
        .await?;
        info!(
            "Removed {} allowed groups for network {self}",
            result.rows_affected(),
        );
        Ok(())
    }

    /// Remove all allowed groups for a given network.
    pub async fn clear_allowed_groups(
        &self,
        transaction: &mut PgConnection,
    ) -> Result<(), ModelError> {
        info!("Removing all allowed groups for network {self}");
        let result = query!(
            "DELETE FROM wireguard_network_allowed_group WHERE network_id = $1",
            self.id
        )
        .execute(transaction)
        .await?;
        info!(
            "Removed {} allowed groups for network {self}",
            result.rows_affected(),
        );
        Ok(())
    }

    /// Fetch all active VPN client sessions
    pub async fn get_active_vpn_sessions<'e, E: sqlx::PgExecutor<'e>>(
        &self,
        executor: E,
    ) -> sqlx::Result<Vec<VpnClientSession<Id>>> {
        query_as!(
            VpnClientSession,
            "SELECT id, location_id, user_id, device_id, created_at, connected_at, \
            disconnected_at, is_mfa_session, \
            state \"state: VpnClientSessionState\", preshared_key \"preshared_key?: _\" \
            FROM vpn_client_session \
            WHERE location_id = $1 AND state = 'connected'::vpn_client_session_state",
            self.id,
        )
        .fetch_all(executor)
        .await
    }

    /// Obtain all used IP addresses for network.
    pub async fn all_used_ip_addresses(
        &self,
        conn: &mut PgConnection,
    ) -> sqlx::Result<HashSet<IpAddr>> {
        struct ResultRow {
            addresses: Vec<IpAddr>,
        }

        // Fetch all IP addresses aggregated, without duplicates.
        let result = query_as!(
            ResultRow,
            "SELECT COALESCE(array_agg(DISTINCT ipaddr), '{}'::inet[]) \"addresses!: Vec<IpAddr>\" \
            FROM wireguard_network_device wnd \
            CROSS JOIN LATERAL unnest(wnd.wireguard_ips) ipaddr \
            WHERE wireguard_network_id = $1",
            self.id
        )
        .fetch_one(conn)
        .await?;

        Ok(result.addresses.into_iter().collect())
    }

    /// Returns `true` if the location has at least one posture check assigned.
    pub async fn has_postures<'e, E>(&self, executor: E) -> sqlx::Result<bool>
    where
        E: PgExecutor<'e>,
    {
        let exists = query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM device_posture_location WHERE location_id = $1)",
            self.id
        )
        .fetch_one(executor)
        .await?;
        Ok(exists.unwrap_or(false))
    }
}

// [`IpNetwork`] does not implement [`Default`]
impl Default for WireguardNetwork {
    fn default() -> Self {
        Self {
            id: NoId,
            name: String::default(),
            address: vec![IpNetwork::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0).unwrap()],
            port: i32::default(),
            pubkey: String::default(),
            prvkey: String::default(),
            endpoint: String::default(),
            dns: Option::default(),
            mtu: DEFAULT_WIREGUARD_MTU,
            fwmark: 0,
            client_mtu: None,
            allowed_ips: Vec::default(),
            allow_all_groups: false,
            connected_at: Option::default(),
            keepalive_interval: DEFAULT_KEEPALIVE_INTERVAL,
            peer_disconnect_threshold: DEFAULT_DISCONNECT_THRESHOLD,
            acl_enabled: false,
            acl_default_allow: false,
            allowed_ips_from_acl: false,
            mfa_enabled: false,
            service_location_mode: ServiceLocationMode::default(),
            connection_monitoring: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WireguardStatsRow {
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub collected_at: Option<PrimitiveDateTime>,
    pub upload: Option<i64>,
    pub download: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, FromRow, PartialEq, Serialize)]
pub struct WireguardDeviceTransferRow {
    pub device_id: Id,
    #[serde(with = "crate::datetime::serde_naive")]
    pub collected_at: PrimitiveDateTime,
    pub upload: i64,
    pub download: i64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct WireguardDeviceStatsRow {
    pub id: Id,
    pub stats: Vec<WireguardDeviceTransferRow>,
    pub user_id: Id,
    pub name: String,
    pub wireguard_ips: Vec<String>,
    pub public_ip: Option<String>,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub connected_at: Option<PrimitiveDateTime>,
}

#[derive(Deserialize, Serialize)]
pub struct WireguardUserStatsRow {
    pub user: UserInfo,
    pub devices: Vec<WireguardDeviceStatsRow>,
}

pub struct WireguardNetworkActivityStats {
    pub active_users: i64,
    pub active_user_devices: i64,
    pub active_network_devices: i64,
}

pub struct WireguardNetworkTransferStats {
    pub upload: i64,
    pub download: i64,
}

#[derive(Deserialize, Serialize)]
pub struct WireguardNetworkStats {
    pub current_active_users: i64,
    pub current_active_user_devices: i64,
    pub current_active_network_devices: i64,
    pub active_users: i64,
    pub active_user_devices: i64,
    pub active_network_devices: i64,
    pub upload: i64,
    pub download: i64,
    pub transfer_series: Vec<WireguardStatsRow>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LocationConnectedUserStats {
    user_id: Id,
    first_name: String,
    last_name: String,
    full_name: String,
    connected_devices_count: u16,
    // oldest active session data
    public_ip: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    vpn_ips: Vec<IpAddr>,
    #[serde(with = "crate::datetime::serde_naive")]
    connected_at: PrimitiveDateTime,
    // agregated traffic stats
    total_upload: i64,
    total_download: i64,
    stats: Vec<WireguardStatsRow>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct LocationConnectedNetworkDevice {
    device_id: Id,
    device_name: String,
    // active session data
    public_ip: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    vpn_ips: Vec<IpAddr>,
    #[serde(with = "crate::datetime::serde_naive")]
    connected_at: PrimitiveDateTime,
    // agregated traffic stats
    total_upload: i64,
    total_download: i64,
    stats: Vec<WireguardStatsRow>,
}

#[derive(Serialize)]
pub struct LocationConnectedUserDevice {
    pub device_id: Id,
    pub device_name: String,
    // active session data
    pub public_ip: String,
    pub vpn_ips: Vec<IpAddr>,
    #[serde(with = "crate::datetime::serde_naive")]
    pub connected_at: PrimitiveDateTime,
    // aggregated traffic stats
    pub total_upload: i64,
    pub total_download: i64,
    pub stats: Vec<WireguardStatsRow>,
}

pub async fn networks_stats(
    pool: &PgPool,
    from: &PrimitiveDateTime,
    aggregation: &DateTimeAggregation,
) -> sqlx::Result<WireguardNetworkStats> {
    // get all active users/devices within specified time window
    let total_activity = query_as!(
        WireguardNetworkActivityStats,
        "SELECT \
            COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN s.user_id END), 0) \"active_users!\", \
            COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN d.id END), 0) \"active_user_devices!\", \
            COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'network' THEN d.id END), 0) \"active_network_devices!\" \
        FROM vpn_client_session s \
        LEFT JOIN device d ON d.id = s.device_id \
        WHERE s.state = 'connected' OR (s.state = 'disconnected' AND s.disconnected_at >= $1)",
        from
    )
    .fetch_one(pool)
    .await?;

    // get all currently active users/devices
    let current_activity = query_as!(
        WireguardNetworkActivityStats,
        "SELECT \
            COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN s.user_id END), 0) \"active_users!\", \
            COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'user' THEN d.id END), 0) \"active_user_devices!\", \
            COALESCE(COUNT(DISTINCT CASE WHEN d.device_type = 'network' THEN d.id END), 0) \"active_network_devices!\" \
        FROM vpn_client_session s \
        LEFT JOIN device d ON d.id = s.device_id \
        WHERE s.state = 'connected'",
    )
    .fetch_one(pool)
    .await?;

    // get transfer series for specified time window
    let transfer_series = query_as!(
        WireguardStatsRow,
        "SELECT \
            date_trunc($1, collected_at) \"collected_at: PrimitiveDateTime\", \
            cast(sum(upload_diff) AS bigint) upload, cast(sum(download_diff) AS bigint) download \
        FROM vpn_session_stats \
        JOIN vpn_client_session s ON session_id = s.id \
        WHERE collected_at >= $2 \
        GROUP BY 1 \
        ORDER BY 1 \
        LIMIT $3",
        aggregation.fstring(),
        from,
        PEER_STATS_LIMIT,
    )
    .fetch_all(pool)
    .await?;
    Ok(WireguardNetworkStats {
        current_active_users: current_activity.active_users,
        current_active_network_devices: current_activity.active_network_devices,
        current_active_user_devices: current_activity.active_user_devices,
        active_users: total_activity.active_users,
        active_network_devices: total_activity.active_network_devices,
        active_user_devices: total_activity.active_user_devices,
        download: transfer_series.iter().filter_map(|t| t.download).sum(),
        upload: transfer_series.iter().filter_map(|t| t.upload).sum(),
        transfer_series,
    })
}

#[cfg(test)]
mod tests;
