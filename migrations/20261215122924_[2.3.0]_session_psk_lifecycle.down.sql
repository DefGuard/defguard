ALTER TABLE vpn_client_session
    DROP CONSTRAINT IF EXISTS vpn_client_session_disconnected_without_psk;
