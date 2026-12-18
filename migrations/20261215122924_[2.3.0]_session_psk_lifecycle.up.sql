UPDATE vpn_client_session SET preshared_key = NULL WHERE state = 'disconnected';

ALTER TABLE vpn_client_session
    ADD CONSTRAINT vpn_client_session_disconnected_without_psk
    CHECK (state <> 'disconnected' OR preshared_key IS NULL);
