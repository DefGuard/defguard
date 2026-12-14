use std::net::IpAddr;

use axum::{extract::State, http::StatusCode};
use axum_extra::extract::Query;
use defguard_common::{
    datetime::to_primitive_utc,
    db::{
        Id,
        models::connection_event::{ConnectionDirection, ConnectionStatus},
    },
};
use sqlx::{Encode, FromRow, Postgres, QueryBuilder, Type, postgres::PgHasArrayType, query_as};
use time::{OffsetDateTime, PrimitiveDateTime};

use super::{EnterpriseTierFeature, LicenseGated};
#[cfg(feature = "openapi")]
use crate::handlers::ApiErrorResponse;
use crate::{
    appstate::AppState,
    auth::AdminRole,
    enterprise::db::models::acl::{
        AclError, ParsedDestination, PortRange, parse_destination_addresses, parse_ports,
    },
    handlers::{
        ApiResponse, ApiResult,
        pagination::{PaginatedApiResponse, PaginatedApiResult, PaginationParams, SortOrder},
    },
};

/// Joins resolving names of the location, Gateway, ACL rule and device.
const NAME_JOINS: &str = " JOIN wireguard_network wn ON wn.id = ce.location_id \
    LEFT JOIN gateway g ON g.id = ce.gateway_id \
    LEFT JOIN aclrule r ON r.id = ce.rule_id \
    LEFT JOIN device d ON d.id = ce.device_id ";

#[derive(Debug, Deserialize)]
pub struct FilterParams {
    #[serde(default, with = "defguard_common::datetime::serde_rfc3339::option")]
    pub from: Option<OffsetDateTime>,
    #[serde(default, with = "defguard_common::datetime::serde_rfc3339::option")]
    pub until: Option<OffsetDateTime>,
    #[serde(default)]
    pub status: Vec<ConnectionStatus>,
    #[serde(default)]
    pub direction: Vec<ConnectionDirection>,
    #[serde(default)]
    pub protocol: Vec<i32>,
    #[serde(default)]
    pub location: Vec<Id>,
    #[serde(default)]
    pub gateway: Vec<Id>,
    #[serde(default)]
    pub rule: Vec<Id>,
    #[serde(default)]
    pub device: Vec<Id>,
    #[serde(default)]
    pub user: Vec<Id>,
    /// Source addresses in ACL destination syntax.
    pub source: Option<String>,
    /// Destination addresses in ACL destination syntax.
    pub destination: Option<String>,
    /// Destination ports in ACL port syntax.
    pub port: Option<String>,
    pub search: Option<String>,
}

impl FilterParams {
    fn search_term(&self) -> Option<&str> {
        self.search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn parse(&self) -> Result<ParsedFilters, AclError> {
        Ok(ParsedFilters {
            source: parse_destination_addresses(self.source.as_deref().unwrap_or_default())?,
            destination: parse_destination_addresses(
                self.destination.as_deref().unwrap_or_default(),
            )?,
            ports: parse_ports(self.port.as_deref().unwrap_or_default())?,
        })
    }
}

struct ParsedFilters {
    source: ParsedDestination,
    destination: ParsedDestination,
    ports: Vec<PortRange>,
}

#[derive(Debug, Deserialize)]
pub struct SortParams {
    #[serde(default)]
    pub sort_by: SortKey,
    #[serde(default)]
    pub sort_order: SortOrder,
}

#[derive(Clone, Copy, Debug, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    #[default]
    Timestamp,
    UploadBytes,
    DownloadBytes,
    Count,
}

impl SortKey {
    const fn column(self) -> &'static str {
        match self {
            Self::Timestamp => "timestamp",
            Self::UploadBytes => "upload_bytes",
            Self::DownloadBytes => "download_bytes",
            Self::Count => "count",
        }
    }
}

