ALTER TYPE challenge_purpose ADD VALUE 'mfa_start';

-- Compare the new label as text because PostgreSQL only permits using the enum value after commit.
ALTER TABLE device_identity_challenge
    DROP CONSTRAINT device_identity_challenge_location,
    ADD CONSTRAINT device_identity_challenge_location CHECK (
        (purpose = 'polling' AND location_id IS NULL AND mfa_session_id IS NULL AND mfa_session_token_hash IS NULL)
        OR (purpose = 'posture_connection' AND location_id IS NOT NULL AND mfa_session_id IS NULL AND mfa_session_token_hash IS NULL)
        OR (purpose::text = 'mfa_start' AND location_id IS NOT NULL AND mfa_session_id IS NULL AND mfa_session_token_hash IS NULL)
        OR (purpose = 'mfa_connection' AND location_id IS NOT NULL AND mfa_session_id IS NOT NULL AND mfa_session_token_hash IS NOT NULL)
    );
