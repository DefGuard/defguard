pub mod gateway_conversions;

use std::fmt;

mod generated {
    pub mod defguard {
        pub mod proxy {
            pub mod v2 {
                tonic::include_proto!("defguard.proxy.v2");
            }
        }

        pub mod gateway {
            pub mod v2 {
                tonic::include_proto!("defguard.gateway.v2");
            }
        }

        pub mod worker {
            pub mod v1 {
                tonic::include_proto!("defguard.worker.v1");
            }
        }

        pub mod enterprise {
            pub mod attestation {
                pub mod v2 {
                    tonic::include_proto!("defguard.enterprise.attestation.v2");
                }
            }
            pub mod firewall {
                pub mod v2 {
                    tonic::include_proto!("defguard.enterprise.firewall.v2");
                }
            }
            pub mod monitor {
                pub mod v2 {
                    tonic::include_proto!("defguard.enterprise.monitor.v2");
                }
            }
            pub mod posture {
                pub mod v2 {
                    tonic::include_proto!("defguard.enterprise.posture.v2");
                }
            }
        }

        pub mod client_types {
            tonic::include_proto!("defguard.client_types");
        }

        pub mod common {
            pub mod v2 {
                tonic::include_proto!("defguard.common.v2");
            }
        }

        pub mod client_common {
            pub mod v2 {
                tonic::include_proto!("defguard.client_common.v2");
            }
        }
    }
}

pub mod proxy {
    pub use crate::generated::defguard::proxy::v2::*;
}

pub mod gateway {
    pub use crate::generated::defguard::gateway::v2::*;
}

pub mod worker {
    pub use crate::generated::defguard::worker::v1::*;
}

pub mod enterprise {
    pub mod attestation {
        pub use crate::generated::defguard::enterprise::attestation::v2::*;
    }
    pub mod firewall {
        pub use crate::generated::defguard::enterprise::firewall::v2::*;
    }
    pub mod monitor {
        pub use crate::generated::defguard::enterprise::monitor::v2::*;
    }
    pub mod posture {
        pub use crate::generated::defguard::enterprise::posture::v2::*;
    }
}

pub mod client_types {
    pub use crate::generated::defguard::client_types::*;
}

pub mod common {
    pub use crate::generated::defguard::common::v2::*;
}

pub mod client_common {
    pub use crate::generated::defguard::client_common::v2::*;
}

use defguard_common::{
    db::{
        Id,
        models::{
            ConnectionDirection, ConnectionStatus, Device, User, WireguardNetwork,
            vpn_client_session::VpnClientMfaMethod,
            wireguard::{LocationMfaMode, ServiceLocationMode},
        },
    },
    gateway_types::{FirewallConfig, WireguardPeer},
};
use serde::Serialize;
use tonic::{Code, Status};

use self::{
    client_types::MfaMethod,
    enterprise::monitor::{Direction, Status as ConnStatus},
    proxy::{CoreError, CoreErrorCode},
};
use crate::gateway::Configuration;

// Client MFA methods
impl fmt::Display for MfaMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Totp => "TOTP",
            Self::Email => "Email",
            Self::Oidc => "OIDC",
            Self::Biometric => "Biometric",
            Self::MobileApprove => "MobileApprove",
            Self::Fido2 => "FIDO2",
        })
    }
}

impl Serialize for MfaMethod {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match *self {
            Self::Totp => serializer.serialize_unit_variant("MfaMethod", 0, "Totp"),
            Self::Email => serializer.serialize_unit_variant("MfaMethod", 1, "Email"),
            Self::Oidc => serializer.serialize_unit_variant("MfaMethod", 2, "Oidc"),
            Self::Biometric => serializer.serialize_unit_variant("MfaMethod", 3, "Biometric"),
            Self::MobileApprove => {
                serializer.serialize_unit_variant("MfaMethod", 4, "MobileApprove")
            }
            Self::Fido2 => serializer.serialize_unit_variant("MfaMethod", 5, "Fido2"),
        }
    }
}

/// Fails for `Unspecified`, which prost also uses for unknown values.
impl TryFrom<Direction> for ConnectionDirection {
    type Error = ();

    fn try_from(direction: Direction) -> Result<Self, Self::Error> {
        match direction {
            Direction::Unspecified => Err(()),
            Direction::Inbound => Ok(Self::Inbound),
            Direction::Outbound => Ok(Self::Outbound),
        }
    }
}

/// Fails for `Unspecified`, which prost also uses for unknown values.
impl TryFrom<ConnStatus> for ConnectionStatus {
    type Error = ();

    fn try_from(status: ConnStatus) -> Result<Self, Self::Error> {
        match status {
            ConnStatus::Unspecified => Err(()),
            ConnStatus::Allowed => Ok(Self::Allowed),
            ConnStatus::Blocked => Ok(Self::Blocked),
        }
    }
}

