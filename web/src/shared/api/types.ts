import type { MigrationWizardStepValue } from '../../pages/MigrationWizardPage/types';
import type { PolicyOsVariant } from '../components/SystemSelector/types';
import type {
  ActivityLogEventTypeValue,
  ActivityLogModuleValue,
} from './activity-log-types';

export type Resource = object & { id: number };

export type CheckResource = 'email' | 'username';

export interface CheckReservedParams {
  resource: CheckResource;
  value: string;
}

export interface CheckReservedResponse {
  available: boolean;
}

export type ResourceById<T extends object> = {
  [id: number]: T | undefined;
};

export interface ResourceDisplay {
  id: number;
  display: string;
}

export interface MigrationWizardLocationState {
  locations: number[];
  current_location: number;
}
export interface MigrationWizardProxyUrl {
  domain: string;
  port: number;
}

export interface MigrationWizardApiState {
  current_step: MigrationWizardStepValue;
  location_state: MigrationWizardLocationState | null;
  proxy_url: MigrationWizardProxyUrl | null;
}

export interface MigrationWizardStateResponse extends MigrationWizardApiState {
  ldap_migration_required: boolean;
}

export interface LdapMigrationRepairResponse {
  found: number;
  migrated: number;
  logs: string[];
}

export interface SessionInfo {
  authorized: boolean;
  is_admin: boolean;
  // if it's not null then wizard is in progress / complete = false
  active_wizard: ActiveWizardValue | null;
  username: string | null;
  cookie_domain: string | null;
}

export interface GatewayTokenResponse {
  grpc_url: string;
  token: string;
}

export interface CreateCARequest {
  common_name: string;
  email: string;
  validity_period_years: number;
}

export interface GetCAResponse {
  ca_cert_pem: string;
  subject_common_name: string;
  not_before: string;
  not_after: string;
  valid_for_days: number;
  ca_expiry?: string | null;
  subject_email?: string | null;
}

export const CoreCertSource = {
  None: 'None',
  SelfSigned: 'SelfSigned',
  Custom: 'Custom',
} as const;
export type CoreCertSourceValue = (typeof CoreCertSource)[keyof typeof CoreCertSource];

export const EdgeCertSource = {
  None: 'None',
  SelfSigned: 'SelfSigned',
  LetsEncrypt: 'LetsEncrypt',
  Custom: 'Custom',
} as const;
export type EdgeCertSourceValue = (typeof EdgeCertSource)[keyof typeof EdgeCertSource];

export interface GetCertsResponse {
  core_http_cert_source: CoreCertSourceValue;
  core_http_cert_expiry: string | null;
  core_http_cert_domain: string | null;
  proxy_http_cert_source: EdgeCertSourceValue;
  proxy_http_cert_expiry: string | null;
  proxy_http_cert_domain: string | null;
}

export interface UploadCARequest {
  cert_file: string;
}

export interface CreateAdminRequest {
  first_name: string;
  last_name: string;
  username: string;
  email: string;
  password: string;
}

export interface SetGeneralConfigRequest {
  default_admin_group_name: string;
  default_authentication: number;
  default_mfa_code_lifetime: number;
  admin_username: string;
}

export interface MigrationGeneralConfigRequest {
  defguard_url: string;
  default_mfa_code_lifetime: number;
  public_proxy_url: string;
}

export type InternalSslType = 'none' | 'defguard_ca' | 'own_cert';

export interface SetAutoAdoptionInternalUrlSettingsRequest {
  defguard_url: string;
  ssl_type: InternalSslType;
  cert_pem?: string;
  key_pem?: string;
}

export interface CertInfo {
  common_name: string;
  valid_for_days: number;
  not_before: string;
  not_after: string;
}

export interface SetAutoAdoptionInternalUrlSettingsResponse {
  cert_info: CertInfo | null;
}

export interface SetCoreInternalUrlSettingsRequest {
  ssl_type: InternalSslType;
  cert_pem?: string;
  key_pem?: string;
}

export interface SetCoreInternalUrlSettingsResponse {
  cert_info: CertInfo | null;
}

export interface SetEdgeExternalUrlSettingsRequest {
  ssl_type: ExternalSslType;
  cert_pem?: string;
  key_pem?: string;
}

export interface SetEdgeExternalUrlSettingsResponse {
  cert_info: CertInfo | null;
}

export interface SetAutoAdoptionExternalUrlSettingsRequest {
  public_proxy_url: string;
  ssl_type: ExternalSslType;
  cert_pem?: string;
  key_pem?: string;
}

export type ExternalSslType = 'none' | 'lets_encrypt' | 'defguard_ca' | 'own_cert';

export interface SetAutoAdoptionExternalUrlSettingsResponse {
  cert_info: CertInfo | null;
}

export interface GetExternalSslInfoResponse {
  ca_cert_pem: string | null;
}

export interface GetInternalSslInfoResponse {
  ca_cert_pem: string | null;
}

export interface SetAutoAdoptionVpnSettingsRequest {
  vpn_public_ip: string;
  vpn_wireguard_port: number;
  vpn_gateway_address: string;
  vpn_allowed_ips: string;
  vpn_dns_server_ip: string;
}

export interface SetAutoAdoptionMfaSettingsRequest {
  mfa_enabled: boolean;
}

export interface ValidateDeviceIpsRequest {
  ips: string[];
  locationId: number;
  deviceId?: number;
}

export interface IpValidation {
  valid: boolean;
  available: boolean;
}
export interface AvailableLocationIP {
  ip: string;
  network_part: string;
  modifiable_part: string;
  network_prefix: string;
}

export type AvailableLocationIpResponse = AvailableLocationIP[];

export interface DeviceIps {
  device_id: number;
  device_name: string;
  wireguard_ips: AvailableLocationIP[];
}

export interface LocationDevices {
  location_id: number;
  location_name: string;
  devices: DeviceIps[];
}

export interface LocationDevicesResponse {
  locations: LocationDevices[];
}

export interface DeviceLocationIp {
  location_id: number;
  location_name: string;
  wireguard_ips: AvailableLocationIP[];
}

export interface DeviceLocationIpsResponse {
  locations: DeviceLocationIp[];
}

export interface StaticIpAssignment {
  device_id: number;
  location_id: number;
  ips: string[];
}

export type AssignStaticIpsRequest = StaticIpAssignment[];

export interface ValidateIpAssignmentRequest {
  device_id: number;
  ip: string;
  location: number;
}

export type AddUsersToGroupsRequest = {
  groups: string[];
  users: number[];
};
export interface GroupInfo {
  id: number;
  name: string;
  members: string[];
  vpn_locations: string[];
  is_admin: boolean;
}

export interface EditGroupRequest extends CreateGroupRequest {
  id: number;
}

export interface CreateGroupRequest {
  name: string;
  members?: string[];
  is_admin: boolean;
}

