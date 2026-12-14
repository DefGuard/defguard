DELETE FROM throttle WHERE scope = 'mfa_config_code';

CREATE TYPE throttle_scope_old AS ENUM (
    'web_login',
    'vpn_mfa_code',
    'vpn_mfa_initiate'
);

ALTER TABLE throttle
    ALTER COLUMN scope TYPE throttle_scope_old
    USING scope::text::throttle_scope_old;

DROP TYPE throttle_scope;
ALTER TYPE throttle_scope_old RENAME TO throttle_scope;
