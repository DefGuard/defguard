use std::time::Duration;

use defguard_common::{
    db::models::{
        Settings, User,
        settings::{LdapSyncStatus, SettingsPatch, update_current_settings},
    },
    secret::SecretStringWrapper,
    types::proxy::ProxyControlMessage,
};
use defguard_core::handlers::Auth;
use reqwest::StatusCode;
use serde_json::json;
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tokio::{sync::mpsc, time::timeout};
use uuid::Uuid;

use super::common::{exceed_enterprise_limits, make_test_client, setup_pool};

#[sqlx::test]
async fn test_settings(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;

    let (client, _client_state) = make_test_client(pool).await;
    let auth = Auth::new("admin", "pass123");
    let response = &client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);
    // get settings
    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut settings: Settings = response.json().await;
    // modify settings
    settings.wireguard_enabled = false;
    settings.challenge_template = "Modified".to_owned();
    let response = client.put("/api/v1/settings").json(&settings).send().await;
    assert_eq!(response.status(), StatusCode::OK);
    // verify modified settings
    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let new_settings: Settings = response.json().await;
    assert_eq!(new_settings, settings);
    // patch settings
    let patch_json: &str = r#"
    {
        "wireguard_enabled": true
    }"#;
    let settings_patch: SettingsPatch = serde_json::from_str(patch_json).unwrap();
    let response = client
        .patch("/api/v1/settings")
        .json(&settings_patch)
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let new_settings: Settings = response.json().await;
    assert!(new_settings.wireguard_enabled);
}

#[sqlx::test]
async fn test_patch_settings_clears_optional_fields(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // --- smtp_user & smtp_password ---

    // set smtp_user and smtp_password (include the required trio so validation passes)
    let patch: serde_json::Value = serde_json::from_str(
        r#"{
            "smtp_server": "smtp.example.com",
            "smtp_port": 587,
            "smtp_sender": "noreply@example.com",
            "smtp_user": "testuser",
            "smtp_password": "testpass"
        }"#,
    )
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // verify fields are set
    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let settings: Settings = response.json().await;
    assert_eq!(
        settings.smtp.user,
        Some("testuser".to_owned()),
        "smtp_user should be set after initial PATCH"
    );
    // smtp_password is redacted in the API response; verify via DB
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(
        from_db.smtp.password.is_some(),
        "smtp_password should be set in DB after initial PATCH"
    );

    // clear smtp_user and smtp_password by sending null
    let patch: serde_json::Value =
        serde_json::from_str(r#"{ "smtp_user": null, "smtp_password": null }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // assert both fields are cleared in the DB
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(
        from_db.smtp.user.is_none(),
        "smtp_user should be cleared to None after PATCH with null"
    );
    assert!(
        from_db.smtp.password.is_none(),
        "smtp_password should be cleared to None after PATCH with null"
    );

    // --- ldap_user_rdn_attr ---

    // set ldap_user_rdn_attr
    let patch: SettingsPatch = serde_json::from_str(r#"{ "ldap_user_rdn_attr": "uid" }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // verify field is set
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(
        from_db.ldap_user_rdn_attr,
        Some("uid".to_owned()),
        "ldap_user_rdn_attr should be set after PATCH"
    );

    // clear ldap_user_rdn_attr by sending null
    let patch: SettingsPatch = serde_json::from_str(r#"{ "ldap_user_rdn_attr": null }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // assert field is cleared in the DB
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(
        from_db.ldap_user_rdn_attr.is_none(),
        "ldap_user_rdn_attr should be cleared to None after PATCH with null"
    );
}

#[sqlx::test]
async fn test_mail_reports_smtp_failure(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // point SMTP at an unreachable server so the send fails deterministically
    let patch: SettingsPatch = serde_json::from_str(
        r#"{
            "smtp_server": "127.0.0.1",
            "smtp_port": 1,
            "smtp_sender": "noreply@example.com"
        }"#,
    )
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let response = client
        .post("/api/v1/mail/test")
        .json(&json!({ "to": "recipient@example.com" }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

// JSON fragment containing all required LDAP fields except ldap_url (add that at the call site).
const VALID_LDAP_FIELDS_NO_URL: &str = r#"
    "ldap_bind_username": "cn=admin,dc=example,dc=com",
    "ldap_bind_password": "secret",
    "ldap_username_attr": "uid",
    "ldap_user_search_base": "ou=users,dc=example,dc=com",
    "ldap_user_obj_class": "inetOrgPerson",
    "ldap_member_attr": "memberUid",
    "ldap_groupname_attr": "cn",
    "ldap_group_obj_class": "posixGroup",
    "ldap_group_member_attr": "memberUid",
    "ldap_group_search_base": "ou=groups,dc=example,dc=com"
"#;

const VALID_LDAP_URL: &str = r#""ldap_url": "ldap://localhost""#;

#[sqlx::test]
async fn test_ldap_settings_validation(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // enabling LDAP without any fields configured must fail
    let patch: SettingsPatch = serde_json::from_str(r#"{ "ldap_enabled": true }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "enabling LDAP without configured fields should return 400"
    );

    // enabling LDAP with an invalid URL must fail even when all other fields are present
    let patch: serde_json::Value = serde_json::from_str(&format!(
        r#"{{ {VALID_LDAP_FIELDS_NO_URL}, "ldap_url": "not-a-url", "ldap_enabled": true }}"#
    ))
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "enabling LDAP with an invalid URL should return 400"
    );

    // enabling LDAP with all required fields filled and a valid URL must succeed
    let patch: serde_json::Value = serde_json::from_str(&format!(
        r#"{{ {VALID_LDAP_FIELDS_NO_URL}, {VALID_LDAP_URL}, "ldap_enabled": true }}"#
    ))
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "enabling LDAP with all required fields should return 200"
    );
}

#[sqlx::test]
async fn test_purge_settings_range_validation(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = client.get("/api/v1/settings").send().await;
    let stored: Settings = response.json().await;

    for patch in [
        json!({ "connection_event_purge_frequency_hours": -1 }),
        json!({ "connection_event_purge_threshold_days": 36_501 }),
        json!({ "connection_event_purge_frequency_hours": 0 }),
        json!({ "connection_event_purge_threshold_days": i32::MAX }),
    ] {
        let response = client.patch("/api/v1/settings").json(&patch).send().await;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "PATCH {patch} must be rejected"
        );
    }
    let mut settings = stored.clone();
    settings.connection_event_purge_frequency_hours = 8761;
    let response = client.put("/api/v1/settings").json(&settings).send().await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "PUT with a frequency above 8760 hours must be rejected"
    );

    let response = client.get("/api/v1/settings").send().await;
    let after: Settings = response.json().await;
    assert_eq!(
        after, stored,
        "rejected updates must not change the settings"
    );

    let patch = json!({
        "connection_event_purge_frequency_hours": 8760,
        "connection_event_purge_threshold_days": 36_500,
    });
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "values at the limits must be accepted"
    );
}