export const UserMfaMethod = {
  None: 'none',
  OneTimePassword: 'OneTimePassword',
  Email: 'Email',
  Webauthn: 'Webauthn',
} as const;

export type UserMfaMethodValue = (typeof UserMfaMethod)[keyof typeof UserMfaMethod];

export interface OAuth2AuthorizedApps {
  oauth2client_id: number;
  oauth2client_name: string;
}

export interface User {
  id: number;
  username: string;
  first_name: string;
  last_name: string;
  name: string;
  mfa_method: UserMfaMethodValue;
  mfa_enabled: boolean;
  totp_enabled: boolean;
  email_mfa_enabled: boolean;
  email: string;
  groups: string[];
  is_active: boolean;
  enrolled: boolean;
  is_admin: boolean;
  ldap_pass_requires_change: boolean;
  password_management_disabled: boolean;
  phone: string | null;
  authorized_apps?: OAuth2AuthorizedApps[];
  devices: Device[];
  has_non_mfa_location_access: boolean;
  has_non_posture_location_access: boolean;
}

export interface LoginRequest {
  username: string;
  password: string;
}

export interface LoginMfaResponse {
  mfa_method: UserMfaMethodValue;
  totp_available: boolean;
  webauthn_available: boolean;
  email_available: boolean;
}

export interface LoginResponseBasic {
  url?: string;
  user?: User;
}

export interface MfaCompleteResponse {
  user: User;
  url?: string;
}

export type LoginResponse = LoginResponseBasic | LoginMfaResponse;

export interface DeviceNetworkInfo {
  device_wireguard_ips: string[];
  is_active: boolean;
  network_gateway_ip: string;
  network_id: number;
  network_name: string;
  last_connected_at?: string;
  last_connected_ip?: string;
  mfa_enabled: boolean;
}

export interface Device {
  id: number;
  user_id: number;
  name: string;
  wireguard_pubkey: string;
  created: string;
  state: DeviceStateValue;
  networks: DeviceNetworkInfo[];
}

export const AuthenticatorKind = {
  Hardware: 'hardware',
  Unknown: 'unknown',
} as const;

export type AuthenticatorKindValue =
  (typeof AuthenticatorKind)[keyof typeof AuthenticatorKind];

export const RegistrationSource = {
  Core: 'core',
  Desktop: 'desktop',
  Mobile: 'mobile',
} as const;

export type RegistrationSourceValue =
  (typeof RegistrationSource)[keyof typeof RegistrationSource];

export interface SecurityKey {
  id: number;
  name: string;
  authenticator_name: string | null;
  authenticator_kind: AuthenticatorKindValue;
  registration_source: RegistrationSourceValue;
}

export type UserProfileResponse = {
  user: User;
  security_keys: SecurityKey[];
  biometric_enabled_devices: number[];
};

export interface UserDevice extends Device {
  biometry_enabled: boolean;
}

export interface UserProfile {
  user: User;
  devices: UserDevice[];
  security_keys: SecurityKey[];
}

export interface UserChangePasswordRequest {
  new_password: string;
  old_password: string;
}

export interface AdminChangeUserPasswordRequest {
  new_password: string;
  username: string;
}

export interface TotpInitResponse {
  secret: string;
}

export interface EnableMfaMethodResponse {
  codes?: string[];
}

export interface MfaFinishResponse {
  url?: string;
  user?: User;
}

export const WebErrorCode = {
  NetworkFull: 'network_full',
  UserGroupsNotSynced: 'user_groups_not_synced',
  LicenseLimitReached: 'license_limit_reached',
  CertMissingCertPem: 'cert_missing_cert_pem',
  CertMissingKeyPem: 'cert_missing_key_pem',
  CertInvalidCertOrKey: 'cert_invalid_cert_or_key',
  CertInvalidValidityPeriod: 'cert_invalid_validity_period',
  CertExpired: 'cert_expired',
  CertNotYetValid: 'cert_not_yet_valid',
  CertParseError: 'cert_parse_error',
  SmtpNotConfigured: 'smtp_not_configured',
  MailSendFailed: 'mail_send_failed',
} as const;

export type WebErrorCode = (typeof WebErrorCode)[keyof typeof WebErrorCode];

export type ApiErrorMessageKey = `api_error_${WebErrorCode}`;

export interface ApiError {
  msg?: string;
  message?: string;
  code?: WebErrorCode;
}

export const ApiResponseCode = {
  LicenseReactivated: 'license_reactivated',
} as const;

export type ApiResponseCode = (typeof ApiResponseCode)[keyof typeof ApiResponseCode];

export interface AppInfoExceededLimits {
  user: boolean;
  wireguard_network: boolean;
}

export interface LicenseAppInfo {
  enterprise: boolean;
  limits_exceeded: AppInfoExceededLimits;
  any_limit_exceeded: boolean;
  tier?: string | null;
}

export interface LimitInfo {
  current: number;
  limit: number;
}

export interface LicenseLimitsInfo {
  locations: LimitInfo;
  users: LimitInfo;
  devices?: LimitInfo | null;
  user_devices?: LimitInfo | null;
  network_devices?: LimitInfo | null;
}

export interface LicenseCheckCounts {
  user: number;
  user_device: number;
  network_device: number;
  location: number;
}

export interface LicenseCheckLimits {
  users: number;
  devices: number;
  locations: number;
  network_devices?: number | null;
}

export interface LicenseCheckResponse {
  limits: LicenseCheckLimits | null;
  counts: LicenseCheckCounts;
}

export const LicenseTier = {
  Business: 'Business',
  Enterprise: 'Enterprise',
} as const;

export const SupportType = {
  Free: 'Free',
  Basic: 'Basic',
  Direct: 'Direct',
  BasicEnterprise: 'BasicEnterprise',
  DirectEnterprise: 'DirectEnterprise',
} as const;

// Additive, per-license feature grants mirrored from the backend `LicenseFeature` enum.
// Each value enables a single enterprise capability regardless of the license tier.
export const LicenseFeature = {
  ServiceLocations: 'ServiceLocations',
  DevicePosture: 'DevicePosture',
  AclAllowedIps: 'AclAllowedIps',
  ComponentHa: 'ComponentHa',
  GroupMTUOverride: 'GroupMTUOverride',
  MfaFlow: 'MfaFlow',
  Fido2: 'Fido2',
} as const;

export type LicenseFeatureValue = (typeof LicenseFeature)[keyof typeof LicenseFeature];

export type LicenseTierValue = (typeof LicenseTier)[keyof typeof LicenseTier];
export type SupportTypeValue = (typeof SupportType)[keyof typeof SupportType];

export type SupportTypeNarrowValue = 'Free' | 'Basic' | 'Direct';

