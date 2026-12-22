ALTER TYPE device_identity_backend ADD VALUE 'android_keystore';

-- PostgreSQL only permits using the new enum value after commit. Compare it as text here.
ALTER TABLE device_identity
    ADD COLUMN android_attestation JSONB,
    DROP CONSTRAINT device_identity_backend_fields,
    ADD CONSTRAINT device_identity_backend_fields CHECK (
        (backend = 'tpm' AND apple_sign_count IS NULL AND apple_key_id IS NULL
            AND android_attestation IS NULL)
        OR (backend = 'apple_app_attest' AND tpm_ek_public IS NULL AND tpm_ek_certificate_chain_der IS NULL
            AND android_attestation IS NULL)
        OR (backend::text = 'android_keystore' AND apple_sign_count IS NULL AND apple_key_id IS NULL
            AND tpm_ek_public IS NULL AND tpm_ek_certificate_chain_der IS NULL)
    );
