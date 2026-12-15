use defguard_common::{
    datetime::now_utc,
    db::models::{ConnectionEvent, Settings},
};
use sqlx::PgPool;
use tokio::time::{Instant, sleep};
use tracing::{error, info, instrument};

use super::PURGE_LOOP_SLEEP;

/// Delete connection events older than the threshold set in settings, at the frequency set in
/// settings. Settings are read on every iteration, so a change applies without a restart.
#[instrument(skip_all)]
pub async fn run_periodic_connection_event_purge(pool: PgPool) {
    info!("Starting periodic purge of connection events");
    let mut last_purge = None;
    loop {
        last_purge = purge_if_due(&pool, &Settings::get_current_settings(), last_purge).await;
        sleep(PURGE_LOOP_SLEEP).await;
    }
}

/// Returns the time of the last successful purge.
async fn purge_if_due(
    pool: &PgPool,
    settings: &Settings,
    last_purge: Option<Instant>,
) -> Option<Instant> {
    let due = settings.enable_connection_event_purge
        && last_purge.is_none_or(|at| at.elapsed() >= settings.connection_event_purge_frequency());
    if !due {
        return last_purge;
    }

    let threshold = now_utc() - settings.connection_event_purge_threshold();
    match ConnectionEvent::delete_older_than(pool, threshold).await {
        Ok(count) => {
            info!("Removed {count} connection events older than {threshold}");
            Some(Instant::now())
        }
        Err(err) => {
            error!("Error while purging connection events: {err}");
            last_purge
        }
    }
}

#[cfg(test)]
mod tests {
    use defguard_common::db::{
        Id, NoId,
        models::{
            ConnectionDirection, ConnectionStatus, WireguardNetwork,
            settings::{initialize_current_settings, update_current_settings},
        },
        setup_pool,
    };
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use time::Duration;

    use super::*;

    async fn add_event(pool: &PgPool, location_id: Id, age: Duration) {
        ConnectionEvent {
            id: NoId,
            location_id,
            gateway_id: 1,
            timestamp: now_utc() - age,
            direction: ConnectionDirection::Inbound,
            status: ConnectionStatus::Allowed,
            protocol: 17,
            source_ip: "10.0.0.2".parse().unwrap(),
            source_port: Some(5353),
            destination_ip: "10.0.0.1".parse().unwrap(),
            destination_port: Some(53),
            rule_id: None,
            device_id: None,
            upload_bytes: 1,
            download_bytes: 2,
            count: 1,
        }
        .save(pool)
        .await
        .unwrap();
    }

    #[sqlx::test]
    async fn test_purge_follows_connection_event_purge_settings(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;
        initialize_current_settings(&pool).await.unwrap();
        let location = WireguardNetwork::default().save(&pool).await.unwrap();
        add_event(&pool, location.id, Duration::days(10)).await;
        add_event(&pool, location.id, Duration::ZERO).await;

        // Defaults from the migration: enabled, purge daily, keep 30 days.
        let mut settings = Settings::get_current_settings();
        assert!(settings.enable_connection_event_purge);
        assert_eq!(settings.connection_event_purge_frequency_hours, 24);
        assert_eq!(settings.connection_event_purge_threshold_days, 30);

        settings.defguard_url = "https://defguard.example.com".into();
        settings.enable_connection_event_purge = false;
        settings.connection_event_purge_threshold_days = 7;
        update_current_settings(&pool, settings).await.unwrap();
        let mut settings = Settings::get(&pool).await.unwrap().unwrap();
        assert_eq!(settings.connection_event_purge_threshold_days, 7);

        // Disabled: nothing is deleted.
        assert_eq!(purge_if_due(&pool, &settings, None).await, None);
        assert_eq!(ConnectionEvent::count(&pool).await.unwrap(), 2);

        // Enabled: only events older than the threshold are deleted.
        settings.enable_connection_event_purge = true;
        let last_purge = purge_if_due(&pool, &settings, None).await;
        assert!(last_purge.is_some());
        assert_eq!(ConnectionEvent::count(&pool).await.unwrap(), 1);

        // Within the purge frequency, the next iteration deletes nothing.
        add_event(&pool, location.id, Duration::days(10)).await;
        assert_eq!(purge_if_due(&pool, &settings, last_purge).await, last_purge);
        assert_eq!(ConnectionEvent::count(&pool).await.unwrap(), 2);
    }
}