#[sqlx::test]
async fn test_ldap_connection_test_with_submitted_settings(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let saved_settings: Settings = response.json().await;

    let mut submitted = saved_settings.clone();
    submitted.ldap_url = Some("ldap://127.0.0.1:1".to_owned());
    submitted.ldap_bind_username = Some("cn=admin,dc=example,dc=com".to_owned());
    submitted.ldap_username_attr = Some("uid".to_owned());
    submitted.ldap_user_search_base = Some("ou=users,dc=example,dc=com".to_owned());
    submitted.ldap_user_obj_class = Some("inetOrgPerson".to_owned());
    submitted.ldap_member_attr = Some("memberUid".to_owned());
    submitted.ldap_groupname_attr = Some("cn".to_owned());
    submitted.ldap_group_obj_class = Some("posixGroup".to_owned());
    submitted.ldap_group_member_attr = Some("memberUid".to_owned());
    submitted.ldap_group_search_base = Some("ou=groups,dc=example,dc=com".to_owned());
    let mut submitted = serde_json::to_value(&submitted).unwrap();
    submitted["ldap_bind_password"] = json!("secret");
    let response = client
        .post("/api/v1/ldap/test")
        .json(&submitted)
        .send()
        .await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "connection test against an unreachable server should return 400"
    );
    let body: serde_json::Value = response.json().await;
    let msg = body["msg"].as_str().unwrap_or_default();
    assert!(
        msg.starts_with("LDAP error:"),
        "connection test should return the LDAP error, got {body}"
    );

    let response = client
        .post("/api/v1/ldap/dry_run")
        .json(&submitted)
        .send()
        .await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "dry run against an unreachable server should return 400"
    );
    let body: serde_json::Value = response.json().await;
    let msg = body["msg"].as_str().unwrap_or_default();
    assert!(
        msg.starts_with("LDAP error:"),
        "dry run should return the LDAP error, got {body}"
    );

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let settings_after: Settings = response.json().await;
    assert_eq!(
        settings_after, saved_settings,
        "the connection test must not save the submitted settings"
    );
}

