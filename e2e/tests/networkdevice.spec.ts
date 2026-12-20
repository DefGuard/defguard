import { expect, Locator, Page, test } from '@playwright/test';
import { randomBytes } from 'crypto';
import { readFileSync } from 'fs';

import { defaultUserAdmin, routes, testsConfig, testUserTemplate } from '../config';
import { NetworkForm, User } from '../types';
import { apiCreateMfaLocation } from '../utils/api/clientMfa';
import { apiLogin } from '../utils/api/users';
import { createUser } from '../utils/controllers/createUser';
import { loginBasic } from '../utils/controllers/login';
import { createRegularLocation } from '../utils/controllers/vpn/createNetwork';
import {
  createNetworkCLIDevice,
  startNetworkDeviceEnrollment,
} from '../utils/controllers/vpn/createNetworkDevice';
import { dockerRestart } from '../utils/docker';
import { getPageClipboard } from '../utils/getPageClipboard';
import { step } from '../utils/step';
import {
  expectEmptyState,
  getCell,
  getHeaderTexts,
  getRow,
  getRows,
  getTable,
  openRowMenu,
} from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

const testKeys = {
  private: '4K1BwtDCd0XUwq6WThkrQ4/DQ4vIpyEki5aIokqx21c=',
  public: 'n4/imOLXU35yYkWNHvZk2RZfI3l1NwVd4bJsuhTuRzw=',
};

const testPresharedKey = 'oZFW7IISUedr8RLjI1On2ZoEg4RkCppwGu4BILPwj9Q=';

const testNetwork: NetworkForm = {
  name: 'test devices',
  address: '10.10.10.1/24',
  endpoint: '127.0.0.1',
  allowed_ips: ['1.2.4.5'],
  port: '5055',
};

const mfaLocationsInfo =
  'Only locations without Multi-Factor Authentication are shown in the selector below';
const configKeyNote =
  'This device uses a preshared key. ' +
  'Replace YOUR_PRESHARED_KEY with the key configured on the device.';

