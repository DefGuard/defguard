ALTER TABLE wireguard_network ADD COLUMN connection_monitoring boolean NOT NULL DEFAULT false;

ALTER TABLE settings
    ADD COLUMN enable_connection_event_purge boolean NOT NULL DEFAULT true,
    ADD COLUMN connection_event_purge_frequency_hours int4 NOT NULL DEFAULT 24,
    ADD COLUMN connection_event_purge_threshold_days int4 NOT NULL DEFAULT 30;
