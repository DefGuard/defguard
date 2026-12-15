use serde::{Deserialize, Serialize};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tracing::info;

pub mod models;
pub mod wireguard_key;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Eq, Default, Hash)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct NoId;
pub type Id = i64;

// helper for easier migration handling with a custom `migration` folder location
// reference: https://docs.rs/sqlx/latest/sqlx/attr.test.html#automatic-migrations-requires-migrate-feature
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Initializes and migrates postgres database. Returns DB pool object.
pub async fn init_db(
    host: &str,
    port: u16,
    name: &str,
    user: &str,
    password: &str,
    pool_size: u32,
) -> PgPool {
    info!("Initializing DB pool");
    let opts = PgConnectOptions::new()
        .host(host)
        .port(port)
        .username(user)
        .password(password)
        .database(name);
    let pool = PgPoolOptions::new()
        .max_connections(pool_size)
        .connect_with(opts)
        .await
        .expect("Database connection failed");
    MIGRATOR
        .run(&pool)
        .await
        .expect("Cannot run database migrations.");
    pool
}

// Helper function to instantiate pool manually as a workaround for issues with `sqlx::test` macro
// reference: https://github.com/launchbadge/sqlx/issues/2567#issuecomment-2009849261
pub async fn setup_pool(options: PgConnectOptions) -> PgPool {
    // Cloning a migrated template beats running migrations per test.
    let cloned = clone_test_template(&options).await.unwrap_or_else(|err| {
        eprintln!("Test DB template unavailable, running migrations instead: {err}");
        false
    });
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
        .unwrap();
    if !cloned {
        MIGRATOR
            .run(&pool)
            .await
            .expect("Cannot run database migrations.");
    }
    pool
}

// Named by `#[sqlx::test]`, which drops them afterwards.
const TEST_DB_PREFIX: &str = "_sqlx_test_";
// Also matched by `drop_test_dbs.sh`.
const TEMPLATE_PREFIX: &str = "_defguard_test_tpl_";

async fn ddl(conn: &mut sqlx::PgConnection, sql: String) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(conn)
        .await
        .map(drop)
}

async fn db_exists(conn: &mut sqlx::PgConnection, name: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
        .bind(name)
        .fetch_one(conn)
        .await
}

/// Replace the test database with a migrated template clone; returns whether it cloned.
async fn clone_test_template(options: &PgConnectOptions) -> Result<bool, sqlx::Error> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    use sqlx::{Connection, PgConnection, postgres::PgAdvisoryLock};

    let Some(test_db) = options
        .get_database()
        .filter(|db| db.starts_with(TEST_DB_PREFIX))
    else {
        return Ok(false);
    };

    // Changed migrations get a fresh template.
    let mut hasher = DefaultHasher::new();
    for migration in MIGRATOR.iter() {
        migration.version.hash(&mut hasher);
        migration.checksum.hash(&mut hasher);
    }
    let template = format!("{TEMPLATE_PREFIX}{:016x}", hasher.finish());

    let admin_options = match std::env::var("DATABASE_URL") {
        Ok(url) => url.parse::<PgConnectOptions>()?,
        Err(_) => options.clone().database("postgres"),
    };
    let mut admin = PgConnection::connect_with(&admin_options).await?;

    if !db_exists(&mut admin, &template).await? {
        // Other test processes may be building it too.
        let mut guard = PgAdvisoryLock::new(&template).acquire(admin).await?;
        let locked = guard.as_mut();
        if !db_exists(locked, &template).await? {
            // Old templates and half-built `_build` leftovers.
            let stale: Vec<String> = sqlx::query_scalar(
                "SELECT datname FROM pg_database WHERE starts_with(datname, $1)",
            )
            .bind(TEMPLATE_PREFIX)
            .fetch_all(&mut *locked)
            .await?;
            for name in stale {
                ddl(
                    locked,
                    format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
                )
                .await?;
            }
            let build = format!("{template}_build");
            ddl(locked, format!("CREATE DATABASE \"{build}\"")).await?;
            let mut conn = PgConnection::connect_with(&options.clone().database(&build)).await?;
            MIGRATOR.run(&mut conn).await?;
            conn.close().await?;
            // Rename last so a crash never leaves a half-built template.
            ddl(
                locked,
                format!("ALTER DATABASE \"{build}\" RENAME TO \"{template}\""),
            )
            .await?;
        }
        admin = guard.release_now().await?;
    }

    // Separate queries: database DDL can't run in a transaction.
    ddl(&mut admin, format!("DROP DATABASE IF EXISTS \"{test_db}\"")).await?;
    // Measured faster than WAL_LOG under parallel tests.
    let cloned = ddl(
        &mut admin,
        format!("CREATE DATABASE \"{test_db}\" TEMPLATE \"{template}\" STRATEGY FILE_COPY"),
    )
    .await;
    if let Err(err) = cloned {
        // The migration fallback needs a database to connect to.
        ddl(&mut admin, format!("CREATE DATABASE \"{test_db}\"")).await?;
        return Err(err);
    }
    admin.close().await?;
    Ok(true)
}

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TriggerOperation {
    Insert,
    Update,
    Delete,
}

#[derive(Deserialize)]
pub struct ChangeNotification {
    pub operation: TriggerOperation,
    pub id: Id,
}
