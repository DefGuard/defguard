use serde::Serialize;
use time::PrimitiveDateTime;

use crate::db::{
    Id,
    models::{device_verification::DeviceVerification, proxy::Proxy},
};

// Used by the proxy manager to control proxies (start/shutdown).
pub enum ProxyControlMessage {
    StartConnection(Id),
    ShutdownConnection(Id),
    Purge(Id),
    /// Broadcast an already-provisioned certificate to all connected proxies.
    BroadcastHttpsCerts {
        cert_pem: String,
        key_pem: String,
    },
    ClearHttpsCerts,
    /// Broadcast public settings (Edge UI controls) to all connected proxies.
    BroadcastPublicSettings {
        display_password_reset: bool,
        display_download_step: bool,
        public_url: Option<String>,
    },
    BroadcastDeviceVerificationResolved(DeviceVerification<Id>),
}

#[derive(Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProxyInfo {
    pub id: Id,
    pub name: String,
    pub address: String,
    pub port: i32,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub connected_at: Option<PrimitiveDateTime>,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub disconnected_at: Option<PrimitiveDateTime>,
    pub version: Option<String>,
    pub enabled: bool,
    pub certificate_serial: Option<String>,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub certificate_expiry: Option<PrimitiveDateTime>,
    #[serde(with = "crate::datetime::serde_naive")]
    pub modified_at: PrimitiveDateTime,
    pub modified_by: String,
}

impl From<Proxy<Id>> for ProxyInfo {
    fn from(value: Proxy<Id>) -> Self {
        Self {
            id: value.id,
            name: value.name,
            address: value.address,
            port: value.port,
            connected_at: value.connected_at,
            disconnected_at: value.disconnected_at,
            version: value.version,
            enabled: value.enabled,
            certificate_serial: value.certificate_serial,
            certificate_expiry: value.certificate_expiry,
            modified_at: value.modified_at,
            modified_by: value.modified_by,
        }
    }
}
