import { expect, test } from '@playwright/test';

import { defaultUserAdmin, routes } from '../config';
import { NetworkForm } from '../types';
import { loginBasic } from '../utils/controllers/login';
import { adoptGateway } from '../utils/controllers/vpn/adoptGateway';
import { createRegularLocation } from '../utils/controllers/vpn/createNetwork';
import { dockerRestart, dockerRestartGateway } from '../utils/docker';
import {
  expectEmptyState,
  getCell,
  getRow,
  getRows,
  getTable,
  openRowMenu,
} from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

const GATEWAY_NAME = 'test-gateway';

const testNetwork: NetworkForm = {
  name: 'gateway location',
  address: '10.10.10.1/24',
  endpoint: '127.0.0.1',
  port: '5055',
};

test.describe('Gateways', () => {
  test.beforeEach(async ({ browser }) => {
    dockerRestart();
    dockerRestartGateway();
    await createRegularLocation(browser, testNetwork);
    await adoptGateway(browser, testNetwork.name, GATEWAY_NAME);
  });

  test('List gateways', async ({ page }) => {
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);
    await page.locator('.tab', { hasText: 'Gateways' }).click();

    const table = getTable(page, 'gateways-table');
    const rows = getRows(table);
    await expect(rows).toHaveCount(1);
    const row = rows.first();
    await expect(await getCell(table, row, 'Name')).toHaveText(GATEWAY_NAME);
    await expect(await getCell(table, row, 'Status')).toContainText('Connected');
    await expect(await getCell(table, row, 'Address')).toHaveText('gateway');
    await expect(await getCell(table, row, 'gRPC port')).toHaveText('50066');
    await expect(await getCell(table, row, 'Used in location')).toHaveText(
      testNetwork.name,
    );
  });

  test('Edit gateway name', async ({ page }) => {
    const newName = 'renamed-gateway';
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);
    await page.locator('.tab', { hasText: 'Gateways' }).click();

    const row = getRow(getTable(page, 'gateways-table'), GATEWAY_NAME);
    await openRowMenu(row);
    await page.locator('.menu').getByText('Edit', { exact: true }).click();
    await page.waitForURL('**/edit');
    await page.getByTestId('field-name').fill(newName);
    await page.getByRole('button', { name: 'Save changes', exact: true }).click();
    await expect(page.getByText('Gateway updated')).toBeVisible();

    await page.goto(routes.base + routes.locations);
    await page.locator('.tab', { hasText: 'Gateways' }).click();
    const rows = getRows(getTable(page, 'gateways-table'));
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText(newName);
    await expect(rows.first()).toContainText(testNetwork.name);
  });

  test('Disable and enable gateway', async ({ page }) => {
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);
    const gatewaysTab = page.locator('.tab', { hasText: 'Gateways' });
    await gatewaysTab.click();

    const row = getRow(getTable(page, 'gateways-table'), GATEWAY_NAME);
    await openRowMenu(row);
    await page.locator('.menu').getByText('Disable', { exact: true }).click();
    await expect(row).toContainText('Disabled');
    await page.reload();
    await gatewaysTab.click();
    await expect(row).toContainText('Disabled');

    await openRowMenu(row);
    await page.locator('.menu').getByText('Enable', { exact: true }).click();
    await expect(row).not.toContainText('Disabled');
    await expect(async () => {
      await page.reload();
      await gatewaysTab.click();
      await expect(row).toContainText('Connected', { timeout: 1_000 });
    }).toPass({ timeout: 30_000 });
  });

  test('Delete gateway', async ({ page }) => {
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);
    const gatewaysTab = page.locator('.tab', { hasText: 'Gateways' });
    await gatewaysTab.click();

    const row = getRow(getTable(page, 'gateways-table'), GATEWAY_NAME);
    await openRowMenu(row);
    await page.locator('.menu').getByText('Delete', { exact: true }).click();
    const modal = page.locator('#action-modal');
    await expect(modal).toContainText(GATEWAY_NAME);
    await expect(modal).toContainText(testNetwork.name);
    await page.getByTestId('confirm-action-submit').click();

    await expectEmptyState(getTable(page, 'gateways-table'), 'no-data');
    await page.reload();
    await gatewaysTab.click();
    await expectEmptyState(getTable(page, 'gateways-table'), 'no-data');
  });
});
