use std::collections::HashSet;

use defguard_common::{
    csv::AsCsv,
    db::{
        Id,
        models::{
            BiometricAuth, Device, DeviceConfig, DeviceType, MFAMethod, Settings, User,
            WireguardNetwork,
            device::{DeviceInfo, WireguardNetworkDevice},
            polling_token::PollingToken,
            wireguard::ServiceLocationMode,
        },
    },
};
use defguard_core::{
    db::models::enrollment::{
        ENROLLMENT_TOKEN_TYPE, MFA_CONFIG_SESSION_TIMEOUT, MFA_CONFIG_TOKEN_TYPE, Token, TokenError,
    },
    device_access::{build_device_config, join_device_to_all_networks},
    enterprise::{
        db::models::{
            device_identity::DeviceIdentity, enterprise_settings::EnterpriseSettings,
            openid_provider::OpenIdProvider,
        },
        device_identity::{generate_attestation_challenge, verify_attestation},
        firewall::try_get_location_firewall_config,
        ldap::utils::ldap_add_user,
        licensed_mfa_setup_methods,
        limits::update_counts,
    },
    events::{
        ApiEvent, ApiEventType, BidiRequestContext, BidiStreamEvent, BidiStreamEventType,
        EnrollmentEvent, LdapSyncEventType,
    },
    grpc::{
        GatewayCommand, InstanceInfo,
        client_version::{
            ClientFeature, client_registration_source, should_omit_location_for_device,
            store_reported_client_info,
        },
        should_prevent_mfa_location_usage,
        utils::{build_device_config_response, parse_client_ip_agent, to_wire_device_config},
    },
    handlers::user::check_password_strength,
    headers::get_device_info,
    is_valid_phone_number,
    mail::templates::{
        TemplateLocation, enrollment_admin_notification, mfa_activation_mail, new_device_added_mail,
    },
};
use defguard_proto::{
    client_types::{
        ActivateUserRequest, AdminInfo, AttestationFinishRequest, AttestationFinishResponse,
        AttestationStartRequest, AttestationStartResponse, CodeMfaSetupFinishRequest,
        CodeMfaSetupFinishResponse, CodeMfaSetupStartRequest, CodeMfaSetupStartResponse,
        DeviceConfigResponse, EnrollmentStartRequest, EnrollmentStartResponse, ExistingDevice,
        InitialUserInfo, MfaMethod, NewDevice, RegisterMobileAuthRequest,
    },
    proxy::{CoreError, CoreErrorCode},
};
use sqlx::{PgConnection, PgPool, query_scalar};
use tokio::sync::mpsc::{UnboundedSender, error::SendError};
use tonic::Status;

use super::mfa_setup::RecoveryCodesPolicy;

pub(crate) struct EnrollmentServer {
    pool: PgPool,
    gateway_tx: UnboundedSender<GatewayCommand>,
    bidi_event_tx: UnboundedSender<BidiStreamEvent>,
    ldap_tx: UnboundedSender<LdapSyncEventType>,
    event_tx: UnboundedSender<ApiEvent>,
}

impl EnrollmentServer {
    #[must_use]
    pub(crate) fn new(
        pool: PgPool,
        gateway_tx: UnboundedSender<GatewayCommand>,
        bidi_event_tx: UnboundedSender<BidiStreamEvent>,
        ldap_tx: UnboundedSender<LdapSyncEventType>,
        event_tx: UnboundedSender<ApiEvent>,
    ) -> Self {
        Self {
            pool,
            gateway_tx,
            bidi_event_tx,
            ldap_tx,
            event_tx,
        }
    }

    /// Validates an enrollment session token.
    async fn validate_enrollment_session(&self, token: Option<&String>) -> Result<Token, Status> {
        let (token, is_enrollment) = self.validate_mfa_setup_session(token).await?;
        if !is_enrollment {
            error!(
                "Invalid token type used in enrollment process: {:?}",
                token.token_type
            );
            return Err(Status::permission_denied("invalid token"));
        }
        Ok(token)
    }

    /// Validates an enrollment or MFA configuration session.
    ///
    /// The returned flag is `true` for an enrollment session.
    async fn validate_mfa_setup_session(
        &self,
        token: Option<&String>,
    ) -> Result<(Token, bool), Status> {
        let Some(token) = token else {
            error!("Missing authorization header in request");
            return Err(Status::unauthenticated("Missing authorization header"));
        };
        let token = Token::find_by_id(&self.pool, token).await?;
        let token_type = token.token_type.as_deref();
        let (is_enrollment, timeout) = if token_type == Some(ENROLLMENT_TOKEN_TYPE) {
            (
                true,
                Settings::get_current_settings()
                    .enrollment_session_timeout()
                    .as_secs(),
            )
        } else if token_type == Some(MFA_CONFIG_TOKEN_TYPE) {
            (false, MFA_CONFIG_SESSION_TIMEOUT.as_secs())
        } else {
            error!("Invalid token type used in MFA setup: {token_type:?}");
            return Err(Status::permission_denied("invalid token"));
        };
        // Setup tokens are valid only after authorization, when `used_at` is set.
        if !token.is_session_valid(timeout) {
            error!("MFA setup session is not valid: {token:?}");
            return Err(Status::unauthenticated("Session expired"));
        }
        Ok((token, is_enrollment))
    }

    async fn validate_attestation_session(
        &self,
        token: &String,
        device_id: Id,
    ) -> Result<(Token, Device<Id>), Status> {
        let enrollment = self.validate_enrollment_session(Some(token)).await?;
        let user = enrollment.fetch_user(&self.pool).await?;
        if !user.is_active {
            return Err(Status::permission_denied("user is disabled"));
        }
        let device = Device::find_by_id(&self.pool, device_id)
            .await
            .map_err(|err| {
                error!("Failed to fetch device for attestation: {err}");
                Status::internal("failed to retrieve device")
            })?
            .ok_or_else(|| Status::not_found("device not found"))?;
        if device.user_id != enrollment.user_id {
            return Err(Status::permission_denied(
                "enrollment token is not valid for specified device",
            ));
        }
        if DeviceIdentity::find_by_device_id(&self.pool, device.id)
            .await
            .map_err(|err| {
                error!("Failed to fetch device identity for attestation: {err}");
                Status::internal("failed to retrieve device identity")
            })?
            .is_some()
        {
            return Err(Status::failed_precondition(
                "device already has an attestation identity",
            ));
        }
        Ok((enrollment, device))
    }

