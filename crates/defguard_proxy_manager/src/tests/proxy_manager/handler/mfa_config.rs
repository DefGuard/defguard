use defguard_common::{
    db::{
        Id,
        models::{
            MFAMethod, Session, SessionState, ThrottleScope, User, WebAuthn,
            settings::{Settings, update_current_settings},
            webauthn::AuthenticatorKind,
        },
    },
    testing::smtp::configure_working_smtp,
};
use defguard_core::events::ApiEventType;
use defguard_proto::{
    client_types::MfaMethod,
    proxy::{CoreErrorCode, core_response},
};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

use super::support::{
    assert_error_response, assert_error_response_full, complete_proxy_handshake,
    create_device_for_user, create_polling_token, create_user_with_device, generate_totp_code,
    make_device_info, register_webauthn_key, send_code_mfa_setup_finish, send_code_mfa_setup_start,
    send_mfa_config_authorize, send_mfa_config_authorize_with_device_info, send_mfa_config_end,
    send_mfa_config_send_code, send_mfa_config_start, setup_user_totp_mfa,
    totp_code_from_base32_secret,
};
use crate::tests::common::HandlerTestContext;

/// The session token must gate factor setup until the user proves a configured factor.
#[sqlx::test]
async fn test_mfa_config_session_gates_factor_setup(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;

    let (mut user, device) = create_user_with_device(&context.pool).await;
    setup_user_totp_mfa(&context.pool, &mut user).await;
    let polling_token = create_polling_token(&context.pool, device.id).await;

    let start_response =
        send_mfa_config_start(&mut context, &polling_token, &device.wireguard_pubkey).await;
    let Some(core_response::Payload::MfaConfigStart(session)) = &start_response.payload else {
        panic!("expected MfaConfigStartResponse")
    };
    assert_eq!(session.available_methods, vec![MfaMethod::Totp as i32]);
    assert!(!session.email_fallback);
    let session_token = session.session_token.clone();

    let unauthorized =
        send_code_mfa_setup_start(&mut context, &session_token, MfaMethod::Totp).await;
    assert_error_response(&unauthorized);
    let invalid =
        send_mfa_config_authorize(&mut context, &session_token, MfaMethod::Totp, "not-a-code")
            .await;
    assert_eq!(
        assert_error_response(&invalid),
        tonic::Code::Unauthenticated
    );
    let throttle_key = format!("{}:{}", user.id, MfaMethod::Totp as i32);
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(1)
    );

    let authorized = send_mfa_config_authorize(
        &mut context,
        &session_token,
        MfaMethod::Totp,
        &generate_totp_code(&user),
    )
    .await;
    assert!(
        matches!(
            authorized.payload,
            Some(core_response::Payload::MfaConfigAuthorize(_))
        ),
        "a valid TOTP code must authorize the session"
    );
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(1),
        "a valid code must not consume a failed-attempt budget"
    );

    let setup = send_code_mfa_setup_start(&mut context, &session_token, MfaMethod::Totp).await;
    match &setup.payload {
        Some(core_response::Payload::CodeMfaSetupStartResponse(response)) => {
            assert!(response.totp_secret.is_some());
        }
        _ => panic!("expected CodeMfaSetupStartResponse"),
    }

    let replayed = send_mfa_config_authorize(
        &mut context,
        &session_token,
        MfaMethod::Totp,
        &generate_totp_code(&user),
    )
    .await;
    assert_error_response(&replayed);

    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_mfa_config_code_throttle_survives_replacement_session_device_and_ip(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    let (mut user, first_device) = create_user_with_device(&context.pool).await;
    setup_user_totp_mfa(&context.pool, &mut user).await;
    let first_polling_token = create_polling_token(&context.pool, first_device.id).await;
    let first_start = send_mfa_config_start(
        &mut context,
        &first_polling_token,
        &first_device.wireguard_pubkey,
    )
    .await;
    let Some(core_response::Payload::MfaConfigStart(first_session)) = first_start.payload else {
        panic!("expected MfaConfigStartResponse")
    };
    let throttle_key = format!("{}:{}", user.id, MfaMethod::Totp as i32);
    let limit = ThrottleScope::MfaConfigCode.limit();

    for _ in 0..limit {
        let invalid = send_mfa_config_authorize(
            &mut context,
            &first_session.session_token,
            MfaMethod::Totp,
            "not-a-code",
        )
        .await;
        assert_eq!(
            assert_error_response(&invalid),
            tonic::Code::Unauthenticated
        );
    }
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(limit)
    );

    let second_device = create_device_for_user(&context.pool, user.id).await;
    let second_polling_token = create_polling_token(&context.pool, second_device.id).await;
    let second_start = send_mfa_config_start(
        &mut context,
        &second_polling_token,
        &second_device.wireguard_pubkey,
    )
    .await;
    let Some(core_response::Payload::MfaConfigStart(second_session)) = second_start.payload else {
        panic!("expected replacement MfaConfigStartResponse")
    };
    let code = generate_totp_code(&user);
    let mut device_info = make_device_info();
    device_info.ip_address = "198.51.100.10".to_owned();
    let blocked = send_mfa_config_authorize_with_device_info(
        &mut context,
        &second_session.session_token,
        MfaMethod::Totp,
        &code,
        device_info,
    )
    .await;
    let (status, message, _) = assert_error_response_full(&blocked);
    assert_eq!(status, tonic::Code::FailedPrecondition);
    assert_eq!(
        message,
        "MFA configuration code attempt limit reached; try again after the 15-minute window expires"
    );
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(limit + 1),
        "blocked authorization requests must be counted"
    );

    ThrottleScope::MfaConfigCode
        .end_window(&context.pool, &throttle_key)
        .await;
    let mut recovery_device_info = make_device_info();
    recovery_device_info.ip_address = "198.51.100.10".to_owned();
    let recovered = send_mfa_config_authorize_with_device_info(
        &mut context,
        &second_session.session_token,
        MfaMethod::Totp,
        &code,
        recovery_device_info,
    )
    .await;
    assert!(
        matches!(
            recovered.payload,
            Some(core_response::Payload::MfaConfigAuthorize(_))
        ),
        "the factor must work again after the attempt window expires"
    );
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(0),
        "a successful code starts a new window without consuming an attempt"
    );
    context.finish().await.expect_server_finished().await;
}

