-- Existing Android keys predate metadata collection. Do not infer claims for them.
ALTER TABLE device_identity
    ADD COLUMN android_attestation JSONB,
    ADD CONSTRAINT device_identity_android_attestation_backend CHECK (
        android_attestation IS NULL OR backend = 'android_keystore'
    );