impl From<MfaMethod> for VpnClientMfaMethod {
    fn from(val: MfaMethod) -> Self {
        match val {
            MfaMethod::Totp => Self::Totp,
            MfaMethod::Email => Self::Email,
            MfaMethod::Oidc => Self::Oidc,
            MfaMethod::Biometric => Self::Biometric,
            MfaMethod::MobileApprove => Self::MobileApprove,
            MfaMethod::Fido2 => Self::Fido2,
        }
    }
}

impl From<VpnClientMfaMethod> for MfaMethod {
    fn from(val: VpnClientMfaMethod) -> Self {
        match val {
            VpnClientMfaMethod::Totp => Self::Totp,
            VpnClientMfaMethod::Email => Self::Email,
            VpnClientMfaMethod::Oidc => Self::Oidc,
            VpnClientMfaMethod::Biometric => Self::Biometric,
            VpnClientMfaMethod::MobileApprove => Self::MobileApprove,
            VpnClientMfaMethod::Fido2 => Self::Fido2,
        }
    }
}

impl From<Status> for CoreError {
    fn from(status: Status) -> Self {
        Self {
            status_code: status.code().into(),
            message: status.message().into(),
            ..Default::default()
        }
    }
}

impl CoreError {
    pub fn unauthenticated(message: impl Into<String>) -> Self {
        Self {
            status_code: Code::Unauthenticated.into(),
            message: message.into(),
            ..Default::default()
        }
    }

    /// Attaches the reason the proxy uses to pick a user-facing message.
    #[must_use]
    pub fn with_code(mut self, code: CoreErrorCode) -> Self {
        self.set_code(code);
        self
    }

    /// An `invalid_argument` error carrying a caller-facing message.
    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self {
            status_code: tonic::Code::InvalidArgument.into(),
            message: message.into(),
            ..Default::default()
        }
    }

    /// An `internal` error carrying a caller-facing message.
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            status_code: tonic::Code::Internal.into(),
            message: message.into(),
            ..Default::default()
        }
    }

    /// A `not_found` error carrying a caller-facing message.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            status_code: tonic::Code::NotFound.into(),
            message: message.into(),
            ..Default::default()
        }
    }

    /// A `failed_precondition` error carrying a caller-facing message.
    pub fn failed_precondition(message: impl Into<String>) -> Self {
        Self {
            status_code: tonic::Code::FailedPrecondition.into(),
            message: message.into(),
            ..Default::default()
        }
    }

    pub fn permission_denied(message: impl Into<String>) -> Self {
        Self {
            status_code: tonic::Code::PermissionDenied.into(),
            message: message.into(),
            ..Default::default()
        }
    }

    pub fn aborted(message: impl Into<String>) -> Self {
        Self {
            status_code: tonic::Code::Aborted.into(),
            message: message.into(),
            ..Default::default()
        }
    }
}

impl From<Device<Id>> for client_types::Device {
    fn from(device: Device<Id>) -> Self {
        Self {
            id: device.id,
            name: device.name,
            pubkey: device.wireguard_pubkey,
            user_id: device.user_id,
            created_at: device.created.assume_utc().unix_timestamp(),
        }
    }
}

impl From<User<Id>> for client_types::AdminInfo {
    fn from(admin: User<Id>) -> Self {
        Self {
            name: format!("{} {}", admin.first_name, admin.last_name),
            phone_number: admin.phone,
            email: admin.email,
        }
    }
}

impl From<LocationMfaMode> for client_types::LocationMfaMode {
    fn from(value: LocationMfaMode) -> Self {
        match value {
            LocationMfaMode::Disabled => Self::Disabled,
            LocationMfaMode::Internal => Self::Internal,
            LocationMfaMode::External => Self::External,
        }
    }
}

impl From<ServiceLocationMode> for client_types::ServiceLocationMode {
    fn from(value: ServiceLocationMode) -> Self {
        match value {
            ServiceLocationMode::Disabled => Self::Disabled,
            ServiceLocationMode::PreLogon => Self::Prelogon,
            ServiceLocationMode::AlwaysOn => Self::Alwayson,
        }
    }
}

impl Configuration {
    pub fn new(
        location: &WireguardNetwork<Id>,
        peers: Vec<WireguardPeer>,
        maybe_firewall_config: Option<FirewallConfig>,
        connection_monitoring: bool,
    ) -> Self {
        Self {
            name: location.name.clone(),
            port: location.port.cast_unsigned(),
            private_key: location.prvkey.clone(),
            addresses: location.address().iter().map(ToString::to_string).collect(),
            peers: peers.into_iter().map(Into::into).collect(),
            firewall_config: maybe_firewall_config.map(Into::into),
            mtu: location.mtu.cast_unsigned(),
            fwmark: location.fwmark as u32,
            connection_monitoring,
        }
    }
}