#[sqlx::test]
async fn test_email_send_respects_config_code_lockout(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    let smtp = configure_working_smtp(&context.pool).await;

    let (user, device) = create_user_with_device(&context.pool).await;
    let polling_token = create_polling_token(&context.pool, device.id).await;
    let start = send_mfa_config_start(&mut context, &polling_token, &device.wireguard_pubkey).await;
    let Some(core_response::Payload::MfaConfigStart(session)) = start.payload else {
        panic!("expected MfaConfigStartResponse")
    };
    let session_token = session.session_token;
    let throttle_key = format!("{}:{}", user.id, MfaMethod::Email as i32);
    let limit = ThrottleScope::MfaConfigCode.limit();
    let messages_before_send = smtp.message_count();

    let sent = send_mfa_config_send_code(&mut context, &session_token).await;
    assert!(matches!(
        sent.payload,
        Some(core_response::Payload::MfaConfigSendCode(_))
    ));
    smtp.wait_for_count(messages_before_send + 1).await;
    assert_eq!(smtp.message_count(), messages_before_send + 1);
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        None,
        "sending an email code must not charge the verification budget"
    );

    for _ in 0..limit {
        let invalid =
            send_mfa_config_authorize(&mut context, &session_token, MfaMethod::Email, "not-a-code")
                .await;
        assert_eq!(
            assert_error_response(&invalid),
            tonic::Code::Unauthenticated
        );
    }
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(limit)
    );

    let blocked = send_mfa_config_send_code(&mut context, &session_token).await;
    let (status, message, _) = assert_error_response_full(&blocked);
    assert_eq!(status, tonic::Code::FailedPrecondition);
    assert_eq!(
        message,
        "MFA configuration code attempt limit reached; try again after the 15-minute window expires"
    );
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            smtp.wait_for_count(messages_before_send + 2),
        )
        .await
        .is_err(),
        "a locked email send must not deliver another code"
    );
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(limit),
        "a blocked send must not consume verification attempts"
    );

    ThrottleScope::MfaConfigCode
        .end_window(&context.pool, &throttle_key)
        .await;
    let resumed = send_mfa_config_send_code(&mut context, &session_token).await;
    assert!(matches!(
        resumed.payload,
        Some(core_response::Payload::MfaConfigSendCode(_))
    ));
    smtp.wait_for_count(messages_before_send + 2).await;
    assert_eq!(smtp.message_count(), messages_before_send + 2);
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(limit),
        "a resumed send must not charge verification attempts"
    );
}

