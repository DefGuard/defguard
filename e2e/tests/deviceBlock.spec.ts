import { expect, Page, test } from '@playwright/test';

import { defaultUserAdmin, routes, testUserTemplate } from '../config';
import { NetworkForm, User } from '../types';
import { apiCreateUser, apiGetUserDevices } from '../utils/api/users';
import { loginBasic } from '../utils/controllers/login';
import { createDevice } from '../utils/controllers/vpn/createDevice';
import { createRegularLocation } from '../utils/controllers/vpn/createNetwork';
import { dockerRestart } from '../utils/docker';
import { getCell, getRow, getTable, openRowMenu } from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

const testNetwork: NetworkForm = {
  name: 'test block devices',
  address: '10.10.10.1/24',
  endpoint: '127.0.0.1',
  allowed_ips: ['1.4.2.5'],
  port: '5055',
};

const testUser: User = { ...testUserTemplate, username: 'test' };
const deviceName = 'block-me';

const goToProfileDevices = (page: Page) =>
  page.goto(routes.base + routes.profile + testUser.username + routes.tab.devices);

const expectDeviceState = async (page: Page, state: string): Promise<void> => {
  await page.goto(routes.base + routes.devices);
  const table = getTable(page, 'devices-table');
  const row = getRow(table, deviceName);
  await expect(row).toBeVisible();
  await expect(await getCell(table, row, 'State')).toHaveText(state);
};

const blockFromOpenMenu = async (page: Page): Promise<void> => {
  await expect(page.getByTestId('device-enable')).toHaveCount(0);
  await page.getByTestId('device-block').click();
  const modal = page.locator('.modal').filter({ hasText: 'Block device' });
  await expect(modal).toContainText(deviceName);
  await modal.getByTestId('confirm-action-submit').click();
  await modal.waitFor({ state: 'hidden' });
  await expect(page.getByText('Device(s) blocked', { exact: true })).toBeVisible();
};

const enableFromOpenMenu = async (page: Page): Promise<void> => {
  await expect(page.getByTestId('device-block')).toHaveCount(0);
  await page.getByTestId('device-enable').click();
  await expect(page.getByText('Device(s) enabled', { exact: true })).toBeVisible();
};

test.describe('Block and enable user device', () => {
  test.beforeEach(async ({ browser, page }) => {
    dockerRestart();
    await waitForBase(page);
    await createRegularLocation(browser, testNetwork);
    await loginBasic(page, defaultUserAdmin);
    await apiCreateUser(page, testUser);
    await createDevice(browser, testUser, { name: deviceName });
    await expect
      .poll(async () => (await apiGetUserDevices(page, testUser.username)).length)
      .toBe(1);
  });

  test('From user profile', async ({ page }) => {
    const row = getRow(getTable(page, 'profile-devices-table'), deviceName);

    await goToProfileDevices(page);
    await openRowMenu(row);
    await blockFromOpenMenu(page);
    await expectDeviceState(page, 'Blocked');

    await goToProfileDevices(page);
    await openRowMenu(row);
    await enableFromOpenMenu(page);
    await expectDeviceState(page, 'Enabled');
  });

  test('From users list', async ({ page }) => {
    const table = getTable(page, 'users-table');
    const openDeviceMenu = async (): Promise<void> => {
      await page.goto(routes.base + routes.identity.users);
      await getRow(table, testUser.username).locator('.table-expand-cell').click();
      const deviceRow = table
        .locator('.table-row-container')
        .filter({ hasText: deviceName });
      await deviceRow.locator('.edit-cell .icon-button').click();
    };

    await openDeviceMenu();
    await blockFromOpenMenu(page);
    await expectDeviceState(page, 'Blocked');

    await openDeviceMenu();
    await enableFromOpenMenu(page);
    await expectDeviceState(page, 'Enabled');
  });

  test('Cancel leaves device enabled', async ({ page }) => {
    await goToProfileDevices(page);
    await openRowMenu(getRow(getTable(page, 'profile-devices-table'), deviceName));
    await page.getByTestId('device-block').click();
    await page.getByTestId('confirm-action-cancel').click();
    await page.locator('.modal').waitFor({ state: 'hidden' });
    await expectDeviceState(page, 'Enabled');
  });

  test('Regular user cannot block or enable own device', async ({ page, browser }) => {
    const context = await browser.newContext();
    const userPage = await context.newPage();
    await loginBasic(userPage, testUser);

    const expectNoStateActions = async (): Promise<void> => {
      await goToProfileDevices(userPage);
      await openRowMenu(getRow(getTable(userPage, 'profile-devices-table'), deviceName));
      await expect(
        userPage.locator('.menu').getByText('Edit', { exact: true }),
      ).toBeVisible();
      await expect(userPage.getByTestId('device-block')).toHaveCount(0);
      await expect(userPage.getByTestId('device-enable')).toHaveCount(0);
    };

    await expectNoStateActions();

    await goToProfileDevices(page);
    await openRowMenu(getRow(getTable(page, 'profile-devices-table'), deviceName));
    await blockFromOpenMenu(page);

    await expectNoStateActions();
    await context.close();
  });
});