    #[instrument(skip_all)]
    pub(crate) async fn attestation_start(
        &self,
        request: AttestationStartRequest,
    ) -> Result<AttestationStartResponse, Status> {
        let (enrollment, device) = self
            .validate_attestation_session(&request.token, request.device_id)
            .await?;
        let identity = request
            .attestation_identity
            .as_ref()
            .ok_or_else(|| Status::invalid_argument("missing attestation identity"))?;
        let challenge =
            generate_attestation_challenge(&self.pool, &enrollment, &device, identity).await?;
        Ok(AttestationStartResponse {
            challenge: Some(challenge),
        })
    }

    #[instrument(skip_all)]
    pub(crate) async fn attestation_finish(
        &self,
        request: AttestationFinishRequest,
    ) -> Result<AttestationFinishResponse, Status> {
        let (enrollment, device) = self
            .validate_attestation_session(&request.token, request.device_id)
            .await?;
        let solution = request
            .solution
            .as_ref()
            .ok_or_else(|| Status::invalid_argument("missing attestation challenge solution"))?;
        let identity_state = verify_attestation(&self.pool, &enrollment, &device, solution).await?;
        Ok(AttestationFinishResponse {
            identity_state: Some(identity_state),
        })
    }

    /// Sends given `GatewayCommand` to be handled by gateway manager service
    pub(crate) fn send_gateway_command(&self, event: GatewayCommand) {
        if let Err(err) = self.gateway_tx.send(event) {
            error!("Error sending Gateway command: {err}");
        }
    }

    // Send event to the dedicated bidi stream event channel
    fn emit_event(
        &self,
        context: BidiRequestContext,
        event: EnrollmentEvent,
    ) -> Result<(), SendError<BidiStreamEvent>> {
        let event = BidiStreamEvent {
            context,
            event: BidiStreamEventType::Enrollment(Box::new(event)),
        };

        self.bidi_event_tx.send(event)
    }

    #[instrument(skip_all)]
    pub(crate) async fn start_enrollment(
        &self,
        request: EnrollmentStartRequest,
        info: Option<defguard_proto::proxy::DeviceInfo>,
    ) -> Result<EnrollmentStartResponse, Status> {
        debug!("Starting enrollment session.");
        // fetch enrollment token
        let mut enrollment = Token::find_by_id(&self.pool, &request.token).await?;

        if let Some(token_type) = &enrollment.token_type {
            if token_type != ENROLLMENT_TOKEN_TYPE {
                error!("Invalid token type used while trying to start enrollment: {token_type}");
                return Err(Status::permission_denied("invalid token"));
            }

            // fetch related users
            let user = enrollment.fetch_user(&self.pool).await?;
            let admin = enrollment.fetch_admin(&self.pool).await?;

            debug!(
                "Checking if user {}({:?}) is active",
                user.username, user.id
            );
            if !user.is_active {
                warn!(
                    "Can't start enrollment for disabled user {}.",
                    user.username
                );
                return Err(Status::permission_denied("user is disabled"));
            }
            info!(
                "User {}({:?}) is active, proceeding with enrollment",
                user.username, user.id
            );

            let mut transaction = self.pool.begin().await.map_err(|err| {
                error!("Failed to begin a transaction for enrollment: {err}");
                Status::internal("unexpected error")
            })?;

            // validate token & start session
            debug!(
                "Validating enrollment token and starting session for user {}({:?})",
                user.username, user.id,
            );
            let settings = Settings::get_current_settings();
            let session_deadline = enrollment
                .start_session(
                    &mut transaction,
                    settings.enrollment_session_timeout().as_secs(),
                )
                .await?;
            info!(
                "Enrollment session started for user {}({:?})",
                user.username, user.id
            );

            debug!(
                "Retrieving settings for enrollment of user {}({:?}).",
                user.username, user.id
            );
            debug!("Settings: {settings:?}");

            debug!(
                "Retrieving enterprise settings for enrollment of user {}({:?}).",
                user.username, user.id
            );
            let enterprise_settings =
                EnterpriseSettings::get(&mut *transaction)
                    .await
                    .map_err(|err| {
                        error!("Failed to get enterprise settings: {err}");
                        Status::internal("unexpected error")
                    })?;
            debug!("Enterprise settings: {enterprise_settings:?}");

            let vpn_setup_optional = settings.enrollment_vpn_step_optional;
            debug!(
                "Retrieving instance info for user {}({:?}).",
                user.username, user.id
            );

            let openid_provider = OpenIdProvider::get_current(&self.pool)
                .await
                .map_err(|err| {
                    error!("Failed to get OpenID provider: {err}");
                    Status::internal(format!("unexpected error: {err}"))
                })?;
            let smtp_configured = settings.smtp_configured();
            let device = match enrollment.device_id {
                Some(device_id) => Device::find_by_id(&mut *transaction, device_id)
                    .await
                    .map_err(|err| {
                        error!("Failed to get device {device_id} for enrollment: {err}");
                        Status::internal("unexpected error")
                    })?,
                None => None,
            };
            let instance_info = InstanceInfo::build(
                &self.pool,
                &settings,
                &user,
                openid_provider,
                device.as_ref(),
            )
            .await
            .map_err(|err| {
                error!("Failed to create instance info: {err}");
                Status::internal("unexpected error")
            })?;
            debug!("Instance info {instance_info:?}");

            debug!(
                "Preparing initial user info to send for user enrollment, user {}({:?}).",
                user.username, user.id
            );
            let (username, user_id) = (user.username.clone(), user.id);
            let user_info = initial_info_from_user(&self.pool, &user)
                .await
                .map_err(|err| {
                    error!(
                        "Failed to get user info for user {}({:?}): {err}",
                        username, user_id,
                    );
                    Status::internal("unexpected error")
                })?;
            debug!("User info {user_info:?}");

            debug!("Trying to get basic admin info...");
            let admin_info = admin.map(AdminInfo::from);
            debug!("Admin info {admin_info:?}");

            debug!("Creating enrollment start response for user {username}({user_id:?}).");
            let enterprise_settings =
                EnterpriseSettings::get(&mut *transaction)
                    .await
                    .map_err(|err| {
                        error!("Failed to get enterprise settings: {err}");
                        Status::internal("unexpected error")
                    })?;
            // Check if any MFA-enabled location has at least one flow step that
            // includes an internal MFA method (totp, email, biometric, or
            // mobileapprove). The boolean mfa_enabled cannot distinguish
            // internal from OIDC-only, so the predicate inspects the actual
            // flow shape.
            let instance_has_internal_mfa = query_scalar!(
                "SELECT EXISTS( \
                    SELECT 1 FROM wireguard_network wn \
                    JOIN location_mfa_flow lmf ON lmf.location_id = wn.id \
                    JOIN mfa_flow_step mfs ON mfs.flow_id = lmf.flow_id \
                    WHERE wn.mfa_enabled = true \
                    AND mfs.methods && ARRAY['totp','email','biometric','mobileapprove']::vpn_client_mfa_method[] \
                ) \"exists!\""
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|_| Status::internal("Failed to read data".to_owned()))?;
            let enrollment_settings = defguard_proto::client_types::EnrollmentSettings {
                vpn_setup_optional,
                smtp_configured,
                only_client_activation: enterprise_settings.only_client_activation,
                admin_device_management: enterprise_settings.admin_device_management,
                mfa_required: instance_has_internal_mfa,
            };
            let settings = Settings::get_current_settings();
            let final_page_content = if settings.enrollment_display_welcome_message {
                enrollment
                    .get_welcome_page_content(&mut transaction)
                    .await?
            } else {
                debug!(
                    "Skipping enrollment welcome page content because it is disabled in settings"
                );
                String::new()
            };
            let response = defguard_proto::client_types::EnrollmentStartResponse {
                admin: admin_info,
                user: Some(user_info),
                deadline_timestamp: session_deadline.assume_utc().unix_timestamp(),
                final_page_content,
                instance: Some(instance_info.into()),
                settings: Some(enrollment_settings),
            };
            debug!("Response {response:?}");

            transaction.commit().await.map_err(|err| {
                error!("Failed to commit transaction: {err}");
                Status::internal("unexpected error")
            })?;

            // Prepare event context and push the event
            let (ip, user_agent) = parse_client_ip_agent(&info).map_err(Status::internal)?;
            let context = BidiRequestContext::new(user_id, username, ip, user_agent);
            self.emit_event(context, EnrollmentEvent::EnrollmentStarted)
                .map_err(|err| {
                    error!("Failed to send event. Reason: {err}",);
                    Status::internal("unexpected error")
                })?;

            Ok(response)
        } else {
            debug!("Invalid enrollment token, the token does not have specified type.");
            Err(Status::permission_denied("invalid token"))
        }
    }

