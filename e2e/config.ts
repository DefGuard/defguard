import { User } from './types';
import { loadEnv } from './utils/loadEnv';
import { mergeObjects } from './utils/utils';

// The Playwright configs import this module before they call loadEnv, and the
// values below are read once at import time.
loadEnv();

type TestsConfig = {
  BASE_URL: string;
  CORE_BASE_URL: string;
  ENROLLMENT_URL: string;
  MAILPIT_URL: string;
  TEST_TIMEOUT: number;
};

// Host ports published by docker-compose.e2e.yaml. CI picks free ones per job.
const corePort = process.env.E2E_CORE_PORT ?? '8000';
const edgePort = process.env.E2E_EDGE_PORT ?? '8080';
const mailpitPort = process.env.E2E_MAILPIT_PORT ?? '8025';

const defaultConfig: TestsConfig = {
  BASE_URL: `http://localhost:${corePort}`,
  CORE_BASE_URL: `http://localhost:${corePort}/api/v1`,
  ENROLLMENT_URL: `http://localhost:${edgePort}`,
  MAILPIT_URL: `http://localhost:${mailpitPort}`,
  TEST_TIMEOUT: 60,
};

const envConfig: Partial<TestsConfig> = {
  BASE_URL: process.env.BASE_URL,
  CORE_BASE_URL: process.env.CORE_BASE_URL,
  ENROLLMENT_URL: process.env.ENROLLMENT_URL,
  MAILPIT_URL: process.env.MAILPIT_URL,
  TEST_TIMEOUT: process.env.TEST_TIMEOUT
    ? Number.parseInt(process.env.TEST_TIMEOUT)
    : undefined,
};

export const testsConfig: TestsConfig = mergeObjects(envConfig, defaultConfig);

export const routes = {
  base: testsConfig.BASE_URL,
  me: '/me',
  profile: '/user/',
  tab: {
    details: '?tab=details',
    devices: '?tab=devices',
    authentication_keys: '?tab=auth-keys',
    api_tokens: '?tab=api-tokens',
  },
  firewall: {
    rules: '/acl/rules',
    aliases: '/acl/aliases',
    destinations: '/acl/destinations',
    addRule: '/acl/add-rule',
    editRule: '/acl/edit-rule',
    addAlias: '/acl/add-alias',
    addDestination: '/acl/add-destination',
  },
  locations: '/locations',
  postureChecks: '/acl/posture-checks',
  vpnOverview: '/vpn-overview',
  edges: '/edges',
  mfa: {
    list: '/mfa',
    addFlow: '/mfa/add-flow',
    editFlow: (id: number | string) => `/mfa-flow/${id}/edit`,
  },
  enrollment: '/enrollment',
  activity: '/activity',
  devices: '/devices',
  network_devices: '/network-devices',
  openid_apps: '/openid',
  webhooks: '/webhooks',
  identity: {
    users: '/users',
    groups: '/groups',
  },
  consent: '/consent',
  addDevice: '/add-device',
  auth: {
    login: '/auth/login',
    totp: '/auth/mfa/totp',
    recovery: '/auth/mfa/recovery',
    email: '/auth/mfa/email',
  },
  settings: {
    base: '/settings',
    smtp: '/settings/smtp',
    instance: '/settings/instance',
    client: '/settings/client',
    gatewayNotifications: '/settings/gateway-notifications',
    ldap: '/settings/ldap',
    ca: '/settings/ca',
    certificates: '/settings?tab=certs',
    activityStreaming: '/settings?tab=activity',
    license: '/settings?tab=license',
    openid: '/settings/openid',
    tab: {
      openid: '/settings/openid',
    },
  },
  admin: {
    wizard: '/admin/wizard',
    users: '/admin/users',
    openid: '/admin/openid',
    overview: '/admin/overview',
    settings: '/admin/settings',
    devices: '/admin/devices',
  },
  authorize: '/api/v1/oauth/authorize',
};

export const defaultUserAdmin: User = {
  username: 'admin',
  password: 'DefaultPass123@',
  firstName: 'Administrator',
  lastName: 'Defguard',
  mail: 'admin@defguard.com',
  phone: '',
};

export const testUserTemplate = {
  firstName: 'test first name',
  lastName: 'test last name',
  password: 'defguarD123!',
  mail: 'test@test.com',
  phone: '123456789',
};

export const dbCred = {
  username: 'defguard',
  password: 'defguard',
  database: 'defguard',
  port: process.env.E2E_DB_PORT ? Number.parseInt(process.env.E2E_DB_PORT) : 5432,
  host: 'localhost',
};