#[sqlx::test]
async fn test_ldap_remote_enrollment_validation(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // enabling remote enrollment without LDAP configured must fail
    let patch: SettingsPatch =
        serde_json::from_str(r#"{ "ldap_remote_enrollment_enabled": true }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "enabling remote enrollment without LDAP configured should return 400"
    );

    // configure LDAP fields (without SMTP)
    let patch: serde_json::Value = serde_json::from_str(&format!(
        r"{{ {VALID_LDAP_FIELDS_NO_URL}, {VALID_LDAP_URL} }}"
    ))
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // enabling remote enrollment with LDAP configured but no SMTP must still fail
    let patch: SettingsPatch =
        serde_json::from_str(r#"{ "ldap_remote_enrollment_enabled": true }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "enabling remote enrollment without SMTP configured should return 400"
    );

    // configure SMTP via direct DB mutation (same pattern used for test setup in auth tests)
    let mut settings = Settings::get_current_settings();
    settings.smtp.server = Some("smtp.example.com".into());
    settings.smtp.port = Some(587);
    settings.smtp.sender = Some("noreply@example.com".into());
    update_current_settings(&client_state.pool, settings)
        .await
        .unwrap();

    // enabling remote enrollment with both LDAP and SMTP configured must succeed
    let patch: SettingsPatch =
        serde_json::from_str(r#"{ "ldap_remote_enrollment_enabled": true }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "enabling remote enrollment with LDAP and SMTP configured should return 200"
    );
    // verify the flag was actually persisted to the database (not just held in memory)
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(
        from_db.ldap_remote_enrollment_enabled,
        "ldap_remote_enrollment_enabled must be persisted to DB after enabling"
    );

    // enabling send_invite while remote enrollment is disabled is allowed: the flag
    // combination is no longer validated on submit (see issue #3394). The invite-sending
    // guard requires BOTH flags, so a lingering send_invite has no effect while remote
    // enrollment is off. Disable enrollment first to reach that state.
    let patch: SettingsPatch =
        serde_json::from_str(r#"{ "ldap_remote_enrollment_enabled": false }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(
        !from_db.ldap_remote_enrollment_enabled,
        "disabling ldap_remote_enrollment_enabled must be persisted to DB"
    );

    let patch: SettingsPatch =
        serde_json::from_str(r#"{ "ldap_remote_enrollment_send_invite": true }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "enabling send_invite without remote enrollment enabled is allowed (validation relaxed, see #3394)"
    );
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(
        from_db.ldap_remote_enrollment_send_invite,
        "ldap_remote_enrollment_send_invite must be persisted even while remote enrollment is disabled"
    );
    assert!(
        !from_db.ldap_remote_enrollment_enabled,
        "remote enrollment must stay disabled - setting send_invite does not enable it"
    );

    // re-enable remote enrollment, then enabling send_invite must succeed
    let patch: SettingsPatch =
        serde_json::from_str(r#"{ "ldap_remote_enrollment_enabled": true }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let patch: SettingsPatch =
        serde_json::from_str(r#"{ "ldap_remote_enrollment_send_invite": true }"#).unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "enabling send_invite with remote enrollment enabled should return 200"
    );
    // verify both flags were persisted to the database
    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(
        from_db.ldap_remote_enrollment_enabled,
        "ldap_remote_enrollment_enabled must still be true in DB"
    );
    assert!(
        from_db.ldap_remote_enrollment_send_invite,
        "ldap_remote_enrollment_send_invite must be persisted to DB after enabling"
    );
}

#[sqlx::test]
async fn test_patch_empty_smtp_rejects_enabled_dependents(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let patch: serde_json::Value = serde_json::from_str(&format!(
        r#"{{
            "smtp_server": "smtp.example.com",
            "smtp_port": 587,
            "smtp_sender": "noreply@example.com",
            {VALID_LDAP_FIELDS_NO_URL},
            {VALID_LDAP_URL},
            "ldap_remote_enrollment_enabled": true,
            "gateway_disconnect_notifications_enabled": true
        }}"#
    ))
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let patch: SettingsPatch = serde_json::from_str(
        r#"{
            "smtp_server": "",
            "smtp_port": 587,
            "smtp_sender": ""
        }"#,
    )
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let body: serde_json::Value = response.json().await;
    let message = body["msg"]
        .as_str()
        .expect("error response should include msg");
    assert!(message.contains("LDAP remote enrollment"), "{message}");
    assert!(
        message.contains("gateway disconnect notifications"),
        "{message}"
    );
    assert!(
        message.ends_with("Disable these features to delete SMTP settings."),
        "{message}"
    );

    let settings = Settings::get(&pool).await.unwrap().unwrap();
    assert!(settings.smtp_configured());
}