    #[instrument(skip_all)]
    pub(crate) async fn register_mobile_auth(
        &self,
        request: RegisterMobileAuthRequest,
    ) -> Result<(), Status> {
        debug!("Register mobile auth started");
        let enrollment = self
            .validate_enrollment_session(Some(&request.token))
            .await?;
        let user = enrollment.fetch_user(&self.pool).await?;
        Device::validate_pubkey(&request.device_pub_key).map_err(|err| {
            error!(
                "Invalid public key {}, device won't be registered as mobile MFA auth for user {}\
                ({:?}): {err}",
                request.device_pub_key, user.username, user.id
            );
            Status::invalid_argument("invalid pubkey")
        })?;
        let Some(device) = Device::find_by_pubkey(&self.pool, &request.device_pub_key)
            .await
            .map_err(|err| {
                error!("Failed to read devices from db: {err}");
                Status::internal("Something went wrong")
            })?
        else {
            return Err(Status::invalid_argument(
                "Device with given public key doesn't exist",
            ));
        };
        if device.user_id != enrollment.user_id {
            error!(
                "Enrollment token of user {}({}) does not match device with pubkey {}",
                user.username, user.id, request.device_pub_key
            );
            return Err(Status::unauthenticated(
                "enrollment token is not valid for specified device",
            ));
        }
        let mobile_auth = BiometricAuth::new(device.id, request.auth_pub_key);
        let _ = mobile_auth.save(&self.pool).await.map_err(|err| {
            error!("Failed to save mobile auth into db: {err}");
            Status::internal("Failed to save results")
        })?;
        info!(
            "User {}({}) registered mobile auth for device {}({})",
            user.username, user.id, device.name, device.id
        );
        Ok(())
    }

    fn validate_activated_user(request: &ActivateUserRequest) -> Result<(), Status> {
        if let Some(ref phone_number) = request.phone_number
            && !is_valid_phone_number(phone_number)
        {
            return Err(Status::new(
                tonic::Code::InvalidArgument,
                "invalid phone number",
            ));
        }

        Ok(())
    }

    async fn send_welcome_email_if_enabled(
        &self,
        enrollment: &Token,
        conn: &mut PgConnection,
        user: &User<Id>,
        ip_address: &str,
        device_info: Option<&str>,
    ) -> Result<(), Status> {
        let settings = Settings::get_current_settings();
        if !settings.enrollment_send_welcome_email {
            info!(
                "Skipping enrollment welcome email for user {} because it is disabled in settings",
                user.username
            );
            return Ok(());
        }

        debug!("Try to send welcome email...");
        match enrollment
            .send_welcome_email(conn, user, ip_address, device_info)
            .await
        {
            Ok(()) => info!("Welcome email sent to {} at {}", user.username, user.email),
            Err(err) => warn!(
                "Failed to send enrollment welcome email to {} at {}: {err}.",
                user.username, user.email
            ),
        }

        Ok(())
    }