/// The fallback's email verification enables the factor without a second setup round-trip.
#[sqlx::test]
async fn test_email_fallback_enables_email_factor(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    let _smtp = configure_working_smtp(&context.pool).await;

    let (user, device) = create_user_with_device(&context.pool).await;
    let polling_token = create_polling_token(&context.pool, device.id).await;
    // Verify that enabling MFA invalidates an existing password-only session.
    let web_session = Session::new(
        user.id,
        SessionState::PasswordVerified,
        "10.0.0.1".into(),
        None,
    );
    web_session.save(&context.pool).await.expect("save session");

    let start_response =
        send_mfa_config_start(&mut context, &polling_token, &device.wireguard_pubkey).await;
    let Some(core_response::Payload::MfaConfigStart(session)) = &start_response.payload else {
        panic!("expected MfaConfigStartResponse")
    };
    assert_eq!(session.available_methods, [] as [i32; 0]);
    assert!(session.email_fallback);
    let session_token = session.session_token.clone();

    let sent = send_mfa_config_send_code(&mut context, &session_token).await;
    assert!(
        matches!(
            sent.payload,
            Some(core_response::Payload::MfaConfigSendCode(_))
        ),
        "the fallback must send an email code"
    );

    // Reload because mfa_config_start rotated the email secret.
    let user = User::find_by_id(&context.pool, user.id)
        .await
        .expect("find user")
        .expect("user exists");
    let code = user
        .generate_email_mfa_code()
        .expect("generate_email_mfa_code");
    let invalid =
        send_mfa_config_authorize(&mut context, &session_token, MfaMethod::Email, "not-a-code")
            .await;
    assert_eq!(
        assert_error_response(&invalid),
        tonic::Code::Unauthenticated
    );
    let throttle_key = format!("{}:{}", user.id, MfaMethod::Email as i32);
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(1)
    );
    let authorized =
        send_mfa_config_authorize(&mut context, &session_token, MfaMethod::Email, &code).await;
    let issued = match &authorized.payload {
        Some(core_response::Payload::MfaConfigAuthorize(response)) => {
            response.recovery_codes.clone()
        }
        _ => panic!("expected MfaConfigAuthorizeResponse"),
    };
    assert!(
        !issued.is_empty(),
        "the fallback must issue recovery codes when it enables the factor"
    );
    assert_eq!(
        ThrottleScope::MfaConfigCode
            .attempts(&context.pool, &throttle_key)
            .await,
        Some(1),
        "a valid email code must not consume a failed-attempt budget"
    );

    let user = User::find_by_id(&context.pool, user.id)
        .await
        .expect("find user")
        .expect("user exists");
    assert!(user.mfa_enabled, "the fallback must enable MFA");
    assert!(
        user.email_mfa_enabled,
        "the fallback must enable the email factor"
    );
    assert_eq!(
        user.mfa_method,
        MFAMethod::Email,
        "email must become the default MFA method"
    );
    assert_eq!(
        user.recovery_codes, issued,
        "the response must contain the stored recovery codes"
    );
    assert!(
        Session::find_by_id(&context.pool, &web_session.id)
            .await
            .expect("find session")
            .is_none(),
        "enabling MFA must end password-only web sessions"
    );

    let event = context
        .event_rx
        .try_recv()
        .expect("an event must be emitted");
    assert!(
        matches!(*event.event, ApiEventType::MfaEmailEnabled),
        "expected MfaEmailEnabled event"
    );

    // The session remains usable to add a second factor, keeping existing codes.
    let issued = issued.clone();
    let setup = send_code_mfa_setup_start(&mut context, &session_token, MfaMethod::Totp).await;
    let secret = match &setup.payload {
        Some(core_response::Payload::CodeMfaSetupStartResponse(response)) => response
            .totp_secret
            .clone()
            .expect("totp_secret must be returned"),
        _ => panic!("expected CodeMfaSetupStartResponse"),
    };
    let finish = send_code_mfa_setup_finish(
        &mut context,
        &session_token,
        MfaMethod::Totp,
        &totp_code_from_base32_secret(&secret),
    )
    .await;
    match &finish.payload {
        Some(core_response::Payload::CodeMfaSetupFinishResponse(response)) => assert!(
            response.recovery_codes.is_empty(),
            "adding a second factor must not return new recovery codes"
        ),
        _ => panic!("expected CodeMfaSetupFinishResponse"),
    }
    let user = User::find_by_id(&context.pool, user.id)
        .await
        .expect("find user")
        .expect("user exists");
    assert!(user.totp_enabled, "setup must enable the TOTP factor");
    assert!(
        user.email_mfa_enabled,
        "the email factor stays enabled after adding TOTP"
    );
    assert_eq!(
        user.recovery_codes, issued,
        "adding a factor must not change the stored recovery codes"
    );

    context.finish().await.expect_server_finished().await;
}

