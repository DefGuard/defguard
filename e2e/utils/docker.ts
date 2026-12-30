import { execSync, type ExecSyncOptions } from 'child_process';
import path from 'path';

import { testsConfig } from '../config';

const defguardPath = path.resolve(__dirname, '..', '..');

// Run from the repo root so that no absolute path ends up in a shell command.
const run = (command: string, options: ExecSyncOptions = {}) =>
  execSync(command, { cwd: defguardPath, ...options });

const dockerCompose = 'docker compose -f docker-compose.e2e.yaml';
const dockerComposeAutoAdoption =
  'docker compose -f docker-compose.e2e-auto-adoption.yaml';

// Normal startup takes a few seconds. The limit leaves room for a busy CI host.
const STARTUP_TIMEOUT_MS = 60_000;

const startupError = (compose: string, problem: string) => {
  const logs = run(`${compose} logs --no-color --tail 200 core 2>&1`).toString();
  return new Error(
    `${problem} within ${STARTUP_TIMEOUT_MS / 1000} seconds. Core logs:\n${logs}`,
  );
};

const waitForCoreHealth = (compose: string) => {
  // Require exactly 200 - setup server may return other codes during transition.
  const status = `curl -s -m 5 -o /dev/null -w '%{http_code}' ${testsConfig.CORE_BASE_URL}/health`;
  try {
    run(`until [ "$(${status})" = 200 ]; do sleep 1; done`, {
      timeout: STARTUP_TIMEOUT_MS,
    });
  } catch {
    throw startupError(compose, 'Core did not become healthy');
  }
};

export const dockerWaitForCore = () => waitForCoreHealth(dockerCompose);

export const dockerWaitForCoreAutoAdoption = () =>
  waitForCoreHealth(dockerComposeAutoAdoption);

// Poll until all components in the auto adoption result report success.
export const dockerWaitForAutoAdoption = async (isAdopted: () => Promise<boolean>) => {
  const deadline = Date.now() + STARTUP_TIMEOUT_MS;
  while (!(await isAdopted())) {
    if (Date.now() > deadline) {
      throw startupError(dockerComposeAutoAdoption, 'Auto adoption did not succeed');
    }
    await new Promise((resolve) => setTimeout(resolve, 2000));
  }
};

// Run a SQL statement in the postgres maintenance database.
const psql = (sql: string) =>
  run(`${dockerCompose} exec db psql -U defguard -d postgres -c "${sql}"`);

// Start Defguard stack with docker compose.
export const dockerUp = () => {
  run(`${dockerCompose} up --wait`);
  // Wait for DB to be ready and let Core apply migrations before proceeding.
  run(`${dockerCompose} exec db sh -c 'until pg_isready; do sleep 1; done; sleep 3'`);
};

// Snapshot the current defguard database as a PostgreSQL template so it can
// be cloned instantly on each test reset. Core is briefly stopped to prevent
// active connections from blocking the template creation.
export const dockerCreateSnapshot = () => {
  run(`${dockerCompose} kill core`);
  psql(
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'defguard'",
  );
  psql('DROP DATABASE IF EXISTS defguard_template');
  psql('CREATE DATABASE defguard_template TEMPLATE defguard OWNER defguard');
  run(`${dockerCompose} start core`);
  dockerWaitForCore();
};

export const dockerCheckContainers = (): boolean => {
  const containers = run(`${dockerCompose} ps -q`).toString().trim();
  return Boolean(containers.length);
};

export const dockerCheckTemplateExists = (): boolean => {
  try {
    const out = run(
      `${dockerCompose} exec db psql -U defguard -d postgres -tAc ` +
        `"SELECT 1 FROM pg_database WHERE datname = 'defguard_template'"`,
    )
      .toString()
      .trim();
    return out === '1';
  } catch {
    return false;
  }
};

export const dockerRestart = () => {
  if (!dockerCheckContainers()) {
    dockerUp();
  } else {
    run(`${dockerCompose} kill core`);
    psql(
      "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'defguard'",
    );
    psql('DROP DATABASE defguard');
    psql('CREATE DATABASE defguard TEMPLATE defguard_template OWNER defguard');
    run(`${dockerCompose} start core`);
    dockerWaitForCore();
  }
};

const psqlAutoAdoption = (sql: string) =>
  run(`${dockerComposeAutoAdoption} exec db psql -U defguard -d postgres -c "${sql}"`);

export const dockerUpAutoAdoption = () => {
  run(`${dockerComposeAutoAdoption} up --wait`);
  run(
    `${dockerComposeAutoAdoption} exec db sh -c 'until pg_isready; do sleep 1; done; sleep 3'`,
  );
};

export const dockerCheckContainersAutoAdoption = (): boolean => {
  const containers = run(`${dockerComposeAutoAdoption} ps -q`).toString().trim();
  return Boolean(containers.length);
};

export const dockerCreateSnapshotAutoAdoption = () => {
  run(`${dockerComposeAutoAdoption} kill core`);
  psqlAutoAdoption(
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'defguard'",
  );
  psqlAutoAdoption('DROP DATABASE IF EXISTS defguard_template');
  psqlAutoAdoption('CREATE DATABASE defguard_template TEMPLATE defguard OWNER defguard');
  run(`${dockerComposeAutoAdoption} start core`);
  dockerWaitForCoreAutoAdoption();
};

export const dockerRestartAutoAdoption = () => {
  if (!dockerCheckContainersAutoAdoption()) {
    dockerUpAutoAdoption();
  } else {
    run(`${dockerComposeAutoAdoption} kill core`);
    psqlAutoAdoption(
      "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'defguard'",
    );
    psqlAutoAdoption('DROP DATABASE defguard');
    psqlAutoAdoption(
      'CREATE DATABASE defguard TEMPLATE defguard_template OWNER defguard',
    );
    run(`${dockerComposeAutoAdoption} start core`);
    dockerWaitForCoreAutoAdoption();
  }
};

// Recreate the gateway container to clear its ephemeral TLS state.
export const dockerRestartGateway = () => {
  run(`${dockerCompose} rm -sf gateway && ${dockerCompose} up -d gateway`);
  run(`sleep 3`);
};

// UPDATE rather than DELETE: Wizard::init() calls fetch_one on the singleton row,
// which panics on an empty table. Resetting to active_wizard='none' + completed=false
// lets the wizard detect the existing admin user and activate migration mode normally.
export const dockerCreateMigrationState = () => {
  run(`${dockerCompose} kill core`);
  psql(
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'defguard'",
  );
  run(
    `${dockerCompose} exec db psql -U defguard -d defguard -c ` +
      `"UPDATE wizard SET active_wizard = 'none', completed = false WHERE is_singleton"`,
  );
};