    #[instrument(skip_all)]
    pub(crate) async fn activate_user(
        &self,
        request: ActivateUserRequest,
        req_device_info: Option<defguard_proto::proxy::DeviceInfo>,
    ) -> Result<(), Status> {
        debug!("Activating user account");
        let enrollment = self
            .validate_enrollment_session(request.token.as_ref())
            .await?;
        Self::validate_activated_user(&request)?;

        let ip_address;
        let device_info;
        if let Some(ref info) = req_device_info {
            ip_address = info.ip_address.clone();
            let user_agent = info.user_agent.clone().unwrap_or_default();
            device_info = Some(get_device_info(&user_agent));
        } else {
            ip_address = String::new();
            device_info = None;
        }
        debug!("IP address {ip_address}, device info {device_info:?}");

        // check if password is strong enough
        debug!("Verifying password strength for user activation process.");
        if let Some(password) = &request.password {
            if let Err(err) = check_password_strength(password) {
                error!("Password not strong enough: {err}");
                return Err(Status::invalid_argument("password not strong enough"));
            }
            debug!("Password is strong enough to complete the user activation process.");
        }

        // fetch related users
        let mut user = enrollment.fetch_user(&self.pool).await?;
        debug!(
            "Fetching user {} data to check if the user already has a password.",
            user.username
        );
        if user.is_enrolled() {
            error!("User {} already enrolled", user.username);
            return Err(Status::invalid_argument("user already enrolled"));
        }
        debug!("User doesn't have a password yet. Continue user activation process...");

        debug!("Verify if the user is active or disabled.");
        if !user.is_active {
            warn!(
                "Can't finalize enrollment for disabled user {}",
                user.username
            );
            return Err(Status::invalid_argument("user is disabled"));
        }
        debug!("User is active.");

        // Reject password-less activation for users whose password management is NOT
        // disabled. Externally-managed users (LDAP/AD or OIDC with the flag enabled)
        // are allowed to skip the password; local users must supply one.
        if request.password.is_none() {
            let oidc_disable_password_management =
                OpenIdProvider::current_disables_password_management(&self.pool)
                    .await
                    .map_err(|err| {
                        // Default to false on transient DB errors
                        error!("Failed to check OIDC password management flag: {err}");
                        Status::internal("unexpected error")
                    })?;
            let settings = Settings::get_current_settings();
            let is_admin = user.is_admin(&self.pool).await.map_err(|err| {
                error!("Failed to check if user is admin: {err}");
                Status::internal("unexpected error")
            })?;
            if !user.password_management_disabled(
                is_admin,
                &settings,
                oidc_disable_password_management,
            ) {
                return Err(Status::invalid_argument("password required for this user"));
            }
        }

        let mut transaction = self.pool.begin().await.map_err(|err| {
            error!("Failed to begin transaction: {err}");
            Status::internal("unexpected error")
        })?;

        // update user
        info!("Update user details and set a new password.");
        if request.phone_number.is_some() {
            user.phone = request.phone_number;
        }
        if let Some(password) = &request.password {
            user.set_password(password);
        }
        user.save(&mut *transaction).await.map_err(|err| {
            error!("Failed to update user {}: {err}", user.username);
            Status::internal("unexpected error")
        })?;
        debug!("Updating user details ended with success.");
        let _ = update_counts(&mut *transaction).await;

        self.send_welcome_email_if_enabled(
            &enrollment,
            &mut transaction,
            &user,
            &ip_address,
            device_info.as_deref(),
        )
        .await?;

        // send success notification to admin
        debug!(
            "Trying to fetch admin data from the token to send notification about activating user."
        );
        let admin = enrollment.fetch_admin(&mut *transaction).await?;

        if let Some(admin) = admin {
            debug!("Sending admin notification mail");
            if let Err(err) = enrollment_admin_notification(
                &admin.email,
                &mut transaction,
                user.name().as_str(),
                admin.name().as_str(),
                &ip_address,
                device_info.as_deref(),
            )
            .await
            {
                error!("Failed to send admin notification mail: {err}");
            }
        }

        // Unset the enrollment-pending flag (https://github.com/DefGuard/client/issues/647).
        user.enrollment_pending = false;

        // If this is an LDAP user completing remote self-enrollment, mark it as done so that
        // `is_enrolled()` returns `true` when `ldap_remote_enrollment_enabled` is set.
        if user.from_ldap {
            user.ldap_remote_enrollment_completed = true;
        }
        user.save(&mut *transaction).await.map_err(|err| {
            error!(
                "Failed to unset enrollment_pending flag for user {}: {err}",
                user.username
            );
            Status::internal("unexpected error")
        })?;

        transaction.commit().await.map_err(|err| {
            error!("Failed to commit transaction: {err}");
            Status::internal("unexpected error")
        })?;

        ldap_add_user(
            &mut user,
            request.password.as_deref(),
            &self.pool,
            &self.ldap_tx,
        )
        .await;

        info!("User {} activated", user.username);

        // Prepare event context and push the event
        let (ip, user_agent) = parse_client_ip_agent(&req_device_info).map_err(Status::internal)?;
        let context = BidiRequestContext::new(user.id, user.username.clone(), ip, user_agent);
        self.emit_event(context, EnrollmentEvent::EnrollmentCompleted)
            .map_err(|err| {
                error!("Failed to send event. Reason: {err}",);
                Status::internal("unexpected error")
            })?;

        Ok(())
    }

