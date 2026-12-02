use std::fmt;

use model_derive::Model;
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, query, query_as, query_scalar};
use time::PrimitiveDateTime;

use crate::{
    datetime::{now_utc, trunc_micros},
    db::{Id, NoId},
};

#[derive(Clone, Deserialize, Model, Serialize, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Gateway<I = NoId> {
    #[cfg_attr(feature = "openapi", schema(value_type = i64))]
    pub id: I,
    pub location_id: Id,
    pub name: String,
    pub address: String,
    pub port: i32,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub connected_at: Option<PrimitiveDateTime>,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub disconnected_at: Option<PrimitiveDateTime>,
    pub certificate_serial: Option<String>,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub certificate_expiry: Option<PrimitiveDateTime>,
    pub version: Option<String>,
    pub enabled: bool,
    #[serde(with = "crate::datetime::serde_naive")]
    pub modified_at: PrimitiveDateTime,
    pub modified_by: String,
    #[serde(skip)]
    pub core_client_cert_der: Option<Vec<u8>>,
    #[serde(skip)]
    pub core_client_cert_key_der: Option<Vec<u8>>,
    #[serde(default, with = "crate::datetime::serde_naive::option")]
    pub core_client_cert_expiry: Option<PrimitiveDateTime>,
}

impl fmt::Debug for Gateway<Id> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gateway")
            .field("id", &self.id)
            .field("location_id", &self.location_id)
            .field("name", &self.name)
            .field("address", &self.address)
            .field("port", &self.port)
            .field("connected_at", &self.connected_at)
            .field("disconnected_at", &self.disconnected_at)
            .field("certificate_serial", &self.certificate_serial)
            .field("certificate_expiry", &self.certificate_expiry)
            .field("version", &self.version)
            .field("enabled", &self.enabled)
            .field("modified_at", &self.modified_at)
            .field("modified_by", &self.modified_by)
            .field(
                "core_client_cert_der",
                &self.core_client_cert_der.as_ref().map(|_| "<redacted>"),
            )
            .field("core_client_cert_key_der", &"<redacted>")
            .field("core_client_cert_expiry", &self.core_client_cert_expiry)
            .finish()
    }
}

impl<I> Gateway<I> {
    pub fn is_connected(&self) -> bool {
        if let (Some(connected_at), Some(disconnected_at)) =
            (self.connected_at, self.disconnected_at)
        {
            disconnected_at <= connected_at
        } else {
            self.connected_at.is_some()
        }
    }

    /// Return address and port as URL with HTTP scheme.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}:{}", self.address, self.port)
    }
}

impl Gateway {
    #[must_use]
    pub fn new<S: Into<String>>(
        network_id: Id,
        name: S,
        address: S,
        port: i32,
        modified_by: S,
    ) -> Self {
        // FIXME: this is a workaround for reducing timestamp precision.
        // `time` has nanosecond precision by default, while Postgres only does microseconds.
        // It avoids issues when comparing to objects fetched from DB.
        let modified_at = trunc_micros(now_utc());

        Self {
            id: NoId,
            location_id: network_id,
            name: name.into(),
            address: address.into(),
            port,
            connected_at: None,
            disconnected_at: None,
            certificate_serial: None,
            certificate_expiry: None,
            version: None,
            enabled: true,
            modified_by: modified_by.into(),
            modified_at,
            core_client_cert_der: None,
            core_client_cert_key_der: None,
            core_client_cert_expiry: None,
        }
    }
}

impl Gateway<Id> {
    /// Mark all gateways currently considered connected as disconnected.
    pub async fn mark_all_disconnected<'e, E>(executor: E) -> sqlx::Result<()>
    where
        E: PgExecutor<'e>,
    {
        query!(
            "UPDATE gateway \
			 SET disconnected_at = NOW() \
			 WHERE connected_at IS NOT NULL \
			 AND (disconnected_at IS NULL OR disconnected_at <= connected_at)",
        )
        .execute(executor)
        .await?;

        Ok(())
    }

    pub async fn find_by_location_id<'e, E>(executor: E, location_id: Id) -> sqlx::Result<Vec<Self>>
    where
        E: PgExecutor<'e>,
    {
        query_as!(
            Self,
            "SELECT * FROM gateway WHERE location_id = $1 ORDER BY id",
            location_id
        )
        .fetch_all(executor)
        .await
    }

    /// Update `connected_at` to the current time and save it to the database.
    pub async fn touch_connected<'e, E>(&mut self, executor: E) -> sqlx::Result<()>
    where
        E: PgExecutor<'e>,
    {
        self.connected_at = Some(now_utc());
        query!(
            "UPDATE gateway SET connected_at = $2 WHERE id = $1",
            self.id,
            self.connected_at
        )
        .execute(executor)
        .await?;

        Ok(())
    }

    /// Set `disconnected_at` to the current time and save it to the database.
    pub async fn touch_disconnected<'e, E>(&mut self, executor: E) -> sqlx::Result<()>
    where
        E: PgExecutor<'e>,
    {
        self.disconnected_at = Some(now_utc());
        query!(
            "UPDATE gateway SET disconnected_at = $2 WHERE id = $1",
            self.id,
            self.disconnected_at
        )
        .execute(executor)
        .await?;

        Ok(())
    }

    pub async fn delete_by_id<'e, E>(executor: E, id: Id) -> sqlx::Result<()>
    where
        E: PgExecutor<'e>,
    {
        query!("DELETE FROM \"gateway\" WHERE id = $1", id,)
            .execute(executor)
            .await?;

        Ok(())
    }

    pub async fn find_by_url<'e, E>(
        executor: E,
        address: &str,
        port: u16,
    ) -> sqlx::Result<Option<Self>>
    where
        E: PgExecutor<'e>,
    {
        let record = query_as!(
            Self,
            "SELECT * FROM gateway WHERE address = $1 AND port = $2",
            address,
            i32::from(port)
        )
        .fetch_optional(executor)
        .await?;

        Ok(record)
    }

    /// Keep one enabled Gateway per location. Used for expired licence.
    pub async fn leave_one_enabled<'e, E>(executor: E) -> sqlx::Result<()>
    where
        E: PgExecutor<'e>,
    {
        let result = query_scalar!(
            "UPDATE gateway SET enabled = false WHERE enabled AND id NOT IN (\
            SELECT DISTINCT ON (location_id) id FROM gateway WHERE enabled ORDER BY location_id, id
            )"
        )
        .execute(executor)
        .await?;

        tracing::debug!("Disabled {} Gateways", result.rows_affected());

        Ok(())
    }

    /// For `GatewayHandler`, return `true` if the gateway must be restarted.
    ///
    /// Other fields are ignored, because the handler itself updates them via `gateway.save()`,
    /// and restarting on those would loop forever.
    #[must_use]
    pub fn needs_restart(&self, other: &Self) -> bool {
        self.location_id != other.location_id
            || self.address != other.address
            || self.port != other.port
            || self.enabled != other.enabled
            || self.core_client_cert_der != other.core_client_cert_der
            || self.core_client_cert_key_der != other.core_client_cert_key_der
    }
}

impl fmt::Display for Gateway<Id> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Gateway(ID {}; URL {}:{})",
            self.id, self.address, self.port
        )
    }
}