/// Connection event as returned by the API.
#[derive(Debug, FromRow, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ApiConnectionEvent {
    pub id: Id,
    #[serde(with = "defguard_common::datetime::serde_naive")]
    pub timestamp: PrimitiveDateTime,
    pub direction: ConnectionDirection,
    pub status: ConnectionStatus,
    /// IANA protocol number (e.g. 6 for TCP, 17 for UDP).
    pub protocol: i32,
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub source_ip: IpAddr,
    pub source_port: Option<i32>,
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub destination_ip: IpAddr,
    pub destination_port: Option<i32>,
    pub location_id: Id,
    pub location_name: String,
    pub gateway_id: Id,
    /// `None` if the Gateway has been deleted.
    pub gateway_name: Option<String>,
    /// `None` if the default policy applied.
    pub rule_id: Option<Id>,
    /// `None` if no rule matched or the rule has been deleted.
    pub rule_name: Option<String>,
    /// VPN device matched by address on arrival.
    pub device_id: Option<Id>,
    /// `None` if no device matched or the device has been deleted.
    pub device_name: Option<String>,
    /// Bytes sent by the VPN device.
    pub upload_bytes: i64,
    /// Bytes received by the VPN device.
    pub download_bytes: i64,
    /// Number of aggregated packets.
    pub count: i64,
}

#[derive(Debug, FromRow, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FilterOption {
    pub id: Id,
    pub name: String,
    /// Disambiguates options sharing a name: location of a Gateway, owner of a device.
    pub context: Option<String>,
}

/// Values offered by connection event filters.
#[derive(Debug, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionEventFilterOptions {
    pub locations: Vec<FilterOption>,
    pub gateways: Vec<FilterOption>,
    pub rules: Vec<FilterOption>,
    pub devices: Vec<FilterOption>,
    pub users: Vec<FilterOption>,
}

/// List connection events
///
/// Traffic flows reported by Gateways. Supports filtering by time range, status, direction,
/// protocol, location, Gateway, ACL rule, device, device owner, source and destination addresses
/// and destination port, plus a free-text search over IP addresses and names of the related
/// objects.
/// Requires an Enterprise license.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/api/v1/connection_event",
    tag = "connection events",
    params(
        ("page" = Option<u32>, Query, description = "Page number. Defaults to 1."),
        ("per_page" = Option<u32>, Query, description = "Number of items per page, from 1 to 100. Defaults to 50."),
        ("from" = Option<String>, Query, description = "Start of the reported period as an RFC 3339 timestamp."),
        ("until" = Option<String>, Query, description = "End of the reported period as an RFC 3339 timestamp."),
        ("status" = Option<String>, Query, description = "Filter by status: `allowed` or `blocked`. Repeatable."),
        ("direction" = Option<String>, Query, description = "Filter by direction: `inbound` or `outbound`. Repeatable."),
        ("protocol" = Option<i32>, Query, description = "Filter by IANA protocol number. Repeatable."),
        ("location" = Option<i64>, Query, description = "Filter by location ID. Repeatable."),
        ("gateway" = Option<i64>, Query, description = "Filter by Gateway ID. Repeatable."),
        ("rule" = Option<i64>, Query, description = "Filter by ACL rule ID. Repeatable."),
        ("device" = Option<i64>, Query, description = "Filter by device ID. Repeatable."),
        ("user" = Option<i64>, Query, description = "Filter by ID of the user owning the device. Repeatable."),
        ("source" = Option<String>, Query, description = "Filter by source address: comma-separated IP addresses, CIDR networks and address ranges, e.g. `10.0.0.0/24, 10.1.1.1-10.1.1.20`."),
        ("destination" = Option<String>, Query, description = "Filter by destination address, in the same format as `source`."),
        ("port" = Option<String>, Query, description = "Filter by destination port: comma-separated ports and port ranges, e.g. `22, 443, 8000-9000`."),
        ("search" = Option<String>, Query, description = "Free-text search across IP addresses, and names of the location, Gateway, ACL rule and device."),
        ("sort_by" = Option<String>, Query, description = "Sort key: `timestamp`, `upload_bytes`, `download_bytes`, or `count`. Defaults to `timestamp`."),
        ("sort_order" = Option<String>, Query, description = "Sort direction: `asc` or `desc`. Defaults to `desc`."),
    ),
    responses(
        (status = 200, description = "Paginated list of connection events.", body = PaginatedApiResponse<ApiConnectionEvent>),
        (status = 401, description = "Session is missing or invalid.", body = ApiErrorResponse, example = json!({"msg": "Session is required"})),
        (status = 403, description = "Admin role or Enterprise license required.", body = ApiErrorResponse, example = json!({"msg": "Enterprise features are disabled"})),
        (status = 422, description = "Invalid address or port filter.", body = ApiErrorResponse, example = json!({"msg": "Unprocessable entity"})),
        (status = 500, description = "Unable to list connection events.", body = ApiErrorResponse, example = json!({"msg": "Internal server error"})),
    ),
    security(
        ("cookie" = []),
        ("api_token" = [])
    )
))]
pub async fn list_connection_events(
    _admin: AdminRole,
    _license: LicenseGated<EnterpriseTierFeature>,
    State(appstate): State<AppState>,
    Query(pagination): Query<PaginationParams>,
    Query(filters): Query<FilterParams>,
    Query(sorting): Query<SortParams>,
) -> PaginatedApiResult<ApiConnectionEvent> {
    debug!("Fetching connection events with filters {filters:?} and pagination {pagination}");
    let parsed = filters.parse()?;

    // Page first, then join names, so rows skipped by OFFSET are never joined.
    let mut query_builder = QueryBuilder::<Postgres>::new(
        "SELECT ce.id, ce.timestamp, ce.direction, ce.status, ce.protocol, \
        ce.source_ip, ce.source_port, ce.destination_ip, ce.destination_port, \
        ce.location_id, wn.name location_name, ce.gateway_id, g.name gateway_name, \
        ce.rule_id, r.name rule_name, ce.device_id, d.name device_name, \
        ce.upload_bytes, ce.download_bytes, ce.count \
        FROM (SELECT ce.*",
    );
    push_filtered_source(&mut query_builder, &filters, &parsed);
    push_sorting(&mut query_builder, &sorting);
    query_builder
        .push(" LIMIT ")
        .push_bind(i64::from(pagination.per_page()))
        .push(" OFFSET ")
        .push_bind(i64::from(pagination.offset()))
        .push(") ce");
    query_builder.push(NAME_JOINS);
    push_sorting(&mut query_builder, &sorting);

    let mut count_query_builder = QueryBuilder::new("SELECT COUNT(*)");
    push_filtered_source(&mut count_query_builder, &filters, &parsed);

    let (events, total_items) = tokio::try_join!(
        query_builder
            .build_query_as::<ApiConnectionEvent>()
            .fetch_all(&appstate.pool),
        count_query_builder
            .build_query_scalar::<i64>()
            .fetch_one(&appstate.pool),
    )?;

    Ok(PaginatedApiResponse::new(
        events,
        pagination,
        u32::try_from(total_items).unwrap_or(u32::MAX),
    ))
}