    #[instrument(skip_all)]
    pub(crate) async fn create_device(
        &self,
        request: NewDevice,
        req_device_info: Option<defguard_proto::proxy::DeviceInfo>,
    ) -> Result<DeviceConfigResponse, Status> {
        debug!("Adding new user device");
        let enrollment_token = self
            .validate_enrollment_session(request.token.as_ref())
            .await?;

        // fetch related users
        let user = enrollment_token.fetch_user(&self.pool).await?;

        // check if adding device by non-admin users is allowed
        debug!(
            "Fetching enterprise settings for device creation process for user {}({:?})",
            user.username, user.id,
        );
        let enterprise_settings = EnterpriseSettings::get(&self.pool).await.map_err(|err| {
            error!(
            "Failed to fetch enterprise settings for device creation process for user {}({:?}): \
            {err}",
            user.username, user.id,
        );
            Status::internal("unexpected error")
        })?;
        debug!("Enterprise settings: {enterprise_settings:?}");

        // add device
        debug!(
            "Verifying if user {}({:?}) is active",
            user.username, user.id
        );
        if !user.is_active {
            error!(
                "Can't create device for disabled user {}({:?})",
                user.username, user.id
            );
            return Err(Status::invalid_argument(
                "can't add device to disabled user",
            ));
        }
        info!(
            "User {}({:?}) is active, proceeding with device creation, pubkey: {}",
            user.username, user.id, request.pubkey
        );

        let ip_address;
        let device_info;
        if let Some(ref info) = req_device_info {
            ip_address = info.ip_address.clone();
            let user_agent = info.user_agent.clone().unwrap_or_default();
            device_info = Some(get_device_info(&user_agent));
        } else {
            ip_address = String::new();
            device_info = None;
        }
        debug!("IP address {}, device info {device_info:?}", ip_address);

        debug!(
            "Validating pubkey {} for device creation process for user {}({:?})",
            request.pubkey, user.username, user.id,
        );
        Device::validate_pubkey(&request.pubkey).map_err(|err| {
            error!(
                "Invalid pubkey {}, device won't be created for user {}({:?}): {err}",
                request.pubkey, user.username, user.id
            );
            Status::invalid_argument("invalid pubkey")
        })?;
        info!(
            "Pubkey {} is valid for device creation process for user {}({:?})",
            request.pubkey, user.username, user.id
        );

        // Make sure there is no device with the same pubkey, such state may lead to unexpected issues
        debug!(
            "Checking pubkey {} uniqueness for device creation process for user {}({:?}).",
            request.pubkey, user.username, user.id,
        );
        if let Some(device) = Device::find_by_pubkey(&self.pool, &request.pubkey)
            .await
            .map_err(|err| {
                error!(
                    "Failed to get device {} by its pubkey: {err}",
                    request.pubkey
                );
                Status::internal("unexpected error")
            })?
        {
            warn!(
                "User {}({:?}) failed to add device {}, identical pubkey ({}) already exists for device {}",
                user.username, user.id, request.name, request.pubkey, device.name
            );
            return Err(Status::invalid_argument("invalid key"));
        }
        info!(
            "Pubkey {} is unique for device creation process for user {}({:?}).",
            request.pubkey, user.username, user.id
        );

        let mut transaction = self.pool.begin().await.map_err(|err| {
            error!("Failed to begin transaction: {err}");
            Status::internal("unexpected error")
        })?;

        let (device, network_info, configs) = if let Some(device_id) = enrollment_token.device_id {
            debug!(
                "A device with ID {device_id} is attached to a received enrollment token, trying \
                to finish its configuration instead of creating a new one."
            );
            let mut device = Device::find_by_id(&mut *transaction, device_id)
                .await
                .map_err(|err| {
                    error!(
                        "Failed to find device with ID {device_id} for user {}({:?}): {err}",
                        user.username, user.id
                    );
                    Status::internal("unexpected error")
                })?
                .ok_or_else(|| {
                    error!(
                        "Device with ID {device_id} not found for user {}({:?}). Aborting device \
                        configuration process.",
                        user.username, user.id
                    );
                    Status::not_found("device not found")
                })?;

            let token_already_used = device.device_type != DeviceType::Network;
            if token_already_used {
                error!(
                    "Enrollment token of user {}({:?}) has already been used to add device {}.",
                    user.username, user.id, device.name
                );
                return Err(TokenError::EnrollmentTokenAlreadyUsed.into());
            }

            device.wireguard_pubkey.clone_from(&request.pubkey);
            device.configured = true;

            device.save(&mut *transaction).await.map_err(|err| {
                error!(
                    "Failed to save network device {} for user {}({:?}): {err}",
                    device.name, user.username, user.id
                );
                Status::internal("unexpected error")
            })?;

            let mut networks =
                WireguardNetwork::find_network_device_networks(&mut *transaction, device_id)
                    .await
                    .map_err(|err| {
                        error!(
                            "Failed to find networks for device {} for user {}({:?}): {err}",
                            device.name, user.username, user.id
                        );
                        Status::internal("unexpected error")
                    })?;

            let Some(network) = networks.pop() else {
                error!(
                    "Network device {} added by user {}({:?}) is not assigned to any networks. \
                    Aborting partial device configuration process.",
                    device.name, user.username, user.id
                );
                return Err(Status::not_found("network not found"));
            };
            // We popped the last network, there should be 0 left.
            if !networks.is_empty() {
                warn!(
                    "Network device {} added by user {}({:?}) is assigned to more than one \
                    network. Using the last network as a fallback.",
                    device.name, user.username, user.id
                );
            }

            let wireguard_network_device =
                WireguardNetworkDevice::find(&mut *transaction, device.id, network.id)
                    .await
                    .map_err(|err| {
                        error!("Failed to find WireguardNetworkDevice: {err}");
                        Status::internal("unexpected error")
                    })?
                    .ok_or_else(|| {
                        error!(
                            "Device {} not found in network {}",
                            device.name, network.name
                        );
                        Status::internal("unexpected error")
                    })?;
            let device_config =
                build_device_config(&mut transaction, &network, &wireguard_network_device, &user)
                    .await
                    .map_err(|err| {
                        error!(
                            "Failed to build device config for device {} for user {}({:?}): {err}",
                            device.name, user.username, user.id
                        );
                        Status::internal("unexpected error")
                    })?;
            let device_network_info = wireguard_network_device
                .to_device_network_info_runtime(&mut *transaction, &network)
                .await
                .map_err(|err| {
                    error!("Failed to get device network info: {err}");
                    Status::internal("unexpected error")
                })?;
            let configs = vec![device_config];
            let network_info = vec![device_network_info];

            (device, network_info, configs)
        } else {
            debug!(
                "Creating new device for user {}({:?}): {}.",
                user.username, user.id, request.name
            );
            let device = Device::new(
                request.name.clone(),
                request.pubkey.clone(),
                enrollment_token.user_id,
                DeviceType::User,
                None,
                true,
            );
            if device.name.is_empty() {
                return Err(Status::invalid_argument(
                    "Cannot add a new device with no name. You may be trying to add a new user device as a network device. Defguard CLI supports only network devices.",
                ));
            }
            let device = device.save(&mut *transaction).await.map_err(|err| {
                error!(
                    "Failed to save device {}, pubkey {} for user {}({:?}): {err}",
                    request.name, request.pubkey, user.username, user.id,
                );
                Status::internal("unexpected error")
            })?;
            enrollment_token
                .attach_device(&mut transaction, device.id)
                .await?;
            info!("New device created using a token: {device:?}.");
            let _ = update_counts(&self.pool).await;
            debug!(
                "Adding device {} to all existing user networks for user {}({:?}).",
                device.wireguard_pubkey, user.username, user.id,
            );
            let (network_info, configs) =
                join_device_to_all_networks(&mut transaction, &device, &user)
                    .await
                    .map_err(|err| {
                        error!(
                            "Failed to add device {} to existing networks: {err}",
                            device.name
                        );
                        Status::internal("unexpected error")
                    })?;
            info!(
                "Added device {} to all existing user networks for user {}({:?})",
                device.wireguard_pubkey, user.username, user.id
            );
            (device, network_info, configs)
        };

        // get all locations affected by device being added
        let mut affected_location_ids = HashSet::new();
        for network_info_item in network_info.clone() {
            affected_location_ids.insert(network_info_item.network_id);
        }

        // send firewall config updates to affected locations
        // if they have ACL enabled & enterprise features are active
        for location_id in affected_location_ids {
            if let Some(location) = WireguardNetwork::find_by_id(&mut *transaction, location_id)
                .await
                .map_err(|err| {
                    error!("Failed to fetch WireguardNetwork with ID {location_id}: {err}");
                    Status::internal("unexpected error")
                })?
                && let Some(firewall_config) =
                    try_get_location_firewall_config(&location, &mut transaction)
                        .await
                        .map_err(|err| {
                            error!("Failed to get firewall config for location {location}: {err}");
                            Status::internal("unexpected error")
                        })?
            {
                debug!(
                    "Sending firewall config update for location {location} affected by \
                        adding new device {}, user {}({})",
                    device.wireguard_pubkey, user.username, user.id
                );
                self.send_gateway_command(GatewayCommand::FirewallConfigChanged(
                    location_id,
                    firewall_config,
                ));
            }
        }

        debug!(
            "Sending DeviceCreated event to gateway for device {}, user {}({:?})",
            device.wireguard_pubkey, user.username, user.id,
        );
        self.send_gateway_command(GatewayCommand::DeviceCreated(DeviceInfo {
            device: device.clone(),
            network_info,
        }));
        info!(
            "Sent DeviceCreated event to gateway for device {}, user {}({:?})",
            device.wireguard_pubkey, user.username, user.id,
        );

        debug!(
            "Fetching settings for device {} creation process for user {}({:?})",
            device.wireguard_pubkey, user.username, user.id,
        );
        let settings = Settings::get_current_settings();
        debug!("Settings: {settings:?}");

        // create polling token for further client communication
        debug!(
            "Creating polling token for further client communication for device {}, user {}({:?})",
            device.wireguard_pubkey, user.username, user.id,
        );
        let token = PollingToken::new(device.id)
            .save(&mut *transaction)
            .await
            .map_err(|err| {
                error!(
                    "Failed to save PollingToken for device {}, user {}({:?}): {err}",
                    device.wireguard_pubkey, user.username, user.id
                );
                Status::internal("failed to save polling token")
            })?;
        info!(
            "Created polling token for further client communication for device: {}, user {}({:?})",
            device.wireguard_pubkey, user.username, user.id,
        );

        // Don't send locations whose MFA policy is above the active license.
        let mut licensed_configs = Vec::with_capacity(configs.len());
        for config in configs {
            let location = WireguardNetwork::find_by_id(&mut *transaction, config.network_id)
                .await
                .map_err(|err| {
                    error!(
                        "Failed to fetch WireguardNetwork with ID {}: {err}",
                        config.network_id
                    );
                    Status::internal("unexpected error")
                })?
                .ok_or_else(|| {
                    error!("WireguardNetwork with ID {} not found", config.network_id);
                    Status::internal("unexpected error")
                })?;
            if should_prevent_mfa_location_usage(&mut *transaction, &location)
                .await
                .map_err(|err| {
                    error!(
                        "Failed to read the MFA policy of location {}: {err}",
                        location.name
                    );
                    Status::internal("unexpected error")
                })?
            {
                warn!(
                    "Tried to use location {} whose MFA policy is above the active licence.",
                    location.name
                );
                continue;
            }
            licensed_configs.push(config);
        }

        // Don't send them service locations or posture-checked locations if they don't support it
        let configs = licensed_configs
            .into_iter()
            .filter(|config| {
                config.service_location_mode == ServiceLocationMode::Disabled
                    || ClientFeature::ServiceLocations
                        .is_supported_by_device(req_device_info.as_ref())
            })
            .filter(|config| {
                !config.posture_check_required
                    || ClientFeature::PostureChecks.is_supported_by_device(req_device_info.as_ref())
            })
            .filter(|config| {
                !should_omit_location_for_device(
                    config.location_mfa_mode.clone(),
                    req_device_info.as_ref(),
                )
            })
            .collect::<Vec<DeviceConfig>>();

        let template_locations = configs
            .iter()
            .map(|c| TemplateLocation {
                name: c.network_name.clone(),
                assigned_ips: c.address.as_csv(),
            })
            .collect::<Vec<_>>();

        debug!(
            "Sending device created mail for device {}, user {}({:?})",
            device.wireguard_pubkey, user.username, user.id
        );
        new_device_added_mail(
            &user.email,
            &mut transaction,
            &device.name,
            &device.wireguard_pubkey,
            &template_locations,
            Some(&ip_address),
            device_info.as_deref(),
        )
        .await
        .map_err(|_| Status::internal("error rendering email template"))?;

        transaction.commit().await.map_err(|err| {
            error!(
                "Failed to commit transaction, device {} won't be created for user {}({:?}): {err}",
                device.wireguard_pubkey, user.username, user.id,
            );
            Status::internal("unexpected error")
        })?;

        info!("Device {} remote configuration done.", device.name);
        store_reported_client_info(&self.pool, device.id, req_device_info.as_ref()).await;

        let openid_provider = OpenIdProvider::get_current(&self.pool)
            .await
            .map_err(|err| {
                error!("Failed to get OpenID provider: {err}");
                Status::internal(format!("unexpected error: {err}"))
            })?;
        let instance_info =
            InstanceInfo::build(&self.pool, &settings, &user, openid_provider, Some(&device))
                .await
                .map_err(|err| {
                    error!("Failed to create instance info: {err}");
                    Status::internal("unexpected error")
                })?;

        let supports_multi_step_mfa =
            ClientFeature::MultiStepMfa.is_supported_by_device(req_device_info.as_ref());

        let mut wire_configs = Vec::with_capacity(configs.len());
        for device_config in configs {
            let config = to_wire_device_config(
                device_config,
                &instance_info.configured_methods,
                supports_multi_step_mfa,
            )?;
            wire_configs.push(config);
        }

        let response = DeviceConfigResponse {
            device: Some(device.clone().into()),
            configs: wire_configs,
            instance: Some(instance_info.into()),
            token: Some(token.token),
            identity_state: None,
            possession_challenge: None,
        };

        // Prepare event context and push the event
        let (ip, user_agent) = parse_client_ip_agent(&req_device_info).map_err(Status::internal)?;
        let context = BidiRequestContext::new(user.id, user.username.clone(), ip, user_agent);
        self.emit_event(context, EnrollmentEvent::EnrollmentDeviceAdded { device })
            .map_err(|err| {
                error!("Failed to send event. Reason: {err}",);
                Status::internal("unexpected error")
            })?;

        Ok(response)
    }