#[sqlx::test]
async fn test_patch_enabling_smtp_dependents_requires_configuration(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let patch: SettingsPatch = serde_json::from_str(
        r#"{
            "ldap_remote_enrollment_enabled": true,
            "gateway_disconnect_notifications_enabled": true
        }"#,
    )
    .unwrap();
    let response = client.patch("/api/v1/settings").json(&patch).send().await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    let body: serde_json::Value = response.json().await;
    assert_eq!(
        body["msg"].as_str().unwrap(),
        "SMTP is required by: LDAP remote enrollment, gateway disconnect notifications. Configure SMTP before enabling these features."
    );
}

/// The fields of a `BroadcastPublicSettings` control message, so assertions read by name rather
/// than by tuple position.
struct PublicSettingsBroadcast {
    display_password_reset: bool,
    display_download_step: bool,
    public_url: Option<String>,
}

/// How long to wait for a broadcast the handler emits asynchronously.
const BROADCAST_TIMEOUT: Duration = Duration::from_secs(5);

/// Wait for the next `BroadcastPublicSettings`, skipping unrelated control messages. Awaits the
/// channel rather than sleeping and polling, so the test neither races the handler nor pays a
/// fixed delay. Panics on timeout so a missing broadcast fails instead of hanging.
async fn next_public_settings_broadcast(
    proxy_control_rx: &mut mpsc::Receiver<ProxyControlMessage>,
) -> PublicSettingsBroadcast {
    timeout(BROADCAST_TIMEOUT, async {
        loop {
            match proxy_control_rx.recv().await {
                Some(ProxyControlMessage::BroadcastPublicSettings {
                    display_password_reset,
                    display_download_step,
                    public_url,
                }) => {
                    return PublicSettingsBroadcast {
                        display_password_reset,
                        display_download_step,
                        public_url,
                    };
                }
                Some(_) => {} // ignore other control messages
                None => panic!("Proxy control channel closed before PublicSettings was broadcast"),
            }
        }
    })
    .await
    .expect("Timed out waiting for BroadcastPublicSettings")
}

/// Store `public_proxy_url` and drain any control messages emitted while getting there, so a test
/// asserts only on the broadcast its own request triggers.
async fn seed_public_proxy_url(
    pool: &PgPool,
    proxy_control_rx: &mut mpsc::Receiver<ProxyControlMessage>,
    public_proxy_url: &str,
) {
    let mut current_settings = Settings::get_current_settings();
    current_settings.public_proxy_url = public_proxy_url.to_owned();
    update_current_settings(pool, current_settings)
        .await
        .unwrap();

    while proxy_control_rx.try_recv().is_ok() {}
}

/// When SMTP settings change from unconfigured to configured via the settings
/// API, a `BroadcastPublicSettings` control message must be sent so connected
/// proxies receive the updated password-reset visibility.
///
/// The `display_password_reset` in the broadcast is the folded value
/// (`enterprise_toggle && smtp_configured()`).
#[sqlx::test]
async fn test_smtp_change_triggers_public_settings_broadcast(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, client_state) = make_test_client(pool).await;
    let mut proxy_control_rx = client_state.proxy_control_rx;

    exceed_enterprise_limits(&client).await;

    // Drain any messages sent during setup (e.g. from app startup).
    while proxy_control_rx.try_recv().is_ok() {}
    let expected_public_url = Settings::get_current_settings().public_proxy_url;

    // Patch settings to enable SMTP.  Previously SMTP is unconfigured, so
    // smtp_configured() transitions from false -> true and the handler must
    // broadcast the updated public settings.
    let settings = json!({
        "smtp_server": "smtp.example.com",
        "smtp_port": 587,
        "smtp_sender": "noreply@example.com",
    });
    let response = client
        .patch("/api/v1/settings")
        .json(&settings)
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let broadcast = next_public_settings_broadcast(&mut proxy_control_rx).await;
    assert!(
        broadcast.display_password_reset,
        "with SMTP configured, display_password_reset should be true"
    );
    assert!(
        broadcast.display_download_step,
        "display_download_step should remain the enterprise default"
    );
    assert_eq!(
        broadcast.public_url.as_deref(),
        Some(expected_public_url.as_str()),
        "public_url should match the configured proxy URL"
    );
}