/// Get connection event filter options
///
/// Returns locations, Gateways, ACL rules, devices and users that connection events can be filtered by.
/// Requires an Enterprise license.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/api/v1/connection_event/filter_options",
    tag = "connection events",
    responses(
        (status = 200, description = "Filter options.", body = ConnectionEventFilterOptions),
        (status = 401, description = "Session is missing or invalid.", body = ApiErrorResponse, example = json!({"msg": "Session is required"})),
        (status = 403, description = "Admin role or Enterprise license required.", body = ApiErrorResponse, example = json!({"msg": "Enterprise features are disabled"})),
        (status = 500, description = "Unable to fetch filter options.", body = ApiErrorResponse, example = json!({"msg": "Internal server error"})),
    ),
    security(
        ("cookie" = []),
        ("api_token" = [])
    )
))]
pub async fn get_connection_event_filter_options(
    _admin: AdminRole,
    _license: LicenseGated<EnterpriseTierFeature>,
    State(appstate): State<AppState>,
) -> ApiResult {
    let pool = &appstate.pool;
    let (locations, gateways, rules, devices, users) = tokio::try_join!(
        query_as::<_, FilterOption>(
            "SELECT id, name, NULL context FROM wireguard_network ORDER BY name",
        )
        .fetch_all(pool),
        query_as::<_, FilterOption>(
            "SELECT g.id, g.name, wn.name context FROM gateway g \
            JOIN wireguard_network wn ON wn.id = g.location_id ORDER BY g.name, wn.name",
        )
        .fetch_all(pool),
        // Pending modifications point at their original rule, which is the one Gateways report.
        query_as::<_, FilterOption>(
            "SELECT id, name, NULL context FROM aclrule WHERE parent_id IS NULL ORDER BY name",
        )
        .fetch_all(pool),
        query_as::<_, FilterOption>(
            "SELECT d.id, d.name, u.username context FROM device d \
            JOIN \"user\" u ON u.id = d.user_id ORDER BY d.name, u.username",
        )
        .fetch_all(pool),
        query_as::<_, FilterOption>(
            "SELECT id, username name, \
            NULLIF(TRIM(CONCAT_WS(' ', first_name, last_name)), '') context \
            FROM \"user\" ORDER BY username",
        )
        .fetch_all(pool),
    )?;

    Ok(ApiResponse::json(
        ConnectionEventFilterOptions {
            locations,
            gateways,
            rules,
            devices,
            users,
        },
        StatusCode::OK,
    ))
}