export interface LicenseInfo extends LicenseInfoApi {
  support_type_narrow: SupportTypeNarrowValue;
}

export interface LicenseInfoApi {
  subscription: boolean;
  valid_until: string | null;
  expired: boolean;
  limits_exceeded: boolean;
  tier: LicenseTierValue;
  support_type: SupportTypeValue;
  limits: LicenseLimitsInfo | null;
  // Effective set of enabled enterprise features (tier-granted plus additive flags).
  features: LicenseFeatureValue[];
  customer_id: string;
}

export interface LicenseInfoResponse {
  license_info: LicenseInfoApi | null;
}

export interface LdapInfo {
  enabled: boolean;
  ad: boolean;
}

export interface ApplicationInfo {
  version: string | null;
  network_present: boolean;
  smtp_enabled: boolean;
  external_openid_enabled: boolean;
  ldap_info: LdapInfo;
}

export interface VersionResponse {
  version: string;
}

export interface UpdateInfo {
  version: string;
  release_date: string;
  release_notes_url: string;
  update_url: string;
  critical: boolean;
  notes: string;
}

export type PublicKeyCredentialJSON = ReturnType<PublicKeyCredential['toJSON']>;

export interface WebauthnRegisterStartResponse {
  publicKey: PublicKeyCredentialCreationOptionsJSON;
}

export interface WebauthnRegisterFinishRequest {
  name: string;
  rpkc: PublicKeyCredentialJSON;
}

export interface WebauthnLoginStartResponse {
  publicKey: PublicKeyCredentialRequestOptionsJSON;
}

export interface StartEnrollmentRequest {
  username: string;
  send_enrollment_notification: boolean;
  email?: string;
}

export interface StartEnrollmentResponse {
  enrollment_url: string;
  enrollment_token: string;
}

export interface BulkStartEnrollmentRequest {
  users: number[];
  send_enrollment_notification: boolean;
}

export interface BulkStartEnrollmentResponse {
  started: number;
  skipped: number;
}

export interface BulkStoreEnrollmentTokenLdapResponse {
  stored: number;
  skipped: number;
  failed: number;
}

export interface AddDeviceRequest {
  username: string;
  name: string;
  wireguard_pubkey: string;
}

export interface AddDeviceResponseConfig {
  network_id: number;
  network_name: string;
  config: string;
  mfa_enabled: boolean;
  /** @deprecated Legacy derived mode; absent when the location's flows have no legacy
   * equivalent, which includes locations with no flows. Use `mfa_enabled` instead. */
  location_mfa_mode?: LocationMfaModeValue;
  posture_check_required: boolean;
}

export interface AddDeviceResponse {
  device: Omit<Device, 'networks'>;
  configs: AddDeviceResponseConfig[];
}

export const AuthKeyType = {
  SSH: 'ssh',
  GPG: 'gpg',
} as const;

export type AuthKeyTypeValue = (typeof AuthKeyType)[keyof typeof AuthKeyType];

export interface AddAuthKeyRequest {
  username: string;
  name: string;
  key: string;
  key_type: string;
}

export interface RenameAuthKeyRequest {
  id: number;
  username: string;
  name: string;
}

export interface DeleteAuthKeyRequest {
  username: string;
  id: number;
}

export interface AuthKey {
  id: number;
  user_id: number;
  key: string;
  key_type: AuthKeyTypeValue;
  // name is null when key was made by provisioning an yubikey
  name: string | null;
  yubikey_id: number | null;
  yubikey_name: string | null;
  yubikey_serial: string | null;
}

export interface AddApiTokenRequest {
  username: string;
  name: string;
}

export interface AddApiTokenResponse {
  token: string;
}

export interface ApiToken {
  id: number;
  name: string;
  created_at: string;
}

export interface RenameApiTokenRequest {
  id: number;
  name: string;
  username: string;
}

export interface DeleteApiTokenRequest {
  id: number;
  username: string;
}

export interface AddUserRequest {
  username: string;
  email: string;
  last_name: string;
  first_name: string;
  password?: string;
  phone?: string;
}

export interface ChangeAccountActiveRequest {
  username: string;
  active: boolean;
}

export interface OpenIdClient {
  id: string;
  name: string;
  client_id: string;
  client_secret: string;
  redirect_uri: string[];
  scope: OpenIdClientScopeValue[];
  enabled: boolean;
}

export type AddOpenIdClient = Omit<OpenIdClient, 'id' | 'client_id' | 'client_secret'>;

export interface EditOpenIdClientActiveStateRequest {
  client_id: string;
  enabled: boolean;
}

export const OpenIdClientScope = {
  OpenId: 'openid',
  Groups: 'groups',
  Email: 'email',
  Profile: 'profile',
  Phone: 'phone',
} as const;

export type OpenIdClientScopeValue =
  (typeof OpenIdClientScope)[keyof typeof OpenIdClientScope];

export interface Webhook {
  id: number;
  url: string;
  description: string;
  token: string;
  enabled: boolean;
  on_user_created: boolean;
  on_user_deleted: boolean;
  on_user_modified: boolean;
  on_hwkey_provision: boolean;
}

export type AddWebhookRequest = Omit<Webhook, 'id'>;

export interface ChangeWebhookStateRequest {
  id: number;
  enabled: boolean;
}

export interface NetworkDevice {
  id: number;
  name: string;
  assigned_ips: string[];
  description?: string;
  added_by: string;
  added_date: string;
  configured: boolean;
  // when configured is false this will be empty
  wireguard_pubkey?: string;
  preshared_key_set: boolean;
  location: {
    id: number;
    name: string;
  };
  split_ips: [
    {
      network_part: string;
      modifiable_part: string;
      network_prefix: string;
    },
  ];
}

export const LocationMfaMode = {
  Disabled: 'disabled',
  Internal: 'internal',
  External: 'external',
} as const;

export type LocationMfaModeValue = (typeof LocationMfaMode)[keyof typeof LocationMfaMode];

export type DeviceConfigResponse = {
  address: string;
  allowed_ips: string[];
  config: string;
  endpoint: string;
  keepalive_interval: number;
  network_id: number;
  network_name: string;
  pubkey: string;
  mfa_enabled: boolean;
  /** @deprecated Legacy derived mode; absent when the location's flows have no legacy
   * equivalent, which includes locations with no flows. Use `mfa_enabled` instead. */
  location_mfa_mode?: LocationMfaModeValue;
};

export type AddNetworkDeviceResponse = {
  config: DeviceConfigResponse;
  device: NetworkDevice;
};

export type EditNetworkDeviceRequest = {
  id: number;
  assigned_ips: string[];
  description?: string;
  name: string;
  // omitted keeps the stored key, null removes it
  preshared_key?: string | null;
};

export interface AddNetworkDeviceRequest {
  name: string;
  location_id: number;
  assigned_ips: string[];
  wireguard_pubkey?: string | null;
  description?: string | null;
  preshared_key?: string | null;
}