    /// Get all information needed to update instance information for desktop client
    #[instrument(skip_all)]
    pub(crate) async fn get_network_info(
        &self,
        request: ExistingDevice,
        device_info: Option<defguard_proto::proxy::DeviceInfo>,
    ) -> Result<DeviceConfigResponse, Status> {
        debug!("Getting network info for device: {:?}", request.pubkey);
        let token = self
            .validate_enrollment_session(request.token.as_ref())
            .await?;

        Device::validate_pubkey(&request.pubkey).map_err(|_| {
            error!("Invalid pubkey {}", &request.pubkey);
            Status::invalid_argument("invalid pubkey")
        })?;
        // Find existing device by public key.
        let Ok(Some(device)) = Device::find_by_pubkey(&self.pool, &request.pubkey).await else {
            error!("Failed to fetch device by pubkey: {}", &request.pubkey);
            return Err(Status::not_found("device not found"));
        };

        // check if device owner matches used enrollment token
        if device.user_id != token.user_id {
            error!(
                "Enrollment token does not match device with pubkey {}",
                request.pubkey
            );
            return Err(Status::unauthenticated(
                "enrollment token is not valid for specified device",
            ));
        }

        store_reported_client_info(&self.pool, device.id, device_info.as_ref()).await;
        let token = new_polling_token(&self.pool, &device).await?;
        build_device_config_response(&self.pool, device, Some(token), device_info).await
    }

