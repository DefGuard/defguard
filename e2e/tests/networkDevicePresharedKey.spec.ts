import { expect, Locator, Page, Request, test } from '@playwright/test';
import { randomBytes } from 'crypto';

import { defaultUserAdmin, routes, testsConfig } from '../config';
import { NetworkForm } from '../types';
import { loginBasic } from '../utils/controllers/login';
import { createRegularLocation } from '../utils/controllers/vpn/createNetwork';
import { startNetworkDeviceEnrollment } from '../utils/controllers/vpn/createNetworkDevice';
import { dockerRestart } from '../utils/docker';
import { getPageClipboard } from '../utils/getPageClipboard';
import { step } from '../utils/step';
import { getRow, getRows, getTable, openRowMenu } from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

// Follows the scenario "Network device preshared key edit"
// (testing repo: scenarios/core/network-devices/network-device-edit-psk.md), step by step.

const testNetwork: NetworkForm = {
  name: 'psk edit location',
  address: '10.20.30.1/24',
  endpoint: '127.0.0.1',
  allowed_ips: ['1.2.4.5'],
  port: '5056',
};

const withKey = 'psk-device';
const withoutKey = 'plain-device';
const initialKey = 'oZFW7IISUedr8RLjI1On2ZoEg4RkCppwGu4BILPwj9Q=';
// The device with a key uses the admin's own public key, as the add-with-key test did
// before its edit steps moved here; the other one gets a generated key pair
const ownPublicKey = 'n4/imOLXU35yYkWNHvZk2RZfI3l1NwVd4bJsuhTuRzw=';
const keyPattern = /^[A-Za-z0-9+/]{43}=$/;

const editWarning =
  'Defguard CLI devices pick up the change on their next configuration update. ' +
  'Manual WireGuard devices must be updated with the same key by hand.';
const removeWarning =
  'The preshared key will be removed when you save. ' +
  'The device must stop using it to keep connecting.';
const invalidKeyError = 'Preshared key must be a base64-encoded 32-byte key';
const configKeyNote =
  'This device uses a preshared key. ' +
  'Replace YOUR_PRESHARED_KEY with the key configured on the device.';

// The edit warning is always in the page, inside a section that is folded (zero height)
// unless the key changes; Playwright counts folded content as visible, so check the fold.
const foldClass = 'contains(concat(" ", normalize-space(@class), " "), " fold ")';
const foldOf = (text: Locator) => text.locator(`xpath=ancestor::div[${foldClass}][1]`);
const expectShown = async (text: Locator) => {
  await expect(text).toBeVisible();
  await expect(foldOf(text)).not.toHaveClass(/\bfolded\b/);
};
const expectNotShown = async (text: Locator) => {
  await expect(foldOf(text)).toHaveClass(/\bfolded\b/);
};

// What `wg genpsk` prints: 32 random bytes, base64
const genpsk = () => randomBytes(32).toString('base64');