export interface NetworkLocation {
  id: number;
  name: string;
  address: string[];
  port: number;
  endpoint: string;
  gateways: GatewayInfo[];
  allowed_ips: string[];
  allow_all_groups: boolean;
  allowed_groups: string[];
  dns: string | null;
  keepalive_interval: number;
  mtu: number;
  fwmark: number;
  client_mtu: number | null;
  peer_disconnect_threshold: number;
  acl_enabled: boolean;
  acl_default_allow: boolean;
  allowed_ips_from_acl: boolean;
  mfa_enabled: boolean;
  /** Minimum license tier required by saved MFA assignments. `null` means disabled MFA or the Free tier. */
  mfa_required_tier: LicenseTierValue | null;
  service_location_mode: LocationServiceModeValue;
  has_devices: boolean;
  posture_checks?: number[];
  group_client_mtus: GroupClientMtu[];
  /** Store connection events reported by this location's Gateways. */
  connection_monitoring: boolean;
}

// Client MTU for members of the listed groups.
export interface GroupClientMtu {
  client_mtu: number;
  group_ids: number[];
}

export interface EditNetworkLocation
  extends Omit<
    NetworkLocation,
    | 'gateways'
    | 'connected_at'
    | 'id'
    | 'connected'
    | 'allowed_ips'
    | 'address'
    | 'has_devices'
    | 'posture_checks'
    | 'mfa_required_tier'
  > {
  allowed_ips: string;
  address: string;
  posture_checks: number[];
  mfa_flows: MfaFlowAssignment[];
}

// Group MTU overrides are configured only after the location exists.
export type AddNetworkLocation = Omit<EditNetworkLocation, 'group_client_mtus'>;

export interface EditNetworkLocationRequest {
  id: number;
  data: EditNetworkLocation;
}

export interface TransferStats {
  collected_at: string;
  download: number;
  upload: number;
}

export interface LocationStats {
  active_users: number;
  active_user_devices: number;
  active_network_devices: number;
  current_active_users: number;
  current_active_user_devices: number;
  current_active_network_devices: number;
  upload: number;
  download: number;
  transfer_series: TransferStats[];
}

export interface LocationStatsRequest {
  id: number;
  // filter param
  from?: number;
}

export type LocationConnectedUsersRequest = LocationStatsRequest & PaginationParams;

export type LocationConnectedNetworkDevicesRequest = LocationStatsRequest &
  PaginationParams;

export interface DeleteGatewayRequest {
  networkId: number | string;
  gatewayId: number | string;
}

export interface DeviceStats {
  connected_at: string;
  id: number;
  name: string;
  public_ip: string;
  wireguard_ips: string[];
  stats: TransferStats[];
}

export interface LocationUserDeviceStats {
  user: User;
  devices: DeviceStats[];
}

export interface LocationDevicesStats {
  user_devices: LocationUserDeviceStats[];
  network_devices: DeviceStats[];
}

export interface LocationConnectedUser {
  user_id: number;
  first_name: string;
  last_name: string;
  full_name: string;
  connected_devices_count: number;
  public_ip: string;
  vpn_ips: string[];
  connected_at: string;
  total_upload: number;
  total_download: number;
  stats: TransferStats[];
}

export interface LocationConnectedNetworkDevice {
  device_id: number;
  device_name: string;
  public_ip: string;
  vpn_ips: string[];
  connected_at: string;
  total_upload: number;
  total_download: number;
  stats: TransferStats[];
}

export interface LocationConnectedUserDevicesRequest {
  locationId: number;
  userId: number;
  from?: number;
}

export interface LocationConnectedUserDevice {
  device_id: number;
  device_name: string;
  public_ip: string;
  vpn_ips: string[];
  connected_at: string;
  total_upload: number;
  total_download: number;
  stats: TransferStats[];
}

export const LocationServiceMode = {
  Disabled: 'disabled',
  Prelogon: 'prelogon',
  Alwayson: 'alwayson',
} as const;

export type LocationServiceModeValue =
  (typeof LocationServiceMode)[keyof typeof LocationServiceMode];

export const ClientTrafficPolicy = {
  None: 'none',
  DisableAllTraffic: 'disable_all_traffic',
  ForceAllTraffic: 'force_all_traffic',
} as const;

export type ClientTrafficPolicyValue =
  (typeof ClientTrafficPolicy)[keyof typeof ClientTrafficPolicy];

export interface GroupClientTrafficPolicies {
  none: number[];
  disable_all_traffic: number[];
  force_all_traffic: number[];
}

export interface SettingsEnterprise {
  admin_device_management: boolean;
  client_traffic_policy: ClientTrafficPolicyValue;
  only_client_activation: boolean;
  display_download_step: boolean;
  display_password_reset: boolean;
  disable_tunnels: boolean;
  group_client_traffic_policies: GroupClientTrafficPolicies;
}

export type ApiDevicePostureOsRule =
  | {
      os_type: 'windows';
      min_os_version: number | null;
      disk_encryption_required: boolean | null;
      antivirus_required: boolean | null;
      ad_domain_joined_required: boolean | null;
      windows_security_update_max_age: number | null;
    }
  | {
      os_type: 'macos';
      min_os_version: number | null;
      disk_encryption_required: boolean | null;
      device_integrity_required: boolean | null;
    }
  | {
      os_type: 'linux';
      min_kernel_version: number | null;
      disk_encryption_required: boolean | null;
    }
  | {
      os_type: 'ios';
      min_os_version: number | null;
    }
  | {
      os_type: 'android';
      min_os_version: number | null;
      device_integrity_required: boolean | null;
      android_security_patch_level_max_age: number | null;
    };

export type EditDevicePostureOsRule = ApiDevicePostureOsRule;

export interface ApiDevicePosture {
  id: number;
  name: string;
  description: string | null;
  min_desktop_client_version: string | null;
  min_mobile_client_version: string | null;
  allow_prerelease_client: boolean;
  desktop_attestation: boolean;
  desktop_verification: boolean;
  mobile_attestation: boolean;
  mobile_verification: boolean;
  os_rules: ApiDevicePostureOsRule[];
  locations: number[];
}

export interface EditDevicePostureRequest {
  name: string;
  description: string | null;
  min_desktop_client_version: string | null;
  min_mobile_client_version: string | null;
  allow_prerelease_client: boolean;
  desktop_attestation: boolean;
  desktop_verification: boolean;
  mobile_attestation: boolean;
  mobile_verification: boolean;
  os_rules: EditDevicePostureOsRule[];
}

export interface DevicePostureOsVersionCatalog {
  windows: number[];
  macos: number[];
  ios: number[];
  android: number[];
}

export interface DeviceAttestationCounts {
  devices: number;
  attested_devices: number;
  verified_devices: number;
}