    #[instrument(skip_all)]
    pub(crate) async fn mfa_setup_start(
        &self,
        request: CodeMfaSetupStartRequest,
    ) -> Result<CodeMfaSetupStartResponse, CoreError> {
        debug!("Starting MFA setup");
        let method = request.method();
        if !licensed_mfa_setup_methods().contains(&method.into()) {
            warn!("Refusing to start {method} MFA setup; the active license does not allow it");
            return Err(CoreError::invalid_argument("Method not supported"));
        }
        let (mut token, is_enrollment) = self
            .validate_mfa_setup_session(Some(&request.token))
            .await?;
        let mut user = token.fetch_user(&self.pool).await.map_err(Status::from)?;
        // Enrollment cannot configure an already enrolled user; MFA configuration can.
        if is_enrollment && user.is_enrolled() {
            return Err(Status::permission_denied("User is already enrolled").into());
        }
        match method {
            MfaMethod::Email => {
                let settings = Settings::get_current_settings();
                if !settings.smtp_configured() {
                    error!("Unable to start email MFA setup; SMTP is not configured");
                    return Err(CoreError::internal("SMTP not configured")
                        .with_code(CoreErrorCode::SmtpNotConfigured));
                }
                user.new_email_secret(&self.pool).await.map_err(|_| {
                    error!("Failed to create email secret");
                    Status::internal("Failed to setup email mfa".to_owned())
                })?;
                info!("Created email secret for {}", &user.username);
                let mut transaction = self.pool.begin().await.map_err(|err| {
                    error!("Failed to begin database transaction\nReason:{err}");
                    Status::internal("Failed begin database transaction".to_owned())
                })?;
                let code = user.generate_email_mfa_code().map_err(|err| {
                    error!("Failed to generate MFA code for {user}\nReason:{err}");
                    Status::internal("Failed to generate MFA code".to_owned())
                })?;
                mfa_activation_mail(
                    &user.email,
                    &mut transaction,
                    &user.first_name,
                    &code,
                    None,
                    true,
                )
                .await
                .map_err(|err| {
                    error!("Failed to send MFA activation email\nReason:{err}");
                    Status::internal("Failed to send activation email".to_owned())
                })?;
                Ok(CodeMfaSetupStartResponse {
                    totp_secret: None,
                    fido2_creation_challenge: None,
                })
            }
            MfaMethod::Totp => {
                let secret = user.new_totp_secret(&self.pool).await.map_err(|_| {
                    error!("Failed to make new TOTP secret");
                    Status::internal("Failed to make new TOTP secret".to_owned())
                })?;
                info!("New TOTP secret created for {}", &user.username);
                Ok(CodeMfaSetupStartResponse {
                    totp_secret: Some(secret),
                    fido2_creation_challenge: None,
                })
            }
            MfaMethod::Fido2 => {
                let challenge = token
                    .start_fido2_setup(&self.pool, &user)
                    .await
                    .map_err(Status::from)?;
                info!("Started FIDO2 setup for {}", &user.username);
                Ok(CodeMfaSetupStartResponse {
                    totp_secret: None,
                    fido2_creation_challenge: Some(challenge),
                })
            }
            _ => Err(CoreError::invalid_argument("Method not supported")),
        }
    }

    #[instrument(skip_all)]
    pub(crate) async fn mfa_setup_finish(
        &self,
        request: CodeMfaSetupFinishRequest,
        info: Option<defguard_proto::proxy::DeviceInfo>,
    ) -> Result<CodeMfaSetupFinishResponse, Status> {
        debug!("Finishing MFA setup");
        let (mut token, is_enrollment) = self
            .validate_mfa_setup_session(Some(&request.token))
            .await?;
        let method = request.method();
        if !licensed_mfa_setup_methods().contains(&method.into()) {
            warn!("Refusing to finish {method} MFA setup; the active license does not allow it");
            return Err(Status::invalid_argument("Method not supported"));
        }
        let mut user = token.fetch_user(&self.pool).await?;
        // Enrollment cannot configure an already enrolled user; MFA configuration can.
        if is_enrollment && user.is_enrolled() {
            return Err(Status::permission_denied("User is already enrolled"));
        }

        let mut transaction = self.pool.begin().await.map_err(|err| {
            error!("Failed to begin database transaction: {err}");
            Status::internal("Failed to begin database transaction".to_owned())
        })?;

        let (mfa_method, event) = match method {
            MfaMethod::Email => {
                if !user.verify_email_mfa_code(&request.code) {
                    return Err(Status::invalid_argument("Email code invalid".to_owned()));
                }
                user.enable_email_mfa(&mut *transaction)
                    .await
                    .map_err(|_| Status::internal("Enabling method failed.".to_owned()))?;
                (MFAMethod::Email, ApiEventType::MfaEmailEnabled)
            }
            MfaMethod::Totp => {
                if !user.verify_totp_code(&request.code) {
                    return Err(Status::invalid_argument("Code invalid".to_owned()));
                }
                user.enable_totp(&mut *transaction)
                    .await
                    .map_err(|_| Status::internal("Enabling method failed.".to_owned()))?;
                (MFAMethod::OneTimePassword, ApiEventType::MfaTotpEnabled)
            }
            MfaMethod::Fido2 => {
                // The attestation is the proof. Like the REST WebAuthn finish, the key is saved
                // on the pool rather than in the transaction.
                let name = request.name.clone().ok_or_else(|| {
                    Status::invalid_argument("Missing security key name".to_owned())
                })?;
                let attestation = request.fido2_attestation.as_deref().ok_or_else(|| {
                    Status::invalid_argument("Missing FIDO2 attestation".to_owned())
                })?;
                let source = client_registration_source(info.as_ref());
                let key = token
                    .finish_fido2_setup(&self.pool, user.id, name, attestation, source)
                    .await?;
                (
                    MFAMethod::Webauthn,
                    ApiEventType::MfaSecurityKeyAdded { key },
                )
            }
            _ => {
                return Err(Status::invalid_argument("Method not supported"));
            }
        };
        // New enrollments get fresh recovery codes, existing users keep their current ones.
        let recovery_codes = super::mfa_setup::finalize_mfa_factor(
            &self.pool,
            &self.event_tx,
            transaction,
            &mut user,
            mfa_method,
            event,
            info,
            if is_enrollment {
                RecoveryCodesPolicy::Fresh
            } else {
                RecoveryCodesPolicy::KeepOrIssue
            },
        )
        .await?;
        info!(
            "Successfully enabled MFA method {} for user {}",
            method.as_str_name(),
            &user.username
        );
        Ok(CodeMfaSetupFinishResponse { recovery_codes })
    }
}

