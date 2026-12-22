ALTER TABLE device_identity
    DROP CONSTRAINT device_identity_backend_fields,
    DROP COLUMN android_attestation;

-- PostgreSQL cannot remove an enum label in place. The cast rejects rollback if
-- Android identities still exist rather than silently deleting or relabeling them.
ALTER TYPE device_identity_backend RENAME TO device_identity_backend_with_android;
CREATE TYPE device_identity_backend AS ENUM ('tpm', 'apple_app_attest');
ALTER TABLE device_identity
    ALTER COLUMN backend TYPE device_identity_backend USING backend::text::device_identity_backend;
DROP TYPE device_identity_backend_with_android;

ALTER TABLE device_identity
    ADD CONSTRAINT device_identity_backend_fields CHECK (
        (backend = 'tpm' AND apple_sign_count IS NULL AND apple_key_id IS NULL)
        OR (backend = 'apple_app_attest' AND tpm_ek_public IS NULL AND tpm_ek_certificate_chain_der IS NULL)
    );