export interface DeviceAttestationStats {
  desktop: DeviceAttestationCounts;
  mobile: DeviceAttestationCounts;
}

export interface DevicePostureVersionMetadata {
  os_versions: DevicePostureOsVersionCatalog;
  linux_kernel_versions: number[];
  desktop_client_versions: string[];
  mobile_client_versions: string[];
}

export type InitialSetupStepValue =
  | 'welcome'
  | 'admin_user'
  | 'general_configuration'
  | 'ca'
  | 'ca_summary'
  | 'edge_component'
  | 'internal_url_settings'
  | 'internal_url_ssl_config'
  | 'external_url_settings'
  | 'external_url_ssl_config'
  | 'confirmation'
  | 'finished';

export type AutoAdoptionAdoptionStepValue =
  | 'welcome'
  | 'admin_user'
  | 'url_settings'
  | 'internal_url_settings'
  | 'internal_url_ssl_config'
  | 'external_url_settings'
  | 'external_url_ssl_config'
  | 'vpn_settings'
  | 'mfa_settings'
  | 'summary'
  | 'finished';

export interface SettingsEssentials {
  instance_name: string;
  main_logo_url: string;
  nav_logo_url: string;
  wireguard_enabled: boolean;
  webhooks_enabled: boolean;
  openid_enabled: boolean;
}

export const ActiveWizard = {
  None: 'none',
  Initial: 'initial',
  AutoAdoption: 'auto_adoption',
  Migration: 'migration',
} as const;

export type ActiveWizardValue = (typeof ActiveWizard)[keyof typeof ActiveWizard];

export interface InitialSetupState {
  step: InitialSetupStepValue;
}

export interface AutoAdoptionWizardState {
  step: AutoAdoptionAdoptionStepValue;
  adoption_result: Record<SetupAutoAdoptionComponentValue, AutoAdoptionComponentResult>;
}

export interface WizardState {
  active_wizard: ActiveWizardValue;
  completed: boolean;
  initial_setup_state: InitialSetupState | null;
  auto_adoption_state: AutoAdoptionWizardState | null;
  migration_wizard_state: unknown;
}

export type SetupAutoAdoptionComponentValue = 'edge' | 'gateway';

export interface AutoAdoptionComponentResult {
  success: boolean;
  logs: string[];
  updated_at: string;
}

export interface SetupAutoAdoptionResponse {
  step: AutoAdoptionAdoptionStepValue;
  adoption_result: Record<SetupAutoAdoptionComponentValue, AutoAdoptionComponentResult>;
}

export interface SetupAutoAdoptionLogsItem {
  component: SetupAutoAdoptionComponentValue;
  endpoint: string;
  logs: string[];
}

export interface SetupAutoAdoptionLogsResponse {
  items: SetupAutoAdoptionLogsItem[];
}

export const SmtpEncryption = {
  None: 'None',
  StartTls: 'StartTls',
  ImplicitTls: 'ImplicitTls',
} as const;

export type SmtpEncryptionValue = (typeof SmtpEncryption)[keyof typeof SmtpEncryption];

export const SmtpAuthentication = {
  None: 'None',
  Login: 'Login',
  XOAuth2: 'XOAuth2',
} as const;

export type SmtpAuthenticationValue =
  (typeof SmtpAuthentication)[keyof typeof SmtpAuthentication];

export type SecretValue = string | null;

export interface SettingsSMTP {
  smtp_encryption: SmtpEncryptionValue;
  smtp_server: string | null;
  smtp_port: number | null;
  smtp_user: string | null;
  smtp_password?: SecretValue;
  smtp_password_set?: boolean;
  smtp_sender: string | null;
  smtp_authentication: SmtpAuthenticationValue;
  smtp_oauth_issuer_url: string | null;
  smtp_oauth_client_id: string | null;
  smtp_oauth_client_secret?: SecretValue;
  smtp_oauth_client_secret_set?: boolean;
  smtp_oauth_refresh_token?: SecretValue;
  smtp_oauth_refresh_token_set?: boolean;
  smtp_oauth_tenant_id: string | null;
  smtp_tls_verify_cert: boolean;
}

export interface SettingsEnrollment {
  enrollment_vpn_step_optional: boolean;
  enrollment_welcome_message: string;
  enrollment_welcome_email: string;
  enrollment_welcome_email_subject: string;
  enrollment_use_welcome_message_as_email: boolean;
  enrollment_send_welcome_email: boolean;
  enrollment_display_welcome_message: boolean;
}

export interface SettingsModules {
  openid_enabled: boolean;
  wireguard_enabled: boolean;
  webhooks_enabled: boolean;
}

export interface SettingsBranding {
  instance_name: string;
  main_logo_url: string;
  nav_logo_url: string;
}

export interface SettingsLDAP {
  ldap_bind_password?: SecretValue;
  ldap_bind_password_set?: boolean;
  ldap_bind_username: string | null;
  ldap_url: string | null;
  ldap_group_member_attr: string;
  ldap_group_obj_class: string;
  ldap_group_search_base: string;
  ldap_groupname_attr: string;
  ldap_member_attr: string;
  ldap_user_obj_class: string;
  ldap_user_auxiliary_obj_classes: string[];
  ldap_user_search_base: string;
  ldap_username_attr: string;
  ldap_enabled: boolean;
  ldap_sync_enabled: boolean;
  ldap_is_authoritative: boolean;
  ldap_use_starttls: boolean;
  ldap_tls_verify_cert: boolean;
  ldap_sync_interval: number;
  ldap_uses_ad: boolean;
  ldap_sync_account_status: boolean;
  ldap_user_rdn_attr: string | null;
  ldap_sync_groups: string[];
  ldap_remote_enrollment_enabled: boolean;
  ldap_remote_enrollment_send_invite: boolean;
  ldap_enrollment_token_attr: string | null;
  ldap_disable_password_management: boolean;
}

export type LdapDryRunAction = 'add' | 'remove';

export interface LdapDryRunUser {
  username: string;
  email: string;
  first_name: string;
  last_name: string;
  action: LdapDryRunAction;
}

export interface LdapDryRunResult {
  defguard: LdapDryRunUser[];
  ldap: LdapDryRunUser[];
}

export interface SettingsOpenID {
  openid_create_account: boolean;
}

export interface SettingsLicense {
  license: string | null;
}

export interface SettingsGatewayNotifications {
  gateway_disconnect_notifications_enabled: boolean;
  gateway_disconnect_notifications_inactivity_threshold: number;
  gateway_disconnect_notifications_reconnect_notification_enabled: boolean;
}