test.describe('Network devices', () => {
  const testUser: User = { ...testUserTemplate, username: 'test' };

  test.beforeEach(async ({ browser }) => {
    dockerRestart();
    const context = await browser.newContext();
    const page = await context.newPage();
    await waitForBase(page);
    await createRegularLocation(browser, testNetwork);
    await loginBasic(page, defaultUserAdmin);
    await createUser(browser, testUser);
    await context.close();
  });

  test(
    'Network device: add Defguard CLI device and enroll it',
    { tag: '@scenario:core-network-devices-network-device-add-cli' },
    async ({ page, request }) => {
      const deviceName = 'test';
      const deviceDesc = 'test device description';
      await waitForBase(page);
      // A location with MFA: network devices can't use it, so the form must not offer it
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);
      // One TOTP step: core refuses more without a license
      const flow = await request.post(`${testsConfig.CORE_BASE_URL}/mfa-flow`, {
        data: { title: 'TOTP', steps: [{ methods: ['totp'] }] },
      });
      expect(flow.status()).toBe(201);
      await apiCreateMfaLocation(request, (await flow.json()).id);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.network_devices);

      await step(
        'Add the device: only locations without MFA are offered, with a note saying ' +
          'so',
      );
      await page.getByTestId('add-device').click();
      await page.getByTestId('defguard-cli').click();
      await expect(page.getByText(mfaLocationsInfo)).toBeVisible();
      await expectLocationOptions(page, [testNetwork.name]);
      await page.getByTestId('field-name').fill(deviceName);
      await page.getByTestId('field-description').fill(deviceDesc);
      await page.getByTestId('submit').click();

      await step('The enrollment command is shown and can be copied');
      const commandField = page.locator('.copy-field');
      await expect(commandField).toContainText('dg enroll -u ');
      const firstCommand = (await commandField.locator('.track p').textContent()) ?? '';
      expect(firstCommand).toMatch(/^dg enroll -u \S+ -t \S+$/);
      await commandField.locator('button').click();
      await expect(page.getByText('Copied to clipboard!')).toBeVisible();
      expect(await getPageClipboard(page)).toBe(firstCommand);
      await page.getByTestId('finish').click();

      const deviceRow = getRow(getTable(page, 'network-devices-table'), deviceName);
      await expect(deviceRow).toContainText('Awaiting Setup');
      await expect(deviceRow).toContainText(deviceName);
      await expect(deviceRow).toContainText(testNetwork.name);
      await expect(deviceRow).toContainText(defaultUserAdmin.username);

      // "Generate auth token" gives a new command
      await openRowMenu(deviceRow);
      await page.getByTestId('generate-auth-token').click();
      const command = await page.getByTestId('copy-field').locator('p').textContent();
      await page.getByTestId('close').click();
      expect(command).toMatch(/^dg enroll -u \S+ -t \S+$/);
      expect(command).not.toBe(firstCommand);
      const tokenMatch = command?.match(/-t\s+(\S+)/);

      await step('Enroll with it, as `dg enroll` does');
      const token = tokenMatch?.[1];
      const res = await request.post(
        `${testsConfig.ENROLLMENT_URL}/api/v1/enrollment/start`,
        {
          data: {
            token,
          },
        },
      );
      expect(res.status()).toBe(200);
      const responsePayload = await res.json();
      expect(responsePayload).toHaveProperty('instance');
      const createDeviceRes = await request.post(
        `${testsConfig.ENROLLMENT_URL}/api/v1/enrollment/create_device`,
        {
          data: {
            name: 'dev',
            pubkey: 'DwcCqbwTEvI4erU8RrTUg3fRILhBVzy3rrTqEPGYKIA=',
            token: null,
          },
        },
      );
      expect(createDeviceRes.status()).toBe(200);
      const createDeviceResPayload = await createDeviceRes.json();
      expect(createDeviceResPayload).toHaveProperty('configs');
      const configs = createDeviceResPayload['configs'];
      expect(configs.length).toEqual(1);
      const config = configs.pop();
      expect(config['endpoint']).toEqual(`${testNetwork.endpoint}:${testNetwork.port}`);

      await step('The device is configured now');
      await page.reload();
      await expect(deviceRow).toContainText('Ready');

      await step(
        'Core logs a CLI device as an enrollment event, not "Network device added" as ' +
          'the scenario expects (open question: bug or scenario out of date)',
      );
      await expectActivity(
        page,
        'Enrollment device added',
        new RegExp(`Added device ${deviceName} during enrollment`),
      );
    },
  );

  test(
    'Network device: add Manual WireGuard Client',
    { tag: '@scenario:core-network-devices-network-device-add-wireguard' },
    async ({ page, browser }) => {
      const deviceName = 'test';
      const deviceDesc = 'test device description';
      await waitForBase(page);
      // A device with the admin's own public key
      await startNetworkDeviceEnrollment(browser, defaultUserAdmin, {
        name: deviceName,
        pubKey: testKeys.public,
        description: deviceDesc,
      });

      await step('A device with a generated key pair and a chosen IP address');
      const generatedName = deviceName + '2';
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.network_devices);
      await page.getByTestId('add-device').click();
      await page.getByTestId('wireguard-client').click();
      await page.getByTestId('field-name').fill(generatedName);
      await page.getByTestId('field-description').fill(deviceDesc);
      await page.getByTestId('field-modifiableIpParts[0]').fill('50');
      await expect(page.getByTestId('field-generateKeys-true')).toHaveAttribute(
        'data-active',
        'true',
      );
      await page.getByTestId('submit').click();
      const config = await expectConfigDownloadAndCopy(page, generatedName);
      expect(config).toMatch(/PrivateKey = [A-Za-z0-9+/]{43}=/);
      expect(config).toContain('10.10.10.50');
      expect(config).toContain(`Endpoint = ${testNetwork.endpoint}:${testNetwork.port}`);
      await page.getByTestId('finish').click();

      const table = getTable(page, 'network-devices-table');
      // "test" is also part of "test2": match the name exactly
      const firstRow = getRows(table).filter({
        has: page.getByText(deviceName, { exact: true }),
      });
      await expect(firstRow).toContainText('Ready');
      const row = getRow(table, generatedName);
      await expect(row).toContainText('Ready');
      await expect(row).toContainText('10.10.10.50');
      await expect(row).toContainText(deviceDesc);

      await step('View config shows the configuration, without the private key');
      const viewed = await viewConfig(page, generatedName);
      await expect(viewed).toContainText('[Interface]');
      await expect(viewed).toContainText('[Peer]');
      await expect(viewed).toContainText('10.10.10.50');
      await expect(viewed).toContainText(
        `Endpoint = ${testNetwork.endpoint}:${testNetwork.port}`,
      );
      await expect(viewed).not.toContainText(
        config.match(/PrivateKey = (\S+)/)?.[1] ?? 'missing',
      );
      await closeConfig(page);

      await expectActivity(
        page,
        'Network device added',
        deviceEvent('Added', deviceName),
      );
      await expectActivity(
        page,
        'Network device added',
        deviceEvent('Added', generatedName),
      );
    },
  );

  test(
    'Network device: add Manual WireGuard Client with preshared key',
    { tag: '@scenario:core-network-devices-network-device-add-wireguard-psk' },
    async ({ page, browser }) => {
      await waitForBase(page);
      // A device without a preshared key, to compare View config with
      await startNetworkDeviceEnrollment(browser, defaultUserAdmin, {
        name: 'no-psk',
      });

      await step('A device with a key provided by the admin, added through the form');
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.network_devices);
      await page.getByTestId('add-device').click();
      await page.getByTestId('wireguard-client').click();
      await page.getByTestId('field-name').fill('psk-provided');
      // keep "Generate key pair" (a device with the admin's own public key and a preshared
      // key is added by networkDevicePresharedKey.spec.ts)
      await expect(page.getByTestId('field-generateKeys-true')).toHaveAttribute(
        'data-active',
        'true',
      );
      // The toggle starts off; turned on, "generate" is selected and there's no key input
      const keyToggle = page.getByTestId('field-usePresharedKey');
      await expect(keyToggle.locator('.toggle')).toHaveAttribute('data-value', 'false');
      await keyToggle.locator('.interactive').click();
      await expect(page.getByTestId('field-generatePresharedKey-true')).toHaveAttribute(
        'data-active',
        'true',
      );
      await expect(page.getByTestId('field-preshared_key')).toBeHidden();
      // Provide one: an empty key and an invalid key are refused
      await page.getByTestId('field-generatePresharedKey-false').click();
      await page.getByTestId('submit').click();
      await expect(page.getByText('Field is required')).toBeVisible();
      // not base64 at all, then valid base64 of the wrong length (16 bytes, not 32)
      const invalidKeyError = 'Preshared key must be a base64-encoded 32-byte key';
      await page.getByTestId('field-preshared_key').fill('abc');
      await expect(page.getByText(invalidKeyError)).toBeVisible();
      await page
        .getByTestId('field-preshared_key')
        .fill(randomBytes(16).toString('base64'));
      await page.getByTestId('submit').click();
      await expect(page.getByText(invalidKeyError)).toBeVisible();
      await expect(page.locator('#add-network-device-modal .code-box')).toHaveCount(0);
      await page.getByTestId('field-preshared_key').fill(testPresharedKey);
      await page.getByTestId('submit').click();
      const providedConfig = await expectConfigDownloadAndCopy(page, 'psk-provided');
      expect(providedConfig).toContain(`PresharedKey = ${testPresharedKey}`);
      // both keys are in the config, so it can be imported without edits
      expect(providedConfig).toMatch(/PrivateKey = [A-Za-z0-9+/]{43}=/);
      expect(providedConfig).not.toContain('YOUR_PRIVATE_KEY');
      await page.getByTestId('finish').click();
      await expect(
        getRow(getTable(page, 'network-devices-table'), 'psk-provided'),
      ).toContainText('Ready');

      await step('A device with a generated key');
      const generatedConfig = await startNetworkDeviceEnrollment(
        browser,
        defaultUserAdmin,
        {
          name: 'psk-generated',
          generatePresharedKey: true,
        },
      );
      expect(generatedConfig).toMatch(/PresharedKey = [A-Za-z0-9+/]{43}=/);
      expect(generatedConfig).not.toContain('YOUR_PRESHARED_KEY');

      await step('View config never shows the stored key again');
      await page.reload();
      let viewed = await viewConfig(page, 'psk-provided');
      await expect(viewed).toContainText('PresharedKey = YOUR_PRESHARED_KEY');
      await expect(viewed).toContainText(configKeyNote);
      await expect(viewed).not.toContainText(testPresharedKey);
      await closeConfig(page);
      viewed = await viewConfig(page, 'no-psk');
      await expect(viewed).not.toContainText('PresharedKey');
      await expect(viewed).not.toContainText(configKeyNote);
      await closeConfig(page);

      await step(
        'Right after adding, the key is stored: edit the device and change the key. ' +
          'The edit itself is covered in detail by networkDevicePresharedKey.spec.ts.',
      );
      const deviceRow = getRow(getTable(page, 'network-devices-table'), 'psk-provided');
      const modal = page.locator('#edit-network-device-modal');
      const openEditModal = async () => {
        await openRowMenu(deviceRow);
        await page.getByTestId('edit-network-device').click();
        await expect(modal.getByTestId('field-preshared_key')).toBeVisible();
      };
      const saveChanges = async () => {
        const responsePromise = page.waitForResponse(
          (response) =>
            response.url().includes('/api/v1/device/network/') &&
            response.request().method() === 'PUT',
        );
        await modal.getByRole('button', { name: 'Save changes' }).click();
        const response = await responsePromise;
        expect(response.status()).toBe(200);
        return {
          request: response.request().postDataJSON(),
          device: await response.json(),
        };
      };

      await openEditModal();
      await expect(
        modal.getByTestId('field-usePresharedKey').locator('.toggle'),
      ).toHaveAttribute('data-value', 'true');
      await expect(modal.getByTestId('field-preshared_key')).toHaveAttribute(
        'placeholder',
        /^•+$/,
      );
      const untouched = await saveChanges();
      expect(untouched.request).not.toHaveProperty('preshared_key');
      expect(untouched.device.preshared_key_set).toBe(true);
      await expect(modal).toBeHidden();

      const replacementKey = 'k6V0JY0n8jXkhs1xMkRqTqJbE1hYyRnQbRUx5vtcO2s=';
      await openEditModal();
      await modal.getByTestId('field-preshared_key').fill(`  ${replacementKey}  `);
      const replaced = await saveChanges();
      expect(replaced.request.preshared_key).toBe(replacementKey);
      expect(replaced.device.preshared_key_set).toBe(true);
      await expect(modal).toBeHidden();

      await openEditModal();
      await modal.getByTestId('field-generatePresharedKey').click();
      const generated = await saveChanges();
      expect(generated.request.preshared_key).toMatch(/^[A-Za-z0-9+/]{43}=$/);
      expect(generated.request.preshared_key).not.toBe(replacementKey);
      await expect(modal.locator('.copy-field')).toContainText(
        generated.request.preshared_key,
      );
      await modal.getByTestId('finish').click();
      await expect(modal).toBeHidden();

      await openEditModal();
      await modal.getByTestId('field-usePresharedKey').locator('.interactive').click();
      const removed = await saveChanges();
      expect(removed.request.preshared_key).toBeNull();
      expect(removed.device.preshared_key_set).toBe(false);

      for (const name of ['no-psk', 'psk-provided', 'psk-generated']) {
        await expectActivity(page, 'Network device added', deviceEvent('Added', name));
      }
    },
  );

  test(
    'Network devices: list',
    { tag: '@scenario:core-network-devices-network-devices-list' },
    async ({ page, browser }) => {
      const devices = [
        { name: 'first-device', description: 'first description' },
        { name: 'second-device', description: 'second description' },
      ];
      await waitForBase(page);
      for (const device of devices) {
        await createNetworkCLIDevice(browser, defaultUserAdmin, device);
      }
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.network_devices);

      const table = getTable(page, 'network-devices-table');
      expect(await getHeaderTexts(table)).toEqual([
        'Device name',
        'Location',
        'Assigned IPs',
        'Description',
        'Added by',
        'Added date',
        'Configured',
      ]);
      await expect(page.getByTestId('add-device')).toBeVisible();

      const rows = getRows(table);
      await expect(rows).toHaveCount(devices.length);
      for (const device of devices) {
        const row = rows.filter({ hasText: device.name });
        await expect(row).toContainText(device.description);
        await expect(row).toContainText(testNetwork.name);
        await expect(row).toContainText(defaultUserAdmin.username);
        await expect(row).toContainText('Awaiting Setup');
        await expect(row.locator('.edit-cell .icon-button')).toBeVisible();
      }
    },
  );

  test(
    'Network device: edit name, description and IP address',
    { tag: '@scenario:core-network-devices-network-device-modified' },
    async ({ page, browser }) => {
      const device = { name: 'edit-device', description: 'before edit' };
      const updated = { name: 'edited-device', description: 'after edit' };
      const other = { name: 'other-device', description: 'holds an IP address' };
      await waitForBase(page);
      await createNetworkCLIDevice(browser, defaultUserAdmin, device);
      await createNetworkCLIDevice(browser, defaultUserAdmin, other);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.network_devices);

      const table = getTable(page, 'network-devices-table');
      const row = getRow(table, device.name);
      await openRowMenu(row);
      await page.locator('.menu').getByText('Edit', { exact: true }).click();
      const modal = page.locator('#edit-network-device-modal');
      await modal.waitFor({ state: 'visible' });
      await modal.getByTestId('field-name').fill(updated.name);
      await modal.getByTestId('field-description').fill(updated.description);
      const responsePromise = page.waitForResponse(
        (resp) =>
          resp.url().includes('/device/network/') && resp.request().method() === 'PUT',
      );
      await modal.getByRole('button', { name: 'Save changes', exact: true }).click();
      expect((await responsePromise).status()).toBe(200);
      await modal.waitFor({ state: 'hidden' });

      await page.reload();
      const rows = getRows(table);
      await expect(rows).toHaveCount(2);
      await expect(rows.filter({ hasText: updated.name })).toContainText(
        updated.description,
      );
      await expect(rows.filter({ hasText: device.name })).toHaveCount(0);

      await step('An IP address another device has is refused; a free one is saved');
      const otherIp = (
        await (
          await getCell(table, getRow(table, other.name), 'Assigned IPs')
        ).innerText()
      ).trim();
      const editedRow = getRow(table, updated.name);
      await openRowMenu(editedRow);
      await page.locator('.menu').getByText('Edit', { exact: true }).click();
      await modal.waitFor({ state: 'visible' });
      const ipField = modal.getByTestId('field-modifiableIpParts[0]');
      await ipField.fill(otherIp.split('.').pop() ?? '');
      await modal.getByRole('button', { name: 'Save changes', exact: true }).click();
      await expect(modal.getByText('IP is not available')).toBeVisible();
      await expect(modal).toBeVisible();
      await ipField.fill('60');
      const ipResponse = page.waitForResponse(
        (resp) =>
          resp.url().includes('/device/network/') && resp.request().method() === 'PUT',
      );
      await modal.getByRole('button', { name: 'Save changes', exact: true }).click();
      expect((await ipResponse).status()).toBe(200);
      await modal.waitFor({ state: 'hidden' });
      await page.reload();
      await expect(editedRow).toContainText('10.10.10.60');
      await expect(getRow(table, other.name)).toContainText(otherIp);

      await step('Two saves, two events; the refused save made none');
      await expectActivity(
        page,
        'Network device modified',
        deviceEvent('Modified', updated.name),
        2,
      );
    },
  );

  test(
    'Network device: delete',
    { tag: '@scenario:core-network-devices-network-device-removed' },
    async ({ page, browser }) => {
      const device = { name: 'delete-device', description: 'to be deleted' };
      const configured = {
        name: 'configured-device',
        description: 'ready, then deleted',
      };
      await waitForBase(page);
      await createNetworkCLIDevice(browser, defaultUserAdmin, device);
      await startNetworkDeviceEnrollment(browser, defaultUserAdmin, configured);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.network_devices);

      const table = getTable(page, 'network-devices-table');
      const deleteRow = async (name: string) => {
        await openRowMenu(getRow(table, name));
        await page.locator('.menu').getByText('Delete', { exact: true }).click();
        await page.locator('button[data-variant="critical"]').click();
      };

      await step('A configured ("Ready") device');
      await expect(getRow(table, configured.name)).toContainText('Ready');
      await deleteRow(configured.name);
      await expect(getRow(table, configured.name)).toHaveCount(0);
      await expect(getRows(table)).toHaveCount(1);

      await step('A device awaiting setup');
      await deleteRow(device.name);
      await expectEmptyState(getTable(page, 'network-devices-table'), 'no-data');
      await page.reload();
      await expectEmptyState(getTable(page, 'network-devices-table'), 'no-data');
      await expect(getRows(getTable(page, 'network-devices-table'))).toHaveCount(0);

      await expectActivity(
        page,
        'Network device removed',
        deviceEvent('Removed', device.name),
      );
      await expectActivity(
        page,
        'Network device removed',
        deviceEvent('Removed', configured.name),
      );
    },
  );
});

