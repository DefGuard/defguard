DELETE FROM device_identity_challenge WHERE purpose = 'mfa_start';

-- PostgreSQL cannot remove an enum label in place.
ALTER TABLE device_identity_challenge DROP CONSTRAINT device_identity_challenge_location;
ALTER TYPE challenge_purpose RENAME TO challenge_purpose_with_mfa_start;
CREATE TYPE challenge_purpose AS ENUM ('polling', 'posture_connection', 'mfa_connection');
ALTER TABLE device_identity_challenge
    ALTER COLUMN purpose TYPE challenge_purpose USING purpose::text::challenge_purpose;
DROP TYPE challenge_purpose_with_mfa_start;

ALTER TABLE device_identity_challenge
    ADD CONSTRAINT device_identity_challenge_location CHECK (
        (purpose = 'polling' AND location_id IS NULL AND mfa_session_id IS NULL AND mfa_session_token_hash IS NULL)
        OR (purpose = 'posture_connection' AND location_id IS NOT NULL AND mfa_session_id IS NULL AND mfa_session_token_hash IS NULL)
        OR (purpose = 'mfa_connection' AND location_id IS NOT NULL AND mfa_session_id IS NOT NULL AND mfa_session_token_hash IS NOT NULL)
    );