test.describe('Network devices', () => {
  test.beforeEach(async ({ browser }) => {
    dockerRestart();
    const context = await browser.newContext();
    const page = await context.newPage();
    await waitForBase(page);
    await createRegularLocation(browser, testNetwork);
    await context.close();
    // Prerequisites: a Manual WireGuard Client device with a preshared key, and one without
    const config = await startNetworkDeviceEnrollment(browser, defaultUserAdmin, {
      name: withKey,
      pubKey: ownPublicKey,
      presharedKey: initialKey,
    });
    expect(config).toContain(`PresharedKey = ${initialKey}`);
    await startNetworkDeviceEnrollment(browser, defaultUserAdmin, { name: withoutKey });
  });

  test(
    'Network device: edit preshared key',
    { tag: '@scenario:core-network-devices-network-device-edit-psk' },
    async ({ page }) => {
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.network_devices);
      const table = getTable(page, 'network-devices-table');
      const editModal = page.locator('#edit-network-device-modal');
      const keyField = editModal.getByTestId('field-preshared_key');
      const keyToggle = editModal.getByTestId('field-usePresharedKey');
      const generateBox = editModal.getByTestId('field-generatePresharedKey');

      const openEdit = async (device: string) => {
        await openRowMenu(getRow(table, device));
        await page.getByTestId('edit-network-device').click();
        await expect(editModal).toBeVisible();
      };
      const save = async () => {
        const response = page.waitForResponse(
          (r) =>
            r.url().includes('/api/v1/device/network/') && r.request().method() === 'PUT',
        );
        await editModal
          .getByRole('button', { name: 'Save changes', exact: true })
          .click();
        const res = await response;
        expect(res.status()).toBe(200);
        // what was sent, and core's answer (it says whether a key is stored)
        return { sent: res.request().postDataJSON(), device: await res.json() };
      };
      const viewConfig = async (device: string) => {
        await openRowMenu(getRow(table, device));
        await page.locator('.menu').getByText('View config', { exact: true }).click();
        const modal = page.locator('#network-device-config-modal');
        await expect(modal).toBeVisible();
        return modal;
      };
      const closeConfig = async () => {
        const modal = page.locator('#network-device-config-modal');
        await modal.getByRole('button', { name: 'Close', exact: true }).click();
        await expect(modal).toBeHidden();
      };

      // 1-2. Edit the device with a key: toggle on, masked field, "generate" unchecked, no
      // warning. Saving keeps the key (the request doesn't send one).
      await openEdit(withKey);
      await expect(keyToggle.locator('.toggle')).toHaveAttribute('data-value', 'true');
      await expect(keyField).toHaveAttribute('placeholder', /^•+$/);
      await expect(keyField).toHaveValue('');
      await expect(generateBox.locator('.checkbox-indicator')).toHaveAttribute(
        'data-value',
        'false',
      );
      await expectNotShown(editModal.getByText(editWarning));
      await expect(editModal.getByText(removeWarning)).toBeHidden();
      const untouched = await save();
      expect(untouched.sent).not.toHaveProperty('preshared_key');
      expect(untouched.device.preshared_key_set).toBe(true);
      await expect(editModal).toBeHidden();

      // 3. The config still has the key, as a placeholder, with the note
      let config = await viewConfig(withKey);
      await expect(config).toContainText('PresharedKey = YOUR_PRESHARED_KEY');
      await expect(config).toContainText(configKeyNote);
      await expect(config).not.toContainText(initialKey);
      await closeConfig();

      // 4. A key of the wrong length (16 bytes instead of 32) is refused by the form:
      // an error, the modal stays open, nothing is sent to core
      const shortKey = randomBytes(16).toString('base64');
      let putsSent = 0;
      const countPut = (r: Request) => {
        if (r.url().includes('/api/v1/device/network/') && r.method() === 'PUT')
          putsSent++;
      };
      page.on('request', countPut);
      await openEdit(withKey);
      await keyField.fill(shortKey);
      await editModal.getByRole('button', { name: 'Save changes', exact: true }).click();
      await expect(editModal.getByText(invalidKeyError)).toBeVisible();
      await expect(editModal).toBeVisible();
      page.off('request', countPut);
      expect(putsSent).toBe(0);

      await step(
        'A key entered by hand (with spaces around it, as when pasted): the error ' +
          'goes, the warning appears; the key is saved without the spaces',
      );
      const manualKey = genpsk();
      await keyField.fill(`  ${manualKey}  `);
      await expect(editModal.getByText(invalidKeyError)).toBeHidden();
      await expectShown(editModal.getByText(editWarning));
      const replaced = await save();
      expect(replaced.sent.preshared_key).toBe(manualKey);
      expect(replaced.device.preshared_key_set).toBe(true);
      await expect(editModal).toBeHidden();
      // not displayed again: the field is masked and empty when editing next time
      await openEdit(withKey);
      await expect(keyField).toHaveValue('');
      await expect(keyField).toHaveAttribute('placeholder', /^•+$/);

      // 5. "Generate new preshared key": the field is disabled, the same warning appears
      await generateBox.click();
      await expect(keyField).toBeDisabled();
      await expectShown(editModal.getByText(editWarning));
      const { sent: generated, device: afterGenerate } = await save();
      expect(generated.preshared_key).toMatch(keyPattern);
      expect(generated.preshared_key).not.toBe(manualKey);
      expect(afterGenerate.preshared_key_set).toBe(true);

      // 6. The "Preshared key" step shows the new key once; copying it says so
      const copyField = editModal.locator('.copy-field');
      await expect(copyField).toContainText(generated.preshared_key);
      await copyField.locator('button').click();
      await expect(page.getByText('Copied to clipboard!')).toBeVisible();
      expect(await getPageClipboard(page)).toBe(generated.preshared_key);
      await editModal.getByTestId('finish').click();
      await expect(editModal).toBeHidden();

      // 7. Toggle off: the removal warning appears; the key is removed
      await openEdit(withKey);
      await keyToggle.locator('.interactive').click();
      await expect(editModal.getByText(removeWarning)).toBeVisible();
      const removed = await save();
      expect(removed.sent.preshared_key).toBeNull();
      expect(removed.device.preshared_key_set).toBe(false);
      await expect(editModal).toBeHidden();

      // 8. The config has no PresharedKey line and no note
      config = await viewConfig(withKey);
      await expect(config).not.toContainText('PresharedKey');
      await expect(config).not.toContainText(configKeyNote);
      await closeConfig();

      // 9. The device without a key: toggle on, save with an empty field -> required
      await openEdit(withoutKey);
      await expect(keyToggle.locator('.toggle')).toHaveAttribute('data-value', 'false');
      await keyToggle.locator('.interactive').click();
      await editModal.getByRole('button', { name: 'Save changes', exact: true }).click();
      await expect(editModal.getByText('Field is required')).toBeVisible();
      await expect(editModal).toBeVisible();

      // 10. Generate one instead; copy it from the "Preshared key" step
      await generateBox.click();
      const { sent: added, device: afterAdd } = await save();
      expect(added.preshared_key).toMatch(keyPattern);
      expect(afterAdd.preshared_key_set).toBe(true);
      await expect(copyField).toContainText(added.preshared_key);
      await copyField.locator('button').click();
      expect(await getPageClipboard(page)).toBe(added.preshared_key);
      await editModal.getByTestId('finish').click();
      await expect(editModal).toBeHidden();

      // 11. Its config now has the key placeholder
      config = await viewConfig(withoutKey);
      await expect(config).toContainText('PresharedKey = YOUR_PRESHARED_KEY');
      await closeConfig();

      // 12. Activity log: one "Network device modified" event per save (4 for the device
      // with a key, 1 for the other; the refused save made none), naming the device and
      // its location. No key value appears anywhere in the activity log.
      // (The refused saves in steps 4 and 9 must not add events.)
      await expectModifiedEvents(page, { [withKey]: 4, [withoutKey]: 1 });
      const keys = [
        initialKey,
        shortKey,
        manualKey,
        generated.preshared_key,
        added.preshared_key,
      ];
      const pageText = await page.locator('body').innerText();
      for (const key of keys) expect(pageText).not.toContain(key);
      const res = await page.request.get(`${testsConfig.CORE_BASE_URL}/activity_log`);
      expect(res.status()).toBe(200);
      const events = await res.text();
      expect(events).toContain('network_device_modified');
      for (const key of keys) expect(events).not.toContain(key);
    },
  );
});

const expectModifiedEvents = async (page: Page, counts: Record<string, number>) => {
  const rows = getRows(getTable(page, 'activity-log-table')).filter({
    hasText: 'Network device modified',
  });
  const total = Object.values(counts).reduce((a, b) => a + b, 0);
  // Events are written asynchronously: reload until they are all there
  await expect(async () => {
    await page.goto(routes.base + routes.activity);
    await expect(rows).toHaveCount(total, { timeout: 1000 });
  }).toPass();
  for (const [device, count] of Object.entries(counts)) {
    const deviceRows = rows.filter({
      // e.g. "Modified network device [ID 2] plain-device in location [ID 1] psk edit location"
      hasText: new RegExp(
        `Modified network device \\[ID \\d+\\] ${device} in location \\[ID \\d+\\] ${testNetwork.name}`,
      ),
    });
    await expect(deviceRows).toHaveCount(count);
  }
};