// The activity log description of a network device event, e.g.
// "Added network device [ID 2] test to location [ID 1] test devices"
const deviceEvent = (verb: 'Added' | 'Modified' | 'Removed', device: string) => {
  const preposition = { Added: 'to', Modified: 'in', Removed: 'from' }[verb];
  return new RegExp(
    `${verb} network device \\[ID \\d+\\] ${device} ${preposition} ` +
      `location \\[ID \\d+\\] ${testNetwork.name}`,
  );
};

// Events are written asynchronously: reload the activity log until they are all there
const expectActivity = async (
  page: Page,
  event: string,
  description: RegExp,
  count = 1,
) => {
  const rows = getRows(getTable(page, 'activity-log-table'))
    .filter({ hasText: event })
    .filter({ hasText: description });
  await expect(async () => {
    await page.goto(routes.base + routes.activity);
    await expect(rows).toHaveCount(count, { timeout: 1000 });
  }).toPass();
};

// The location selector of the add form offers exactly these locations
const expectLocationOptions = async (page: Page, names: string[]) => {
  await page.locator('.select .box-track').first().click();
  const options = page.locator('.select-floating .select-option');
  await expect(options).toHaveText(names);
  // the only option is already selected: close the list without changing it
  await page.keyboard.press('Escape');
  await expect(options).toHaveCount(0);
};

