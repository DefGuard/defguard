ALTER TABLE settings
    DROP COLUMN enable_connection_event_purge,
    DROP COLUMN connection_event_purge_frequency_hours,
    DROP COLUMN connection_event_purge_threshold_days;

ALTER TABLE wireguard_network DROP COLUMN connection_monitoring;