async fn initial_info_from_user(
    pool: &PgPool,
    user: &User<Id>,
) -> Result<InitialUserInfo, sqlx::Error> {
    let enrolled = user.is_enrolled();
    let devices = user.user_devices(pool).await?;
    let device_names = devices.into_iter().map(|dev| dev.device.name).collect();
    let is_admin = user.is_admin(pool).await?;
    let oidc_disable_password_management =
        OpenIdProvider::current_disables_password_management(pool).await?;
    let settings = Settings::get_current_settings();
    let password_management_disabled =
        user.password_management_disabled(is_admin, &settings, oidc_disable_password_management);
    Ok(InitialUserInfo {
        first_name: user.first_name.clone(),
        last_name: user.last_name.clone(),
        login: user.username.clone(),
        email: user.email.clone(),
        phone_number: user.phone.clone(),
        is_active: user.is_active,
        device_names,
        enrolled,
        is_admin,
        password_management_disabled,
    })
}

// Create a new token for configuration polling.
pub async fn new_polling_token(pool: &PgPool, device: &Device<Id>) -> Result<String, Status> {
    debug!(
        "Making a new polling token for device {}",
        device.wireguard_pubkey
    );
    let mut transaction = pool.begin().await.map_err(|err| {
        error!("Failed to start transaction while making a new polling token: {err}");
        Status::internal(format!("unexpected error: {err}"))
    })?;

    // 1. Delete existing polling token for the device, if it exists
    // 2. Create a new polling token for the device
    PollingToken::delete_for_device_id(&mut *transaction, device.id)
        .await
        .map_err(|err| {
            error!("Failed to delete polling token: {err}");
            Status::internal(format!("unexpected error: {err}"))
        })?;
    let new_token = PollingToken::new(device.id)
        .save(&mut *transaction)
        .await
        .map_err(|err| {
            error!("Failed to save new polling token: {err}");
            Status::internal(format!("unexpected error: {err}"))
        })?;

    transaction.commit().await.map_err(|err| {
        error!("Failed to commit transaction while making a new polling token: {err}");
        Status::internal(format!("unexpected error: {err}"))
    })?;
    info!(
        "New polling token created for device {}",
        device.wireguard_pubkey
    );

    Ok(new_token.token)
}

#[cfg(test)]
mod test {
    use defguard_common::db::{
        models::{
            Settings, User,
            settings::{initialize_current_settings, update_current_settings},
        },
        setup_pool,
    };
    use defguard_core::db::models::enrollment::{ENROLLMENT_TOKEN_TYPE, Token};
    use defguard_proto::{client_types::EnrollmentStartRequest, proxy::DeviceInfo};
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use tokio::sync::mpsc::unbounded_channel;

    use super::EnrollmentServer;

    #[sqlx::test]
    async fn test_send_welcome_email_if_disabled_skips_mail(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;

        let user = User::new(
            "test_user_disabled_mail",
            None,
            "Test",
            "User",
            "user-disabled-mail@test.com",
            None,
        )
        .save(&pool)
        .await
        .unwrap();

        let token = Token::new(
            user.id,
            None,
            Some(user.email.clone()),
            10,
            Some(ENROLLMENT_TOKEN_TYPE.to_owned()),
        );

        Settings::initialize_runtime_defaults(&pool).await.unwrap();
        initialize_current_settings(&pool).await.unwrap();

        let mut settings = Settings::get_current_settings();
        settings.enrollment_send_welcome_email = false;
        update_current_settings(&pool, settings).await.unwrap();

        let (gateway_tx, _) = unbounded_channel();
        let (bidi_event_tx, _) = unbounded_channel();
        let (ldap_tx, _) = unbounded_channel();
        let (event_tx, _) = unbounded_channel();
        let server =
            EnrollmentServer::new(pool.clone(), gateway_tx, bidi_event_tx, ldap_tx, event_tx);

        let mut transaction = pool.begin().await.unwrap();
        let result = server
            .send_welcome_email_if_enabled(&token, &mut transaction, &user, "127.0.0.1", None)
            .await;

        assert!(result.is_ok());
    }

    #[sqlx::test]
    async fn test_display_welcome_message_if_disabled_returns_empty(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;

        let user = User::new(
            "test_user_disabled_display",
            None,
            "Test",
            "User",
            "user-disabled-display@test.com",
            None,
        )
        .save(&pool)
        .await
        .unwrap();

        let token = Token::new(
            user.id,
            None,
            Some(user.email.clone()),
            3600,
            Some(ENROLLMENT_TOKEN_TYPE.to_owned()),
        );
        token.save(&pool).await.unwrap();

        Settings::initialize_runtime_defaults(&pool).await.unwrap();
        initialize_current_settings(&pool).await.unwrap();

        let mut settings = Settings::get_current_settings();
        assert!(
            settings
                .enrollment_welcome_message
                .as_deref()
                .is_some_and(|msg| !msg.is_empty()),
            "welcome message template must be non-empty for this test to be meaningful"
        );
        settings.enrollment_display_welcome_message = false;
        update_current_settings(&pool, settings).await.unwrap();

        let (gateway_tx, _gateway_rx) = unbounded_channel();
        let (bidi_event_tx, _bidi_events_rx) = unbounded_channel();
        let (ldap_tx, _ldap_rx) = unbounded_channel();
        let (event_tx, _event_rx) = unbounded_channel();
        let server =
            EnrollmentServer::new(pool.clone(), gateway_tx, bidi_event_tx, ldap_tx, event_tx);

        let request = EnrollmentStartRequest {
            token: token.id.clone(),
        };
        let device_info = DeviceInfo {
            ip_address: "127.0.0.1".to_owned(),
            user_agent: None,
            version: None,
            platform: None,
        };
        let response = server
            .start_enrollment(request, Some(device_info))
            .await
            .expect("start_enrollment should succeed");

        assert!(
            response.final_page_content.is_empty(),
            "final_page_content should be empty when display is disabled, got: {}",
            response.final_page_content
        );
    }
}