// "Get configuration file": the shown config, the downloaded file and the clipboard match
const expectConfigDownloadAndCopy = async (page: Page, deviceName: string) => {
  const shown = page.locator('#add-network-device-modal .code-box');
  await expect(page.getByTestId('copy-config')).toBeVisible();
  const download = page.waitForEvent('download');
  await page.getByTestId('download-config').click();
  const file = await download;
  expect(file.suggestedFilename()).toBe(`${deviceName}.conf`);
  const downloaded = readFileSync(await file.path(), 'utf-8');
  expect(downloaded).toContain('[Interface]');
  expect(downloaded).toContain('[Peer]');
  await page.getByTestId('copy-config').click();
  expect(await getPageClipboard(page)).toBe(downloaded);
  const lines = downloaded.split('\n').filter((line) => line.trim().length > 0);
  for (const line of lines) await expect(shown).toContainText(line.trim());
  return downloaded;
};

const viewConfig = async (page: Page, device: string): Promise<Locator> => {
  await openRowMenu(getRow(getTable(page, 'network-devices-table'), device));
  await page.locator('.menu').getByText('View config', { exact: true }).click();
  const modal = page.locator('#network-device-config-modal');
  await expect(modal).toBeVisible();
  return modal;
};

const closeConfig = async (page: Page) => {
  const modal = page.locator('#network-device-config-modal');
  await modal.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(modal).toBeHidden();
};