/// A security key authorizes the session, so the fallback must not clobber the user's codes.
#[sqlx::test]
async fn test_fido2_only_user_is_not_treated_as_no_factor(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    let _smtp = configure_working_smtp(&context.pool).await;

    let (mut user, device) = create_user_with_device(&context.pool).await;
    // The security key is the user's only factor; its registration issued recovery codes.
    register_webauthn_key(&context.pool, user.id, AuthenticatorKind::Hardware).await;
    let issued = user
        .get_recovery_codes(&context.pool)
        .await
        .expect("get_recovery_codes")
        .expect("codes issued on first factor");
    assert!(
        !issued.is_empty(),
        "the user must start with recovery codes"
    );
    let polling_token = create_polling_token(&context.pool, device.id).await;

    let start_response =
        send_mfa_config_start(&mut context, &polling_token, &device.wireguard_pubkey).await;
    let Some(core_response::Payload::MfaConfigStart(session)) = &start_response.payload else {
        panic!("expected MfaConfigStartResponse")
    };
    assert_eq!(session.available_methods, vec![MfaMethod::Fido2 as i32]);
    assert!(
        !session.email_fallback,
        "a security-key user must not be offered the email fallback"
    );
    let session_token = session.session_token.clone();

    let sent = send_mfa_config_send_code(&mut context, &session_token).await;
    assert_eq!(assert_error_response(&sent), tonic::Code::PermissionDenied);

    let user = User::find_by_id(&context.pool, user.id)
        .await
        .expect("find user")
        .expect("user exists");
    assert_eq!(
        user.recovery_codes, issued,
        "the fallback must not regenerate a security-key user's recovery codes"
    );
    assert!(
        !user.email_mfa_enabled,
        "the email factor must not be enabled"
    );

    context.finish().await.expect_server_finished().await;
}

/// Gives the user a software passkey as their only factor, with MFA enabled as web
/// registration leaves it.
async fn setup_software_passkey_user(pool: &PgPool, user: &mut User<Id>) {
    register_webauthn_key(pool, user.id, AuthenticatorKind::Unknown).await;
    user.verify_mfa_state(pool).await.expect("verify_mfa_state");
    assert!(user.mfa_enabled, "a passkey must enable MFA");
}

/// A software passkey cannot authorize, and an email fallback would bypass it.
#[sqlx::test]
async fn test_software_passkey_user_gets_no_session(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    let _smtp = configure_working_smtp(&context.pool).await;

    let (mut user, device) = create_user_with_device(&context.pool).await;
    setup_software_passkey_user(&context.pool, &mut user).await;
    let stored = user
        .get_recovery_codes(&context.pool)
        .await
        .expect("get_recovery_codes")
        .expect("codes issued on first factor");
    let polling_token = create_polling_token(&context.pool, device.id).await;

    let start_response =
        send_mfa_config_start(&mut context, &polling_token, &device.wireguard_pubkey).await;
    let Some(core_response::Payload::MfaConfigStart(session)) = &start_response.payload else {
        panic!("expected MfaConfigStartResponse")
    };
    assert_eq!(session.available_methods, [] as [i32; 0]);
    assert!(
        !session.email_fallback,
        "a passkey user must not be offered the email fallback"
    );
    assert!(
        session.session_token.is_empty(),
        "no session must be issued when nothing can authorize it"
    );

    let user = User::find_by_id(&context.pool, user.id)
        .await
        .expect("find user")
        .expect("user exists");
    assert_eq!(user.recovery_codes, stored);
    assert!(
        !user.email_mfa_enabled,
        "the email factor must not be enabled"
    );
    assert_eq!(user.mfa_method, MFAMethod::Webauthn);
    assert!(
        WebAuthn::exists_for_user(&context.pool, user.id, None)
            .await
            .expect("exists_for_user"),
        "the passkey must stay registered"
    );

    context.finish().await.expect_server_finished().await;
}