export interface SettingsTimeoutsAndMaintenance {
  enable_stats_purge: boolean;
  stats_purge_frequency_hours: number;
  stats_purge_threshold_days: number;
  enable_connection_event_purge: boolean;
  connection_event_purge_frequency_hours: number;
  connection_event_purge_threshold_days: number;
  enrollment_token_timeout_hours: number;
  password_reset_token_timeout_hours: number;
  enrollment_session_timeout_minutes: number;
  password_reset_session_timeout_minutes: number;
}

export interface SettingsGeneral {
  defguard_url: string;
  default_admin_group_name: string;
  authentication_period_days: number;
  mfa_code_timeout_seconds: number;
  public_proxy_url: string;
}

export type Settings = SettingsBranding &
  SettingsGatewayNotifications &
  SettingsEnterprise &
  SettingsLDAP &
  SettingsLicense &
  SettingsModules &
  SettingsOpenID &
  SettingsEnrollment &
  SettingsSMTP &
  SettingsTimeoutsAndMaintenance &
  SettingsGeneral;

export interface OpenIdProviderSettings {
  create_account: boolean;
  username_handling: OpenIdProviderUsernameHandlingValue;
}

export const OpenIdProviderKind = {
  Custom: 'Custom',
  Google: 'Google',
  Microsoft: 'Microsoft',
  Okta: 'Okta',
  JumpCloud: 'JumpCloud',
  Zitadel: 'Zitadel',
  Keycloak: 'Keycloak',
} as const;

export type OpenIdProviderKindValue =
  (typeof OpenIdProviderKind)[keyof typeof OpenIdProviderKind];

export const DirectorySyncBehavior = {
  Keep: 'keep',
  Disable: 'disable',
  Delete: 'delete',
} as const;

export type DirectorySyncBehaviorValue =
  (typeof DirectorySyncBehavior)[keyof typeof DirectorySyncBehavior];

export const DirectorySyncTarget = {
  All: 'all',
  Users: 'users',
  Groups: 'groups',
} as const;

export type DirectorySyncTargetValue =
  (typeof DirectorySyncTarget)[keyof typeof DirectorySyncTarget];

export const OpenIdProviderUsernameHandling = {
  RemoveForbidden: 'RemoveForbidden',
  ReplaceForbidden: 'ReplaceForbidden',
  PruneEmailDomain: 'PruneEmailDomain',
} as const;

export type OpenIdProviderUsernameHandlingValue =
  (typeof OpenIdProviderUsernameHandling)[keyof typeof OpenIdProviderUsernameHandling];

export interface OpenIdProvider {
  id: number;
  name: OpenIdProviderKindValue;
  base_url: string;
  kind: OpenIdProviderKindValue;
  client_id: string;
  client_secret?: SecretValue;
  client_secret_set?: boolean;
  // PEM text. The API never returns these two.
  client_certificate?: string | null;
  client_private_key?: string | null;
  client_certificate_set?: boolean;
  client_certificate_expiry?: string | null;
  display_name: string;
  google_service_account_key?: SecretValue;
  google_service_account_key_set?: boolean;
  google_service_account_email?: string | null;
  admin_email?: string | null;
  directory_sync_enabled: boolean;
  directory_sync_interval: number;
  directory_sync_user_behavior: DirectorySyncBehaviorValue;
  directory_sync_admin_behavior: DirectorySyncBehaviorValue;
  directory_sync_target: DirectorySyncTargetValue;
  okta_private_jwk?: SecretValue;
  okta_private_jwk_set?: boolean;
  okta_dirsync_client_id?: string | null;
  directory_sync_group_match?: string[] | null;
  jumpcloud_api_key?: SecretValue;
  jumpcloud_api_key_set?: boolean;
  prefetch_users: boolean;
  disable_password_management: boolean;
  directory_sync_user_groups?: string[] | null;
}

export interface OpenIdProviders {
  settings: OpenIdProviderSettings;
  provider: OpenIdProvider | null;
}

export type OpenIdProvidersResponse = OpenIdProviders | undefined;

export type AddOpenIdProvider = Omit<
  OpenIdProvider,
  'id' | 'directory_sync_group_match' | 'directory_sync_user_groups'
> &
  OpenIdProviderSettings & {
    directory_sync_group_match?: string | null;
    directory_sync_user_groups?: string | null;
  };

export interface TestDirectorySyncResponse {
  success: boolean;
  message: string | null;
}

export const AclStatus = {
  New: 'New',
  Applied: 'Applied',
  Modified: 'Modified',
  Deleted: 'Deleted',
  Expired: 'Expired',
} as const;

export type AclStatusValue = (typeof AclStatus)[keyof typeof AclStatus];

export const AclAliasStatus = {
  Applied: AclStatus.Applied,
  Modified: AclStatus.Modified,
} as const;

export type AclAliasStatusValue = (typeof AclAliasStatus)[keyof typeof AclAliasStatus];

export const AclDeploymentState = {
  Applied: AclStatus.Applied,
  Modified: AclStatus.Modified,
} as const;

export type AclDeploymentStateValue =
  (typeof AclDeploymentState)[keyof typeof AclDeploymentState];

export const AclProtocol = {
  TCP: 6,
  UDP: 17,
  ICMP: 1,
} as const;

export const aclProtocolValues = Object.values(AclProtocol);

export type AclProtocolValue = (typeof AclProtocol)[keyof typeof AclProtocol];

export const AclProtocolName: Record<AclProtocolValue, string> = {
  '1': 'ICMP',
  '6': 'TCP',
  '17': 'UDP',
};

export interface AclCount {
  applied: number;
  pending: number;
}

export interface CountResponse {
  count: number;
}

export const MfaFlowMethod = {
  Totp: 'totp',
  Email: 'email',
  OpenId: 'oidc',
  Biometric: 'biometric',
  MobileApprove: 'mobileapprove',
  Fido2: 'fido2',
} as const;

export type MfaFlowMethodValue = (typeof MfaFlowMethod)[keyof typeof MfaFlowMethod];

export const MfaMethodAvailabilityReason = {
  Available: 'available',
  Licensed: 'licensed',
  EnterpriseLicensed: 'enterprise_licensed',
  SmtpNotConfigured: 'smtp_not_configured',
  OidcProviderMissing: 'oidc_provider_missing',
} as const;

export type MfaMethodAvailabilityReasonValue =
  (typeof MfaMethodAvailabilityReason)[keyof typeof MfaMethodAvailabilityReason];

export interface MfaMethodAvailabilityResponse {
  method: MfaFlowMethodValue;
  available: boolean;
  reason: MfaMethodAvailabilityReasonValue;
}

export interface CreateMfaFlowStep {
  methods: MfaFlowMethodValue[];
}

export interface CreateMfaFlowRequest {
  title: string;
  steps: CreateMfaFlowStep[];
}

export interface UpdateMfaFlowStep {
  id?: number;
  methods: MfaFlowMethodValue[];
}

