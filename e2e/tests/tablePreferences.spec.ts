import { expect, type Locator, type Page, test } from '@playwright/test';

import { defaultUserAdmin, routes, testUserTemplate } from '../config';
import { apiCreateUser } from '../utils/api/users';
import { loginBasic } from '../utils/controllers/login';
import { logout } from '../utils/controllers/logout';
import { dockerRestart } from '../utils/docker';
import {
  closeTableSettings,
  dragTableSettingsColumn,
  expectTableFillsWidth,
  expectTableOverflows,
  getColumnFilterButton,
  getColumnWidth,
  getHeaderCell,
  getHeaderTexts,
  getStoredTablePreferences,
  getStoredTableSession,
  getTable,
  getTableSearch,
  openTableSettings,
  resizeColumn,
  seedTablePreferences,
  toggleTableSettingsColumn,
} from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

const usersTableId = 'users';
const usersUrl = routes.base + routes.identity.users;
const groupsUrl = routes.base + routes.identity.groups;

const defaultUsersHeaders = [
  'User name',
  'Status',
  'Login',
  'Email',
  'Groups',
  'MFA',
  'Enrollment',
];

const usersTable = (page: Page): Locator => getTable(page, 'users-table');

const openUsers = async (page: Page): Promise<Locator> => {
  await page.goto(usersUrl);
  const table = usersTable(page);
  await expect(table.locator('.virtual-row').first()).toBeVisible();
  return table;
};

const expectWidth = async (table: Locator, header: string, expected: number) => {
  await expect
    .poll(async () => Math.abs((await getColumnWidth(table, header)) - expected))
    .toBeLessThanOrEqual(2);
};

const loginAndSeedUsers = async (page: Page) => {
  await waitForBase(page);
  await loginBasic(page, defaultUserAdmin);
  for (const [index, username] of ['alpha', 'bravo', 'charlie'].entries()) {
    await apiCreateUser(page, {
      ...testUserTemplate,
      username,
      mail: `${username}@test.com`,
      phone: `90876543${index}0`,
    });
  }
};