/// Starting a new session invalidates the previous one. Ending the current
/// session invalidates its token.
#[sqlx::test]
async fn test_mfa_config_end_kills_the_session(_: PgPoolOptions, options: PgConnectOptions) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;

    let (mut user, device) = create_user_with_device(&context.pool).await;
    setup_user_totp_mfa(&context.pool, &mut user).await;
    let polling_token = create_polling_token(&context.pool, device.id).await;
    let pubkey = device.wireguard_pubkey.clone();

    // Authorize both sessions before setup because setup rotates the TOTP secret.
    let abandoned = start_authorized_session(&mut context, &polling_token, &pubkey, &user).await;
    let session = start_authorized_session(&mut context, &polling_token, &pubkey, &user).await;
    assert_ne!(
        abandoned, session,
        "each start must mint a new session token"
    );

    let after_restart = send_code_mfa_setup_start(&mut context, &abandoned, MfaMethod::Totp).await;
    assert_error_response(&after_restart);

    let setup = send_code_mfa_setup_start(&mut context, &session, MfaMethod::Totp).await;
    assert!(
        matches!(
            setup.payload,
            Some(core_response::Payload::CodeMfaSetupStartResponse(_))
        ),
        "an authorized session must allow factor setup"
    );

    let ended = send_mfa_config_end(&mut context, &session).await;
    assert!(
        matches!(ended.payload, Some(core_response::Payload::Empty(()))),
        "ending an authorized session must succeed, got: {:?}",
        ended.payload.as_ref().map(std::mem::discriminant)
    );

    let after_end = send_code_mfa_setup_start(&mut context, &session, MfaMethod::Totp).await;
    assert_error_response(&after_end);

    // A repeated request must return a client error, not an internal error.
    let ended_again = send_mfa_config_end(&mut context, &session).await;
    assert_error_response(&ended_again);

    context.finish().await.expect_server_finished().await;
}

/// Starts an MFA configuration session and authorizes it with the user's current TOTP code.
async fn start_authorized_session(
    context: &mut HandlerTestContext,
    polling_token: &str,
    device_pubkey: &str,
    user: &User<Id>,
) -> String {
    let started = send_mfa_config_start(context, polling_token, device_pubkey).await;
    let session_token = match &started.payload {
        Some(core_response::Payload::MfaConfigStart(response)) => response.session_token.clone(),
        _ => panic!("expected MfaConfigStartResponse"),
    };
    let authorized = send_mfa_config_authorize(
        context,
        &session_token,
        MfaMethod::Totp,
        &generate_totp_code(user),
    )
    .await;
    assert!(
        matches!(
            authorized.payload,
            Some(core_response::Payload::MfaConfigAuthorize(_))
        ),
        "a valid TOTP code must authorize the session"
    );
    session_token
}

#[sqlx::test]
async fn test_email_setup_reports_smtp_disabled_during_session(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let mut context = HandlerTestContext::new(options).await;
    complete_proxy_handshake(&mut context).await;
    let _smtp = configure_working_smtp(&context.pool).await;
    let smtp_settings = Settings::get_current_settings().smtp.clone();
    let (mut user, device) = create_user_with_device(&context.pool).await;
    setup_user_totp_mfa(&context.pool, &mut user).await;
    let polling_token = create_polling_token(&context.pool, device.id).await;
    let session_token = start_authorized_session(
        &mut context,
        &polling_token,
        &device.wireguard_pubkey,
        &user,
    )
    .await;

    let mut settings = Settings::get_current_settings();
    settings.smtp.server = None;
    update_current_settings(&context.pool, settings)
        .await
        .unwrap();
    let failed = send_code_mfa_setup_start(&mut context, &session_token, MfaMethod::Email).await;
    let (status, _, code) = assert_error_response_full(&failed);
    assert_eq!(status, tonic::Code::Internal);
    assert_eq!(code, CoreErrorCode::SmtpNotConfigured);

    let mut settings = Settings::get_current_settings();
    settings.smtp = smtp_settings;
    update_current_settings(&context.pool, settings)
        .await
        .unwrap();
    let retried = send_code_mfa_setup_start(&mut context, &session_token, MfaMethod::Email).await;
    assert!(matches!(
        retried.payload,
        Some(core_response::Payload::CodeMfaSetupStartResponse(_))
    ));
    context.finish().await.expect_server_finished().await;
}