export interface UpdateMfaFlowRequest {
  title: string;
  steps: UpdateMfaFlowStep[];
}

export interface MfaFlowStep {
  id: number;
  position: number;
  methods: MfaFlowMethodValue[];
}

/** MFA step methods used in summaries and tooltips. */
export type MfaFlowStepMethods = Pick<MfaFlowStep, 'methods'>;

export interface MfaFlowAssignment {
  flow_id: number;
  is_default: boolean;
  group_ids: number[];
}

export interface LocationMfaFlowGroup {
  id: number;
  name: string;
}

export interface LocationMfaFlowResponse {
  id: number;
  title: string;
  steps: MfaFlowStepMethods[];
  is_default: boolean;
  groups: LocationMfaFlowGroup[];
}

export interface MfaFlowDetailResponse {
  id: number;
  title: string;
  steps: MfaFlowStep[];
  created_at: string;
  updated_at: string;
}

export interface MfaFlowLocation {
  id: number;
  name: string;
  is_default: boolean;
  mfa_enabled: boolean;
}

export interface MfaFlowListItemResponse {
  id: number;
  title: string;
  step_count: number;
  steps: MfaFlowStep[];
  created_at: string;
  updated_at: string;
  unavailable_reason: MfaMethodAvailabilityReasonValue | null;
  locations: MfaFlowLocation[];
}

export interface MfaFlowErrorField {
  field: string;
  code: string;
  locations?: string[];
}

export interface MfaFlowErrorResponse {
  error: string;
  fields: MfaFlowErrorField[];
}

export interface AclDestination {
  id: number;
  parent_id: number | null;
  name: string;
  state: AclDeploymentStateValue;
  addresses: string;
  ports: string;
  protocols: AclProtocolValue[];
  rules: number[];
  any_address: boolean;
  any_port: boolean;
  any_protocol: boolean;
}

export type AddAclDestination = Omit<
  AclDestination,
  'id' | 'state' | 'rules' | 'parent_id'
>;

export type EditAclDestination = Omit<AclDestination, 'state' | 'rules' | 'parent_id'>;

export interface AclAlias {
  id: number;
  parent_id: number | null;
  name: string;
  state: AclDeploymentStateValue;
  addresses: string;
  ports: string;
  protocols: AclProtocolValue[];
  rules: number[];
}

export type AddAclAliasRequest = Omit<AclAlias, 'id' | 'state' | 'rules' | 'parent_id'>;

export type EditAclAliasRequest = Omit<AclAlias, 'state' | 'rules' | 'parent_id'>;

export interface AclRule {
  id: number;
  state: AclStatusValue;
  name: string;
  modified_at: string;
  modified_by: string;
  all_locations: boolean;
  allow_all_users: boolean;
  deny_all_users: boolean;
  allow_all_groups: boolean;
  deny_all_groups: boolean;
  allow_all_network_devices: boolean;
  deny_all_network_devices: boolean;
  locations: number[];
  enabled: boolean;
  allowed_users: number[];
  denied_users: number[];
  allowed_groups: number[];
  denied_groups: number[];
  allowed_network_devices: number[];
  denied_network_devices: number[];
  addresses: string;
  ports: string;
  protocols: number[];
  expires: string | null;
  parent_id: number | null;
  any_address: boolean;
  any_port: boolean;
  any_protocol: boolean;
  use_manual_destination_settings: boolean;
  aliases: number[];
  destinations: number[];
}

export type EditAclRuleRequest = Omit<
  AclRule,
  'state' | 'parent_id' | 'modified_at' | 'modified_by'
>;

export type AddAclRuleRequest = Omit<
  AclRule,
  'state' | 'parent_id' | 'id' | 'modified_at' | 'modified_by'
>;

export interface OpenIdAuthInfo {
  url: string;
  button_display_name?: string | null;
  provider_kind: OpenIdProviderKindValue;
}

export interface ActivityLogEvent {
  id: number;
  timestamp: string;
  user_id: number | null;
  username: string;
  location?: string;
  ip: string | null;
  event: ActivityLogEventTypeValue;
  module: ActivityLogModuleValue;
  device: string;
  description?: string;
}

/** Event specific payload, its shape depends on the event type. */
export type ActivityLogEventMetadata = Record<string, unknown>;

export interface ActivityLogEventDetails extends ActivityLogEvent {
  metadata: ActivityLogEventMetadata | null;
}

export const ActivityLogStreamType = {
  VectorHttp: 'vector_http',
  LogstashHttp: 'logstash_http',
} as const;

export type ActivityLogStreamTypeValue =
  (typeof ActivityLogStreamType)[keyof typeof ActivityLogStreamType];

export interface ActivityLogStream {
  id: number;
  name: string;
  stream_type: ActivityLogStreamTypeValue;
  config: ActivityLogStreamConfig;
  password_set: boolean;
}
export interface CreateActivityLogStreamRequest {
  name: string;
  stream_type: ActivityLogStreamTypeValue;
  stream_config: ActivityLogStreamConfig;
}

export interface ActivityLogStreamConfig {
  url: string;
  username: string | null;
  password?: SecretValue;
  cert: string | null;
}

export type ActivityLogSortKey =
  | 'timestamp'
  | 'username'
  | 'location'
  | 'ip'
  | 'event'
  | 'module'
  | 'device';

export type UserSortKey = 'username' | 'name' | 'email';

export interface Edge {
  id: number;
  name: string;
  address: string | null;
  port: number | null;
  version: string | null;
  connected_at: string | null;
  disconnected_at: string | null;
  enabled: boolean;
  modified_at: string;
  modified_by: string;
}

export interface EdgeInfo extends Edge {}

export interface Gateway {
  id: number;
  location_id: number;
  name: string;
  address: string | null;
  port: number | null;
  version: string | null;
  connected_at: string | null;
  disconnected_at: string | null;
  enabled: boolean;
  modified_at: string;
  modified_by: string;
}

export interface GatewayInfo extends Gateway {
  connected: boolean;
  location_name: string;
}

export interface PaginationParams {
  page?: number;
  per_page?: number;
}

export interface DevicePostureListFilters extends PaginationParams {
  windows?: string[];
  macos?: string[];
  linux?: string[];
  ios?: string[];
  android?: string[];
  defguard_desktop?: string[];
  defguard_mobile?: string[];
  defguard?: string[];
}

export interface PaginationMeta {
  current_page: number;
  page_size: number;
  total_items: number;
  total_pages: number;
  next_page: number | null;
}

export type PaginatedResponse<T> = {
  data: T[];
  pagination: PaginationMeta;
};

export type RequestSortParams<T> = {
  sort_by?: keyof T;
  sort_order?: SortDirectionValue;
};

export const SortDirection = {
  ASC: 'asc',
  DESC: 'desc',
} as const;

export type SortDirectionValue = (typeof SortDirection)[keyof typeof SortDirection];

