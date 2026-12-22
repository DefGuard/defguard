ALTER TABLE device_identity
    DROP CONSTRAINT device_identity_android_attestation_backend,
    DROP COLUMN android_attestation;
