import { expect, test } from '@playwright/test';

import { defaultUserAdmin, routes } from '../config';
import { loginBasic } from '../utils/controllers/login';
import { dockerRestart } from '../utils/docker';
import { getCell, getRow, getRows, getTable, openRowMenu } from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

const EDGE_NAME = 'edge-test';

test.describe('Edge components', () => {
  test.beforeEach(() => dockerRestart());

  test('List edge components', async ({ page }) => {
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.edges);

    const table = getTable(page, 'edges-table');
    const rows = getRows(table);
    await expect(rows).toHaveCount(1);
    const row = rows.first();
    await expect(await getCell(table, row, 'Name')).toHaveText(EDGE_NAME);
    await expect(await getCell(table, row, 'Address')).toHaveText('edge');
    await expect(await getCell(table, row, 'gRPC port')).toHaveText('50051');
    await expect(await getCell(table, row, 'Status')).toContainText('Connected');
    await expect(page.getByTestId('add-edge')).toBeVisible();
  });

  test('Edit edge component name', async ({ page }) => {
    const newName = 'renamed-edge';
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.edges);

    const row = getRow(getTable(page, 'edges-table'), EDGE_NAME);
    await openRowMenu(row);
    await page.locator('.menu').getByText('Edit', { exact: true }).click();
    await page.waitForURL('**/edit');
    await page.getByTestId('field-name').fill(newName);
    await page.getByRole('button', { name: 'Save changes', exact: true }).click();
    await expect(page.getByText('Edge Component updated')).toBeVisible();

    await page.goto(routes.base + routes.edges);
    const rows = getRows(getTable(page, 'edges-table'));
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText(newName);
  });

  test('Disable and enable edge component', async ({ page }) => {
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.edges);

    const row = getRow(getTable(page, 'edges-table'), EDGE_NAME);
    await openRowMenu(row);
    await page.locator('.menu').getByText('Disable', { exact: true }).click();
    await expect(row).toContainText('Disabled');
    await page.reload();
    await expect(row).toContainText('Disabled');

    await openRowMenu(row);
    await page.locator('.menu').getByText('Enable', { exact: true }).click();
    await expect(row).not.toContainText('Disabled');
    await expect(async () => {
      await page.reload();
      await expect(row).toContainText('Connected', { timeout: 1_000 });
    }).toPass({ timeout: 30_000 });
  });
});