/// Changing only the public proxy URL through the PATCH settings API must
/// broadcast the new URL to connected proxies.
#[sqlx::test]
async fn test_public_proxy_url_patch_triggers_public_settings_broadcast(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, client_state) = make_test_client(pool).await;
    let mut proxy_control_rx = client_state.proxy_control_rx;

    exceed_enterprise_limits(&client).await;
    seed_public_proxy_url(
        &client_state.pool,
        &mut proxy_control_rx,
        "https://proxy.example.com",
    )
    .await;

    let expected_public_url = "http://proxy.example.com";
    let response = client
        .patch("/api/v1/settings")
        .json(&json!({ "public_proxy_url": expected_public_url }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let broadcast = next_public_settings_broadcast(&mut proxy_control_rx).await;
    assert_eq!(
        broadcast.public_url.as_deref(),
        Some(expected_public_url),
        "public_url should match the patched proxy URL"
    );
}

/// Changing only the public proxy URL through the PUT settings API must
/// broadcast the new URL to connected proxies.
#[sqlx::test]
async fn test_public_proxy_url_update_triggers_public_settings_broadcast(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, client_state) = make_test_client(pool).await;
    let mut proxy_control_rx = client_state.proxy_control_rx;

    exceed_enterprise_limits(&client).await;
    seed_public_proxy_url(
        &client_state.pool,
        &mut proxy_control_rx,
        "https://proxy.example.com",
    )
    .await;

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut settings: Settings = response.json().await;
    let expected_public_url = "http://proxy.example.com";
    settings.public_proxy_url = expected_public_url.to_owned();

    let response = client.put("/api/v1/settings").json(&settings).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let broadcast = next_public_settings_broadcast(&mut proxy_control_rx).await;
    assert_eq!(
        broadcast.public_url.as_deref(),
        Some(expected_public_url),
        "public_url should match the updated proxy URL"
    );
}