export interface ActivityLogFilters {
  from: string;
  until: string;
  username: string[];
  location: string[];
  event: ActivityLogEventTypeValue[];
  module: ActivityLogModuleValue[];
  search: string;
}

export type ActivityLogRequestParams = Partial<ActivityLogFilters> & {
  sort_by?: ActivityLogSortKey;
  sort_order?: SortDirectionValue;
} & PaginationParams;

export const DeviceState = {
  Enabled: 'enabled',
  Blocked: 'blocked',
} as const;

export type DeviceStateValue = (typeof DeviceState)[keyof typeof DeviceState];

export const DeviceVerification = {
  Verified: 'verified',
  Unverified: 'unverified',
  Pending: 'pending',
} as const;

export type DeviceVerificationValue =
  (typeof DeviceVerification)[keyof typeof DeviceVerification];

export const DeviceAttestationStatus = {
  NotAttested: 'not_attested',
  Attested: 'attested',
  Unrecognized: 'unrecognized',
  AttestedManually: 'attested_manually',
  AttestationFailed: 'attestation_failed',
} as const;

export type DeviceAttestationStatusValue =
  (typeof DeviceAttestationStatus)[keyof typeof DeviceAttestationStatus];

export interface DeviceVerificationSession {
  session_id: number;
  device_id: number;
  code: string;
  code_expires_in: number;
  code_period: number;
  created_at: string;
  expires_at: string;
}

export interface DeviceOverview {
  id: number;
  name: string;
  state: DeviceStateValue;
  verification: DeviceVerificationValue | null;
  attestation_status: DeviceAttestationStatusValue | null;
  user_id: number;
  username: string;
  os_type: PolicyOsVariant | null;
  os_version: string | null;
  os_edition: string | null;
  client_version: string | null;
  connected: boolean;
  last_connected_at: string | null;
  last_connected_ip: string | null;
  last_connected_location: string | null;
  config_available: boolean;
}

export const DevicePlatform = {
  Desktop: 'desktop',
  Mobile: 'mobile',
  Unknown: 'unknown',
} as const;

export type DevicePlatformValue = (typeof DevicePlatform)[keyof typeof DevicePlatform];

export const deviceSystemUnknown = 'unknown';

export type DeviceSystemFilterValue = PolicyOsVariant | typeof deviceSystemUnknown;

export type DeviceOverviewSortKey = 'name' | 'user';

export interface DeviceOverviewListParams extends PaginationParams {
  search?: string;
  sort_by?: DeviceOverviewSortKey;
  sort_order?: SortDirectionValue;
  state?: DeviceStateValue[];
  verification?: DeviceVerificationValue[];
  attestation_status?: DeviceAttestationStatusValue[];
  platform?: DevicePlatformValue[];
  system?: DeviceSystemFilterValue[];
  connected?: boolean;
}

export interface UserListParams extends PaginationParams {
  groups?: string[];
  no_group?: boolean;
  search?: string;
  sort_by?: UserSortKey;
  sort_order?: SortDirectionValue;
}

export const TpmCaKind = {
  Root: 'root',
  Intermediate: 'intermediate',
} as const;

export type TpmCaKindValue = (typeof TpmCaKind)[keyof typeof TpmCaKind];

export const TpmCaSource = {
  TpmCaCertificates: 'tpm-ca-certificates',
  Microsoft: 'microsoft',
  Defguard: 'defguard',
} as const;

export type TpmCaSourceValue = (typeof TpmCaSource)[keyof typeof TpmCaSource];

export interface TpmCaCertificate {
  kind: TpmCaKindValue;
  vendor: string;
  common_name: string;
  organization: string | null;
  subject: string;
  issuer: string;
  serial_number: string;
  self_signed: boolean;
  key_algorithm: string;
  not_before: string;
  not_after: string;
  sha256: string;
  spki_sha256: string;
  sources: TpmCaSourceValue[];
}

export type TpmCaCertificateSortKey = 'name' | 'not_after';

export interface TpmCaCertificatesRequestParams extends PaginationParams {
  search?: string;
  sort_by?: TpmCaCertificateSortKey;
  sort_order?: SortDirectionValue;
}

export interface TpmCaCertificatePem {
  pem: string;
}

export const ConnectionDirection = {
  Inbound: 'inbound',
  Outbound: 'outbound',
} as const;

export type ConnectionDirectionValue =
  (typeof ConnectionDirection)[keyof typeof ConnectionDirection];

export const ConnectionStatus = {
  Allowed: 'allowed',
  Blocked: 'blocked',
} as const;

export type ConnectionStatusValue =
  (typeof ConnectionStatus)[keyof typeof ConnectionStatus];

/** Traffic flow reported by a Gateway. */
export interface ConnectionEvent {
  id: number;
  timestamp: string;
  direction: ConnectionDirectionValue;
  status: ConnectionStatusValue;
  /** IANA protocol number. */
  protocol: number;
  source_ip: string;
  source_port: number | null;
  destination_ip: string;
  destination_port: number | null;
  location_id: number;
  location_name: string;
  gateway_id: number;
  /** Null if the Gateway has been deleted. */
  gateway_name: string | null;
  /** Null if the default policy applied. */
  rule_id: number | null;
  /** Null if no rule matched or the rule has been deleted. */
  rule_name: string | null;
  device_id: number | null;
  device_name: string | null;
  /** Bytes sent by the VPN device. */
  upload_bytes: number;
  /** Bytes received by the VPN device. */
  download_bytes: number;
  /** Number of aggregated packets. */
  count: number;
}

export interface ConnectionEventFilterOption {
  id: number;
  name: string;
  /** Disambiguates options sharing a name: location of a Gateway, owner of a device. */
  context: string | null;
}

export interface ConnectionEventFilterOptions {
  locations: ConnectionEventFilterOption[];
  gateways: ConnectionEventFilterOption[];
  rules: ConnectionEventFilterOption[];
  devices: ConnectionEventFilterOption[];
  users: ConnectionEventFilterOption[];
}

export type ConnectionEventSortKey =
  | 'timestamp'
  | 'upload_bytes'
  | 'download_bytes'
  | 'count';

export type ConnectionEventRequestParams = {
  from?: string;
  until?: string;
  status?: ConnectionStatusValue[];
  direction?: ConnectionDirectionValue[];
  protocol?: number[];
  location?: number[];
  gateway?: number[];
  rule?: number[];
  device?: number[];
  user?: number[];
  /** Addresses, networks and ranges in ACL destination syntax, one comma-separated value. */
  source?: string[];
  destination?: string[];
  /** Ports and port ranges in ACL port syntax, one comma-separated value. */
  port?: string[];
  search?: string;
  sort_by?: ConnectionEventSortKey;
  sort_order?: SortDirectionValue;
} & PaginationParams;
