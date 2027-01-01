use std::net::IpAddr;

use base64::{DecodeError, Engine, prelude::BASE64_STANDARD};
use defguard_common::{
    KEY_LENGTH,
    db::{
        Id,
        models::{
            Device, WireguardNetwork,
            wireguard::{DEFAULT_WIREGUARD_MTU, ServiceLocationMode, min_mtu},
        },
    },
    utils::normalize_dns,
};
use ipnetwork::{IpNetwork, IpNetworkError};
use thiserror::Error;
use x25519_dalek::{PublicKey, StaticSecret};

#[derive(Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ImportedDevice {
    pub user_id: Option<Id>,
    pub name: String,
    pub wireguard_pubkey: String,
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    pub wireguard_ips: Vec<IpAddr>,
}

#[derive(Debug, Error)]
pub(crate) enum WireguardConfigParseError {
    #[error(transparent)]
    ParseError(#[from] ini::ParseError),
    #[error("Config section not found: {0}")]
    SectionNotFound(&'static str),
    #[error("Config key not found: {0}")]
    KeyNotFound(&'static str),
    #[error("Invalid IP error")]
    InvalidIp(#[from] IpNetworkError),
    #[error("Invalid peer IP: {0}")]
    InvalidPeerIp(IpAddr),
    #[error("Invalid key: {0}")]
    InvalidKey(String),
    #[error("Invalid port: {0}")]
    InvalidPort(String),
    #[error("Invalid MTU: {0}")]
    InvalidMTU(String),
    #[error("Invalid FwMark: {0}")]
    InvalidFwMark(String),
    #[error("{0}")]
    InvalidDns(String),
    #[error("Missing interface network address")]
    MissingAddress,
}

impl From<DecodeError> for WireguardConfigParseError {
    fn from(e: DecodeError) -> Self {
        Self::InvalidKey(format!("{e}"))
    }
}

fn parse_mtu(
    value: Option<&str>,
    addresses: &[IpNetwork],
) -> Result<i32, WireguardConfigParseError> {
    let Some(value) = value else {
        return Ok(DEFAULT_WIREGUARD_MTU);
    };
    value
        .parse()
        .ok()
        .filter(|mtu| *mtu >= min_mtu(addresses))
        .ok_or_else(|| WireguardConfigParseError::InvalidMTU(value.to_owned()))
}

/// Parse `FwMark` the same way as `wg` does: "off", a decimal, or a hexadecimal prefixed with "0x".
fn parse_fwmark(value: Option<&str>) -> Result<i64, WireguardConfigParseError> {
    let Some(value) = value else {
        return Ok(0);
    };
    if value.eq_ignore_ascii_case("off") {
        return Ok(0);
    }
    match value.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => value.parse(),
    }
    .map(i64::from)
    .map_err(|_| WireguardConfigParseError::InvalidFwMark(value.to_owned()))
}

/// Get a comma-separated list from a key which may be specified multiple times.
fn get_list(section: &ini::Properties, key: &str) -> Option<String> {
    let values = section.get_all(key).collect::<Vec<_>>();
    (!values.is_empty()).then(|| values.join(","))
}

pub(crate) fn parse_wireguard_config(
    config: &str,
) -> Result<(WireguardNetwork, Vec<ImportedDevice>), WireguardConfigParseError> {
    let config = ini::Ini::load_from_str(config)?;
    // Parse WireGuardNetwork
    let interface_section = config
        .section(Some("Interface"))
        .ok_or(WireguardConfigParseError::SectionNotFound("Interface"))?;
    let prvkey = interface_section
        .get("PrivateKey")
        .ok_or(WireguardConfigParseError::KeyNotFound("PrivateKey"))?;
    let prvkey_bytes: [u8; KEY_LENGTH] = BASE64_STANDARD
        .decode(prvkey.as_bytes())?
        .try_into()
        .map_err(|_| WireguardConfigParseError::InvalidKey(prvkey.to_owned()))?;
    let pubkey =
        BASE64_STANDARD.encode(PublicKey::from(&StaticSecret::from(prvkey_bytes)).to_bytes());
    let address = get_list(interface_section, "Address")
        .ok_or(WireguardConfigParseError::KeyNotFound("Address"))?;
    let port = interface_section
        .get("ListenPort")
        .ok_or(WireguardConfigParseError::KeyNotFound("ListenPort"))?;
    let port = port
        .parse()
        .map_err(|_| WireguardConfigParseError::InvalidPort(port.to_owned()))?;
    let dns = normalize_dns(get_list(interface_section, "DNS").as_deref())
        .map_err(WireguardConfigParseError::InvalidDns)?;
    let fwmark = parse_fwmark(interface_section.get("FwMark"))?;
    let mut addresses = Vec::<IpNetwork>::new();
    for addr in address.split(',') {
        match addr.trim().parse() {
            Ok(ip) => addresses.push(ip),
            Err(err) => return Err(WireguardConfigParseError::InvalidIp(err)),
        }
    }
    // Require at least one IP address.
    if addresses.is_empty() {
        return Err(WireguardConfigParseError::MissingAddress);
    }
    let mtu = parse_mtu(interface_section.get("MTU"), &addresses)?;
    let allowed_ips = addresses
        .iter()
        .map(|addr| IpNetwork::new(addr.network(), addr.prefix()))
        .collect::<Result<Vec<IpNetwork>, _>>()?;
    let mut network = WireguardNetwork::new(
        pubkey.clone(),
        port,
        String::new(),
        dns,
        allowed_ips,
        true,
        false,
        false,
        false,
        false, // mfa_enabled
        ServiceLocationMode::Disabled,
    )
    .set_address(addresses.clone())?;
    network.mtu = mtu;
    network.fwmark = fwmark;
    network.pubkey = pubkey;
    prvkey.clone_into(&mut network.prvkey);

    // Parse Devices
    let peer_sections = config.section_all(Some("Peer"));

    let mut devices = Vec::new();
    for peer in peer_sections {
        let allowed_ips = get_list(peer, "AllowedIPs")
            .ok_or(WireguardConfigParseError::KeyNotFound("AllowedIPs"))?;

        let mut peer_addresses: Vec<IpAddr> = Vec::new();
        for allowed_ip in allowed_ips.split(',') {
            match allowed_ip.trim().parse::<IpNetwork>() {
                Ok(network) => {
                    let ip = network.ip();
                    // check if assigned IP collides with any of gateway IPs
                    for network_address in &addresses {
                        let net_ip = network_address.ip();
                        let net_network = network_address.network();
                        let net_broadcast = network_address.broadcast();
                        if ip == net_ip || ip == net_network || ip == net_broadcast {
                            return Err(WireguardConfigParseError::InvalidPeerIp(ip));
                        }
                    }
                    peer_addresses.push(ip);
                }
                Err(err) => return Err(WireguardConfigParseError::InvalidIp(err)),
            }
        }

        let pubkey = peer
            .get("PublicKey")
            .ok_or(WireguardConfigParseError::KeyNotFound("PublicKey"))?;
        Device::validate_pubkey(pubkey).map_err(WireguardConfigParseError::InvalidKey)?;

        // check if device pubkey collides with network pubkey
        if pubkey == network.pubkey {
            return Err(WireguardConfigParseError::InvalidKey(format!(
                "Device pubkey is the same as network pubkey {pubkey}"
            )));
        }

        devices.push(ImportedDevice {
            user_id: None,
            name: pubkey.to_owned(),
            wireguard_pubkey: pubkey.to_owned(),
            wireguard_ips: peer_addresses,
        });
    }

    Ok((network, devices))
}

#[cfg(test)]
mod test {
    use defguard_common::db::NoId;

    use super::*;

    #[test]
    fn test_parse_config() {
        let config = "
            [Interface]
            PrivateKey = GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg=
            Address = 10.0.0.1/24
            ListenPort = 55055
            DNS = 10.0.0.2
            MTU = 1420
            FwMark = 51820

            [Peer]
            PublicKey = 2LYRr2HgSSpGCdXKDDAlcFe0Uuc6RR8TFgSquNc9VAE=
            AllowedIPs = 10.0.0.10/24
            PersistentKeepalive = 300

            [Peer]
            PublicKey = OLQNaEH3FxW0hiodaChEHoETzd+7UzcqIbsLs+X8rD0=
            AllowedIPs = 10.0.0.11/24
            PersistentKeepalive = 300
        ";
        let (network, devices) = parse_wireguard_config(config).unwrap();
        assert_eq!(
            network.prvkey,
            "GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg="
        );
        assert_eq!(network.id, NoId);
        assert_eq!(network.name, "Y5ewP5RXstQd71gkmS/M0xL8wi0yVbbVY/ocLM4cQ1Y=");
        assert_eq!(network.address(), ["10.0.0.1/24".parse().unwrap()]);
        assert_eq!(network.port, 55055);
        assert_eq!(
            network.pubkey,
            "Y5ewP5RXstQd71gkmS/M0xL8wi0yVbbVY/ocLM4cQ1Y="
        );
        assert_eq!(
            network.prvkey,
            "GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg="
        );
        assert_eq!(network.endpoint, "");
        assert_eq!(network.dns, Some("10.0.0.2".to_owned()));
        assert_eq!(network.mtu, 1420);
        assert_eq!(network.fwmark, 51820);
        assert_eq!(network.allowed_ips, vec!["10.0.0.0/24".parse().unwrap()]);
        assert_eq!(network.connected_at, None);

        assert_eq!(devices.len(), 2);

        let device1 = &devices[0];
        assert_eq!(
            device1.wireguard_pubkey,
            "2LYRr2HgSSpGCdXKDDAlcFe0Uuc6RR8TFgSquNc9VAE="
        );
        assert_eq!(
            device1.wireguard_ips,
            vec!["10.0.0.10".parse::<IpAddr>().unwrap()]
        );

        let device2 = &devices[1];
        assert_eq!(
            device2.wireguard_pubkey,
            "OLQNaEH3FxW0hiodaChEHoETzd+7UzcqIbsLs+X8rD0="
        );
        assert_eq!(
            device2.wireguard_ips,
            vec!["10.0.0.11".parse::<IpAddr>().unwrap()]
        );
    }

    #[test]
    fn test_parse_config_dualstack() {
        let config = "
            [Interface]
            PrivateKey = GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg=
            Address = 10.0.0.1/24,fc00::1/112
            ListenPort = 55055
            DNS = 10.0.0.2

            [Peer]
            PublicKey = 2LYRr2HgSSpGCdXKDDAlcFe0Uuc6RR8TFgSquNc9VAE=
            AllowedIPs = 10.0.0.10/24,fc00::10
            PersistentKeepalive = 300

            [Peer]
            PublicKey = OLQNaEH3FxW0hiodaChEHoETzd+7UzcqIbsLs+X8rD0=
            AllowedIPs = 10.0.0.11/24,fc00::11
            PersistentKeepalive = 300
        ";
        let (network, devices) = parse_wireguard_config(config).unwrap();
        assert_eq!(
            network.prvkey,
            "GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg="
        );
        assert_eq!(network.id, NoId);
        assert_eq!(network.name, "Y5ewP5RXstQd71gkmS/M0xL8wi0yVbbVY/ocLM4cQ1Y=");
        assert_eq!(
            network.address(),
            [
                "10.0.0.1/24".parse().unwrap(),
                "fc00::1/112".parse().unwrap()
            ]
        );
        assert_eq!(network.port, 55055);
        assert_eq!(
            network.pubkey,
            "Y5ewP5RXstQd71gkmS/M0xL8wi0yVbbVY/ocLM4cQ1Y="
        );
        assert_eq!(
            network.prvkey,
            "GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg="
        );
        assert_eq!(network.endpoint, "");
        assert_eq!(network.dns, Some("10.0.0.2".to_owned()));
        assert_eq!(
            network.allowed_ips,
            vec![
                "10.0.0.0/24".parse().unwrap(),
                "fc00::/112".parse().unwrap(),
            ]
        );
        assert_eq!(network.connected_at, None);

        assert_eq!(devices.len(), 2);

        let device1 = &devices[0];
        assert_eq!(
            device1.wireguard_pubkey,
            "2LYRr2HgSSpGCdXKDDAlcFe0Uuc6RR8TFgSquNc9VAE="
        );
        assert_eq!(
            device1.wireguard_ips,
            vec![
                "10.0.0.10".parse::<IpAddr>().unwrap(),
                "fc00::10".parse::<IpAddr>().unwrap()
            ]
        );

        let device2 = &devices[1];
        assert_eq!(
            device2.wireguard_pubkey,
            "OLQNaEH3FxW0hiodaChEHoETzd+7UzcqIbsLs+X8rD0="
        );
        assert_eq!(
            device2.wireguard_ips,
            vec![
                "10.0.0.11".parse::<IpAddr>().unwrap(),
                "fc00::11".parse::<IpAddr>().unwrap(),
            ]
        );
    }

    #[test]
    fn test_parse_config_invalid_dns() {
        let config = "
            [Interface]
            PrivateKey = GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg=
            Address = 10.0.0.1/24
            ListenPort = 55055
            DNS = 10.0.0.256
        ";
        assert!(matches!(
            parse_wireguard_config(config),
            Err(WireguardConfigParseError::InvalidDns(_))
        ));
    }

    #[test]
    fn test_parse_config_repeated_keys() {
        let config = "
            [Interface]
            PrivateKey = GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg=
            Address = 10.0.0.1/24
            Address = fc00::1/112
            ListenPort = 55055
            DNS = 10.0.0.2
            DNS = fc00::2, corp.local

            [Peer]
            PublicKey = 2LYRr2HgSSpGCdXKDDAlcFe0Uuc6RR8TFgSquNc9VAE=
            AllowedIPs = 10.0.0.10/32
            AllowedIPs = fc00::10/128
        ";
        let (network, devices) = parse_wireguard_config(config).unwrap();
        assert_eq!(
            network.address(),
            [
                "10.0.0.1/24".parse().unwrap(),
                "fc00::1/112".parse().unwrap()
            ]
        );
        assert_eq!(
            network.allowed_ips,
            vec![
                "10.0.0.0/24".parse().unwrap(),
                "fc00::/112".parse().unwrap(),
            ]
        );
        assert_eq!(network.dns, Some("10.0.0.2,fc00::2,corp.local".to_owned()));
        assert_eq!(devices.len(), 1);
        assert_eq!(
            devices[0].wireguard_ips,
            vec![
                "10.0.0.10".parse::<IpAddr>().unwrap(),
                "fc00::10".parse::<IpAddr>().unwrap()
            ]
        );
    }

    #[test]
    fn test_parse_config_repeated_allowed_ips_are_validated() {
        // The second line holds the gateway address.
        let config = "
            [Interface]
            PrivateKey = GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg=
            Address = 10.0.0.1/24
            ListenPort = 55055

            [Peer]
            PublicKey = 2LYRr2HgSSpGCdXKDDAlcFe0Uuc6RR8TFgSquNc9VAE=
            AllowedIPs = 10.0.0.10/32
            AllowedIPs = 10.0.0.1/32
        ";
        assert!(matches!(
            parse_wireguard_config(config),
            Err(WireguardConfigParseError::InvalidPeerIp(_))
        ));
    }

    #[test]
    fn test_parse_config_missing_keys() {
        let interface = "
            [Interface]
            PrivateKey = GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg=
            ListenPort = 55055
        ";
        assert!(matches!(
            parse_wireguard_config(interface),
            Err(WireguardConfigParseError::KeyNotFound("Address"))
        ));

        let config = format!(
            "{interface}
            Address = 10.0.0.1/24

            [Peer]
            PublicKey = 2LYRr2HgSSpGCdXKDDAlcFe0Uuc6RR8TFgSquNc9VAE=
        "
        );
        assert!(matches!(
            parse_wireguard_config(&config),
            Err(WireguardConfigParseError::KeyNotFound("AllowedIPs"))
        ));
    }

    #[test]
    fn test_parse_config_fwmark() {
        let parse = |fwmark: &str| {
            parse_wireguard_config(&format!(
                "
                [Interface]
                PrivateKey = GAA2X3DW0WakGVx+DsGjhDpTgg50s1MlmrLf24Psrlg=
                Address = 10.0.0.1/24
                ListenPort = 55055
                {fwmark}
            "
            ))
            .map(|(network, _)| network.fwmark)
        };

        assert_eq!(parse("").unwrap(), 0);
        assert_eq!(parse("FwMark = off").unwrap(), 0);
        assert_eq!(parse("FwMark = 51820").unwrap(), 51820);
        assert_eq!(parse("FwMark = 0xca6c").unwrap(), 51820);
        assert_eq!(parse("FwMark = 0xffffffff").unwrap(), 0xffff_ffff);
        for invalid in ["ca6c", "0x", "0xzz", "0x100000000"] {
            assert!(
                matches!(
                    parse(&format!("FwMark = {invalid}")),
                    Err(WireguardConfigParseError::InvalidFwMark(_))
                ),
                "{invalid}"
            );
        }
    }

    #[test]
    fn test_parse_mtu() {
        let v4 = ["10.0.0.1/24".parse().unwrap()];
        let v6 = ["fc00::1/112".parse().unwrap()];

        assert_eq!(parse_mtu(None, &v6).unwrap(), DEFAULT_WIREGUARD_MTU);
        assert_eq!(parse_mtu(Some("576"), &v4).unwrap(), 576);
        assert_eq!(parse_mtu(Some("1280"), &v6).unwrap(), 1280);
        assert!(parse_mtu(Some("575"), &v4).is_err());
        assert!(parse_mtu(Some("1279"), &v6).is_err());
        assert!(parse_mtu(Some("abc"), &v4).is_err());
    }
}