/// Removing the license through the PATCH settings API changes the effective Edge payload even
/// though no SMTP or proxy URL field changed, so the handler must broadcast the unlicensed
/// defaults to the still-connected Edge.
#[sqlx::test]
async fn test_license_removal_triggers_public_settings_broadcast(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, client_state) = make_test_client(pool).await;
    let mut proxy_control_rx = client_state.proxy_control_rx;

    exceed_enterprise_limits(&client).await;

    // Hide the download step while licensed, so the unlicensed broadcast is observable.
    let response = client
        .patch("/api/v1/settings_enterprise")
        .json(&json!({ "display_download_step": false }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    while proxy_control_rx.try_recv().is_ok() {}

    let response = client
        .patch("/api/v1/settings")
        .json(&json!({ "license": "" }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let broadcast = next_public_settings_broadcast(&mut proxy_control_rx).await;
    assert!(
        broadcast.display_download_step,
        "unlicensed Edge must fall back to showing the download step"
    );
    assert!(
        !broadcast.display_password_reset,
        "SMTP is not configured, so password reset stays hidden"
    );
}

#[sqlx::test]
async fn test_get_settings_does_not_expose_secrets(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, client_state) = make_test_client(pool).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let mut settings = Settings::get_current_settings();
    settings.ldap_bind_password = Some(SecretStringWrapper::from("ldap-secret"));
    settings.smtp.password = Some(SecretStringWrapper::from("smtp-secret"));
    settings.smtp.oauth_client_secret = Some(SecretStringWrapper::from("oauth-client-secret"));
    settings.smtp.oauth_refresh_token = Some(SecretStringWrapper::from("oauth-refresh-token"));
    update_current_settings(&client_state.pool, settings)
        .await
        .unwrap();

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value = response.json().await;

    for field in [
        "ldap_bind_password",
        "smtp_password",
        "smtp_oauth_client_secret",
        "smtp_oauth_refresh_token",
    ] {
        assert!(
            body.get(field).is_none(),
            "{field} should not be present in the GET /api/v1/settings response"
        );
    }

    let raw = body.to_string();
    for secret in [
        "ldap-secret",
        "smtp-secret",
        "oauth-client-secret",
        "oauth-refresh-token",
    ] {
        assert!(
            !raw.contains(secret),
            "secret value {secret:?} leaked in the GET /api/v1/settings response"
        );
    }

    for flag in [
        "ldap_bind_password_set",
        "smtp_password_set",
        "smtp_oauth_client_secret_set",
        "smtp_oauth_refresh_token_set",
    ] {
        assert_eq!(
            body[flag], true,
            "{flag} should be true when the secret is set"
        );
    }
}

fn secret(value: &str) -> Option<SecretStringWrapper> {
    Some(SecretStringWrapper::from(value))
}

async fn store_all_secrets(pool: &PgPool) {
    let mut settings = Settings::get_current_settings();
    settings.ldap_bind_password = secret("ldap-secret");
    settings.smtp.password = secret("smtp-secret");
    settings.smtp.oauth_client_secret = secret("oauth-client-secret");
    settings.smtp.oauth_refresh_token = secret("oauth-refresh-token");
    update_current_settings(pool, settings).await.unwrap();
}

#[sqlx::test]
async fn test_put_settings_without_secrets_keeps_stored_secrets(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    store_all_secrets(&pool).await;
    let before = Settings::get(&pool).await.unwrap().unwrap();
    let secret_key = before
        .secret_key()
        .expect("JWT signing key should exist")
        .to_owned();
    let openid_signing_key_der = before
        .openid_signing_key_der
        .clone()
        .expect("OIDC signing key should exist");

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body: serde_json::Value = response.json().await;
    body["instance_name"] = json!("Changed");

    let response = client.put("/api/v1/settings").json(&body).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(from_db.instance_name, "Changed");
    assert_eq!(from_db.ldap_bind_password, secret("ldap-secret"));
    assert_eq!(from_db.smtp.password, secret("smtp-secret"));
    assert_eq!(
        from_db.smtp.oauth_client_secret,
        secret("oauth-client-secret")
    );
    assert_eq!(
        from_db.smtp.oauth_refresh_token,
        secret("oauth-refresh-token")
    );
    assert_eq!(
        from_db.secret_key(),
        Some(secret_key.as_str()),
        "JWT signing key should be unchanged after PUT"
    );
    assert_eq!(
        from_db.openid_signing_key_der.as_ref(),
        Some(&openid_signing_key_der),
        "OIDC signing key should be unchanged after PUT"
    );

    let response = client.get("/api/v1/oauth/discovery/keys").send().await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[sqlx::test]
async fn test_put_settings_with_new_secret_replaces_it(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    store_all_secrets(&pool).await;

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body: serde_json::Value = response.json().await;
    body["smtp_password"] = json!("new-smtp-secret");

    let response = client.put("/api/v1/settings").json(&body).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(from_db.smtp.password, secret("new-smtp-secret"));
    assert_eq!(from_db.ldap_bind_password, secret("ldap-secret"));
}

#[sqlx::test]
async fn test_patch_settings_cannot_change_signing_key_or_uuid(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let before = Settings::get(&pool).await.unwrap().unwrap();
    let openid_signing_key_der = before
        .openid_signing_key_der
        .clone()
        .expect("OIDC signing key should exist");
    let patched_uuid = Uuid::new_v4();
    assert_ne!(patched_uuid, before.uuid);

    let response = client
        .patch("/api/v1/settings")
        .json(&json!({
            "openid_signing_key_der": null,
            "uuid": patched_uuid
        }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let after = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(
        after.openid_signing_key_der.as_ref(),
        Some(&openid_signing_key_der),
        "OIDC signing key should be unchanged after PATCH"
    );
    assert_eq!(
        after.uuid, before.uuid,
        "instance UUID should be unchanged after PATCH"
    );
}

#[sqlx::test]
async fn test_patch_settings_cannot_change_default_admin_id(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let admin = User::find_by_username(&pool, "admin")
        .await
        .unwrap()
        .unwrap();
    let mut settings = Settings::get_current_settings();
    settings.default_admin_id = Some(admin.id);
    update_current_settings(&pool, settings).await.unwrap();

    let response = client
        .patch("/api/v1/settings")
        .json(&json!({ "default_admin_id": i64::MAX }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let after = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(after.default_admin_id, Some(admin.id));
}

#[sqlx::test]
async fn test_put_settings_keeps_default_admin_id(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let admin = User::find_by_username(&pool, "admin")
        .await
        .unwrap()
        .unwrap();
    let mut settings = Settings::get_current_settings();
    settings.default_admin_id = Some(admin.id);
    update_current_settings(&pool, settings).await.unwrap();
    let before = Settings::get(&pool).await.unwrap().unwrap();

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body: serde_json::Value = response.json().await;
    body["default_admin_id"] = json!(i64::MAX);

    let response = client.put("/api/v1/settings").json(&body).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let after = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(after.default_admin_id, before.default_admin_id);
}

#[sqlx::test]
async fn test_patch_settings_cannot_change_ldap_sync_status(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let mut settings = Settings::get_current_settings();
    settings.ldap_sync_status = LdapSyncStatus::InSync;
    update_current_settings(&pool, settings).await.unwrap();

    let response = client
        .patch("/api/v1/settings")
        .json(&json!({
            "ldap_enabled": false,
            "ldap_sync_status": LdapSyncStatus::InSync
        }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let after = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(after.ldap_sync_status, LdapSyncStatus::OutOfSync);
}

#[sqlx::test]
async fn test_put_settings_keeps_ldap_sync_status(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    // Disabled LDAP always marks the sync status out of sync, so enable it to observe the restore.
    let mut settings = Settings::get_current_settings();
    settings.ldap_url = Some("ldap://localhost:389".into());
    settings.ldap_bind_password = secret("ldap-secret");
    settings.ldap_enabled = true;
    settings.ldap_sync_status = LdapSyncStatus::InSync;
    update_current_settings(&pool, settings).await.unwrap();
    let before = Settings::get(&pool).await.unwrap().unwrap();

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body: serde_json::Value = response.json().await;
    body["ldap_sync_status"] = json!(LdapSyncStatus::OutOfSync);

    let response = client.put("/api/v1/settings").json(&body).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let after = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(after.ldap_sync_status, before.ldap_sync_status);
}

#[sqlx::test]
async fn test_put_settings_ldap_changes_mark_sync_out_of_sync(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let mut settings = Settings::get_current_settings();
    settings.ldap_sync_status = LdapSyncStatus::InSync;
    update_current_settings(&pool, settings).await.unwrap();

    let response = client.get("/api/v1/settings").send().await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut body: serde_json::Value = response.json().await;
    body["ldap_sync_groups"] = json!(["settings-api-regression-group"]);

    let response = client.put("/api/v1/settings").json(&body).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    let after = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(after.ldap_sync_status, LdapSyncStatus::OutOfSync);
}

#[sqlx::test]
async fn test_patch_settings_secrets(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (client, _client_state) = make_test_client(pool.clone()).await;

    let auth = Auth::new("admin", "pass123");
    let response = client.post("/api/v1/auth").json(&auth).send().await;
    assert_eq!(response.status(), StatusCode::OK);

    store_all_secrets(&pool).await;

    let response = client
        .patch("/api/v1/settings")
        .json(&json!({ "instance_name": "Changed" }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert_eq!(from_db.ldap_bind_password, secret("ldap-secret"));
    assert_eq!(from_db.smtp.password, secret("smtp-secret"));
    assert_eq!(
        from_db.smtp.oauth_client_secret,
        secret("oauth-client-secret")
    );
    assert_eq!(
        from_db.smtp.oauth_refresh_token,
        secret("oauth-refresh-token")
    );

    let response = client
        .patch("/api/v1/settings")
        .json(&json!({
            "ldap_bind_password": null,
            "smtp_password": null,
            "smtp_oauth_client_secret": null,
            "smtp_oauth_refresh_token": null
        }))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let from_db = Settings::get(&pool).await.unwrap().unwrap();
    assert!(from_db.ldap_bind_password.is_none());
    assert!(from_db.smtp.password.is_none());
    assert!(from_db.smtp.oauth_client_secret.is_none());
    assert!(from_db.smtp.oauth_refresh_token.is_none());
}