test.describe('Table preferences', () => {
  test.beforeEach(() => dockerRestart());

  test(
    'Column visibility and order persist across reloads, tabs and sessions',
    { tag: '@scenario:core-tables-table-column-visibility-and-order' },
    async ({ page }) => {
      await loginAndSeedUsers(page);
      let table = await openUsers(page);
      expect(await getHeaderTexts(table)).toEqual(defaultUsersHeaders);

      await openTableSettings(table);
      await toggleTableSettingsColumn(page, 'email');
      await dragTableSettingsColumn(page, 'groups', 'username');
      await closeTableSettings(page);

      const customHeaders = [
        'User name',
        'Status',
        'Groups',
        'Login',
        'MFA',
        'Enrollment',
      ];
      await expect.poll(() => getHeaderTexts(table)).toEqual(customHeaders);
      await expect(table.locator('.table-settings-button .indicator')).toBeVisible();

      await page.reload();
      table = usersTable(page);
      await expect.poll(() => getHeaderTexts(table)).toEqual(customHeaders);

      const secondTab = await page.context().newPage();
      const secondTable = await openUsers(secondTab);
      await expect.poll(() => getHeaderTexts(secondTable)).toEqual(customHeaders);
      await secondTab.close();

      await logout(page);
      await loginBasic(page, defaultUserAdmin);
      table = await openUsers(page);
      await expect.poll(() => getHeaderTexts(table)).toEqual(customHeaders);
    },
  );

  test(
    'Resizing a column keeps the table full width and survives a reload',
    { tag: '@scenario:core-tables-table-column-resize' },
    async ({ page }) => {
      await loginAndSeedUsers(page);
      let table = await openUsers(page);
      await expectTableFillsWidth(table);
      const emailBefore = await getColumnWidth(table, 'Email');
      const nameBefore = await getColumnWidth(table, 'User name');

      await resizeColumn(table, 'Email', 120);

      await expectWidth(table, 'Email', emailBefore + 120);
      await expectWidth(table, 'User name', nameBefore - 120);
      await expectTableFillsWidth(table);
      const stored = await getStoredTablePreferences(page, usersTableId);
      expect(
        Math.abs((stored?.sizing?.email ?? 0) - (emailBefore + 120)),
      ).toBeLessThanOrEqual(2);

      await page.reload();
      table = usersTable(page);
      await expectWidth(table, 'Email', emailBefore + 120);
      await expectTableFillsWidth(table);
    },
  );

  test(
    'The flex column cannot be dragged below the width that fills the table',
    { tag: '@scenario:core-tables-table-column-resize' },
    async ({ page }) => {
      await loginAndSeedUsers(page);
      let table = await openUsers(page);
      const nameBefore = await getColumnWidth(table, 'User name');

      await resizeColumn(table, 'User name', -200);
      await expectWidth(table, 'User name', nameBefore);
      await expectTableFillsWidth(table);
      expect((await getStoredTablePreferences(page, usersTableId))?.sizing?.name).toBe(
        undefined,
      );

      await resizeColumn(table, 'User name', 300);
      await expectWidth(table, 'User name', nameBefore + 300);
      await expectTableOverflows(table);

      await page.reload();
      table = usersTable(page);
      await expectWidth(table, 'User name', nameBefore + 300);
      await expectTableOverflows(table);
    },
  );

  test(
    'Viewport changes keep preferred column sizes',
    { tag: '@scenario:core-tables-table-column-resize' },
    async ({ page }) => {
      await loginAndSeedUsers(page);
      const table = await openUsers(page);
      const emailPreferred = (await getColumnWidth(table, 'Email')) + 120;
      await resizeColumn(table, 'Email', 120);
      await expectWidth(table, 'Email', emailPreferred);

      await page.setViewportSize({ width: 1440, height: 993 });
      await expectWidth(table, 'Email', emailPreferred);

      await page.setViewportSize({ width: 1920, height: 993 });
      await expectWidth(table, 'Email', emailPreferred);
      await expectTableFillsWidth(table);
    },
  );

  test(
    'Search, sorting and filters persist for the browser tab session',
    { tag: '@scenario:core-tables-table-search-sorting-filters-session' },
    async ({ page }) => {
      await loginAndSeedUsers(page);
      let table = await openUsers(page);

      await openTableSettings(table);
      await toggleTableSettingsColumn(page, 'email');
      await closeTableSettings(page);

      await getTableSearch(table).fill('a');
      await getHeaderCell(table, 'Login').click();
      await getHeaderCell(table, 'Login').click();
      const filter = page.locator('.table-header-filter-floating');
      await getColumnFilterButton(table, 'Groups').click();
      await filter
        .locator('.checkbox')
        .filter({ has: page.getByText('admin', { exact: true }) })
        .click();
      await filter.getByRole('button', { name: 'Submit', exact: true }).click();
      await expect(getColumnFilterButton(table, 'Groups')).toHaveClass(/active/);

      const session = await getStoredTableSession(page, usersTableId);
      expect(session).toMatchObject({
        search: 'a',
        columnFilters: [{ id: 'groups', value: ['admin'] }],
      });
      expect(session?.sorting).toEqual([{ id: 'username', desc: expect.any(Boolean) }]);

      await page.goto(groupsUrl);
      await expect(getTable(page, 'groups-table')).toBeVisible();
      table = await openUsers(page);
      await expect(getTableSearch(table)).toHaveValue('a');
      await expect(getColumnFilterButton(table, 'Groups')).toHaveClass(/active/);
      expect(await getStoredTableSession(page, usersTableId)).toEqual(session);

      await page.reload();
      table = usersTable(page);
      await expect(getTableSearch(table)).toHaveValue('a');
      await expect(getColumnFilterButton(table, 'Groups')).toHaveClass(/active/);

      const secondTab = await page.context().newPage();
      const secondTable = await openUsers(secondTab);
      await expect(getTableSearch(secondTable)).toHaveValue('');
      await expect(getColumnFilterButton(secondTable, 'Groups')).not.toHaveClass(
        /active/,
      );
      await secondTab.close();

      await logout(page);
      await loginBasic(page, defaultUserAdmin);
      table = await openUsers(page);
      await expect(getTableSearch(table)).toHaveValue('');
      await expect(getColumnFilterButton(table, 'Groups')).not.toHaveClass(/active/);
      expect(await getHeaderTexts(table)).not.toContain('Email');
    },
  );

  test(
    'Stored preferences merge onto changed columns',
    { tag: '@scenario:core-tables-table-column-visibility-and-order' },
    async ({ page }) => {
      const errors: Error[] = [];
      page.on('pageerror', (error) => errors.push(error));
      await seedTablePreferences(page, {
        [usersTableId]: {
          revision: 1,
          order: ['email', 'name', 'removed_column', 'is_active', 'username'],
          visibility: { removed_column: false },
        },
      });
      await loginAndSeedUsers(page);
      const table = await openUsers(page);

      await expect
        .poll(() => getHeaderTexts(table))
        .toEqual([
          'Email',
          'Groups',
          'MFA',
          'Enrollment',
          'User name',
          'Status',
          'Login',
        ]);
      expect(errors).toEqual([]);
    },
  );

  test(
    'A revision bump resets only that table',
    { tag: '@scenario:core-tables-table-settings-reset' },
    async ({ page }) => {
      await seedTablePreferences(page, {
        [usersTableId]: {
          revision: 0,
          order: [
            'email',
            'name',
            'is_active',
            'username',
            'groups',
            'mfa_enabled',
            'enrolled',
          ],
        },
        groups: {
          revision: 1,
          order: ['vpn_locations', 'name', 'users_count', 'is_admin', 'traffic_policy'],
        },
      });
      await loginAndSeedUsers(page);
      const table = await openUsers(page);
      await expect.poll(() => getHeaderTexts(table)).toEqual(defaultUsersHeaders);

      await page.goto(groupsUrl);
      const groupsTable = getTable(page, 'groups-table');
      await expect
        .poll(() => getHeaderTexts(groupsTable))
        .toEqual([
          'Used in locations',
          'Group name',
          'Added users',
          'Type',
          'Traffic policy',
        ]);
    },
  );

  test(
    'Reset restores default columns and sizes',
    { tag: '@scenario:core-tables-table-settings-reset' },
    async ({ page }) => {
      await loginAndSeedUsers(page);
      let table = await openUsers(page);
      const emailDefault = await getColumnWidth(table, 'Email');

      await resizeColumn(table, 'Email', 150);
      await expectWidth(table, 'Email', emailDefault + 150);
      await openTableSettings(table);
      await toggleTableSettingsColumn(page, 'groups');
      await dragTableSettingsColumn(page, 'enrolled', 'name');
      await page.getByTestId('table-settings-reset').click();
      await closeTableSettings(page);

      await expect.poll(() => getHeaderTexts(table)).toEqual(defaultUsersHeaders);
      await expectWidth(table, 'Email', emailDefault);
      await expectTableFillsWidth(table);
      expect(await getStoredTablePreferences(page, usersTableId)).toBe(undefined);

      await page.reload();
      table = usersTable(page);
      await expect.poll(() => getHeaderTexts(table)).toEqual(defaultUsersHeaders);
      await expectWidth(table, 'Email', emailDefault);
    },
  );
});