/// Pushes `FROM ... WHERE ...` selecting connection events (aliased `ce`) matching `filters`.
fn push_filtered_source(
    query_builder: &mut QueryBuilder<Postgres>,
    filters: &FilterParams,
    parsed: &ParsedFilters,
) {
    let search_term = filters.search_term();

    query_builder.push(" FROM connection_event ce");
    // Name joins are only needed for search.
    if search_term.is_some() {
        query_builder.push(NAME_JOINS);
    }
    query_builder.push(" WHERE TRUE");

    if let Some(from) = filters.from {
        query_builder
            .push(" AND ce.timestamp >= ")
            .push_bind(to_primitive_utc(from));
    }
    if let Some(until) = filters.until {
        query_builder
            .push(" AND ce.timestamp <= ")
            .push_bind(to_primitive_utc(until));
    }
    push_any(query_builder, "ce.status", &filters.status);
    push_any(query_builder, "ce.direction", &filters.direction);
    push_any(query_builder, "ce.protocol", &filters.protocol);
    push_any(query_builder, "ce.location_id", &filters.location);
    push_any(query_builder, "ce.gateway_id", &filters.gateway);
    push_any(query_builder, "ce.rule_id", &filters.rule);
    push_any(query_builder, "ce.device_id", &filters.device);
    if !filters.user.is_empty() {
        query_builder
            .push(" AND ce.device_id IN (SELECT id FROM device WHERE user_id = ANY(")
            .push_bind(&filters.user)
            .push("))");
    }
    push_address_match(query_builder, "ce.source_ip", &parsed.source);
    push_address_match(query_builder, "ce.destination_ip", &parsed.destination);
    push_port_match(query_builder, &parsed.ports);
    if let Some(search_term) = search_term {
        query_builder
            .push(
                " AND CONCAT_WS(' ', host(ce.source_ip), host(ce.destination_ip), wn.name, \
                g.name, r.name, d.name) ILIKE ",
            )
            .push_bind(format!(
                "%{}%",
                crate::handlers::escape_like_pattern(search_term)
            ))
            .push(r" ESCAPE '\' ");
    }
}

/// Restricts `column` to `values`, unless `values` is empty.
fn push_any<T>(query_builder: &mut QueryBuilder<Postgres>, column: &str, values: &[T])
where
    T: for<'q> Encode<'q, Postgres> + Type<Postgres> + PgHasArrayType,
{
    if !values.is_empty() {
        query_builder
            .push(" AND ")
            .push(column)
            .push(" = ANY(")
            .push_bind(values)
            .push(")");
    }
}

/// Restricts `column` to addresses within any of the networks or ranges of `destination`, unless
/// it has none.
fn push_address_match(
    query_builder: &mut QueryBuilder<Postgres>,
    column: &str,
    destination: &ParsedDestination,
) {
    if destination.addrs.is_empty() && destination.ranges.is_empty() {
        return;
    }
    query_builder.push(" AND (FALSE");
    if !destination.addrs.is_empty() {
        query_builder
            .push(" OR ")
            .push(column)
            .push(" <<= ANY(")
            .push_bind(destination.addrs.clone())
            .push(")");
    }
    for (start, end) in &destination.ranges {
        query_builder
            .push(" OR ")
            .push(column)
            .push(" BETWEEN ")
            .push_bind(*start)
            .push(" AND ")
            .push_bind(*end);
    }
    query_builder.push(")");
}

/// Restricts the destination port to `ports`, unless it is empty.
fn push_port_match(query_builder: &mut QueryBuilder<Postgres>, ports: &[PortRange]) {
    if ports.is_empty() {
        return;
    }
    query_builder.push(" AND (FALSE");
    for range in ports {
        query_builder
            .push(" OR ce.destination_port BETWEEN ")
            .push_bind(i32::from(*range.0.start()))
            .push(" AND ")
            .push_bind(i32::from(*range.0.end()));
    }
    query_builder.push(")");
}

fn push_sorting(query_builder: &mut QueryBuilder<Postgres>, sorting: &SortParams) {
    let order = sorting.sort_order.as_sql();
    query_builder
        .push(" ORDER BY ce.")
        .push(sorting.sort_by.column())
        .push(" ")
        .push(order)
        .push(", ce.id ")
        .push(order);
}
