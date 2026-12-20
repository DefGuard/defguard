import { expect, Page, test } from '@playwright/test';

import { defaultUserAdmin, routes } from '../config';
import { NetworkForm } from '../types';
import { createGroup } from '../utils/controllers/groups';
import { loginBasic } from '../utils/controllers/login';
import { createRegularLocation } from '../utils/controllers/vpn/createNetwork';
import { dockerRestart } from '../utils/docker';
import { step } from '../utils/step';
import {
  expectEmptyState,
  getRow,
  getRows,
  getTable,
  getTableSearch,
  openRowMenu,
} from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

const alphaLocation: NetworkForm = {
  name: 'alpha location',
  address: '10.10.10.1/24',
  endpoint: '127.0.0.1',
  port: '5055',
};

const bravoLocation: NetworkForm = {
  name: 'bravo location',
  address: '10.20.20.1/24',
  endpoint: '127.0.0.2',
  port: '5056',
};

test.describe('Locations', () => {
  test.beforeEach(() => dockerRestart());

  test('Locations table shows empty state, columns and row actions', async ({
    page,
    browser,
  }) => {
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);
    await expectEmptyState(getTable(page, 'locations-table'), 'no-data');
    await expect(page.getByTestId('add-location')).toBeVisible();

    await createRegularLocation(browser, alphaLocation);
    await page.reload();
    const header = page.locator('.table-header');
    for (const column of [
      'Name',
      'Gateway status',
      'Gateway IP',
      'Firewall',
      'VPN network',
      'MFA',
      'Location type',
      'FWMark',
      'MTU',
      'Allowed groups',
    ]) {
      await expect(header.getByText(column, { exact: true })).toBeVisible();
    }
    const row = getRow(getTable(page, 'locations-table'), alphaLocation.name);
    await expect(row).toContainText('None connected');
    await expect(row).toContainText('Regular');
    await expect(row).toContainText('All allowed');
    await expect(getTableSearch(getTable(page, 'locations-table'))).toBeVisible();

    await openRowMenu(row);
    const menu = page.locator('.menu');
    for (const action of ['Edit', 'Gateway setup', 'Delete']) {
      await expect(menu.getByText(action, { exact: true })).toBeVisible();
    }
  });

  test('List and sort locations', async ({ page, browser }) => {
    await waitForBase(page);
    await createRegularLocation(browser, bravoLocation);
    await createRegularLocation(browser, alphaLocation);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);

    const rows = getRows(getTable(page, 'locations-table'));
    await expect(rows).toHaveCount(2);
    for (const [index, location] of [alphaLocation, bravoLocation].entries()) {
      await expect(rows.nth(index)).toContainText(location.name);
      await expect(rows.nth(index)).toContainText(location.endpoint);
      await expect(rows.nth(index)).toContainText(location.address);
    }

    await page.getByText('Name', { exact: true }).click();
    for (const [index, location] of [bravoLocation, alphaLocation].entries()) {
      await expect(rows.nth(index)).toContainText(location.name);
      await expect(rows.nth(index)).toContainText(location.endpoint);
      await expect(rows.nth(index)).toContainText(location.address);
    }
  });

  test('Search locations', async ({ page, browser }) => {
    await waitForBase(page);
    await createRegularLocation(browser, alphaLocation);
    await createRegularLocation(browser, bravoLocation);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);

    const rows = getRows(getTable(page, 'locations-table'));
    await expect(rows).toHaveCount(2);
    const search = getTableSearch(getTable(page, 'locations-table'));
    await search.fill('bravo');
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText(bravoLocation.name);

    await search.fill('missing');
    await expectEmptyState(getTable(page, 'locations-table'), 'search');
    await expect(rows).toHaveCount(0);

    await search.fill('');
    await expect(rows).toHaveCount(2);
  });

  test(
    'Location: edit name without confirmation',
    { tag: '@scenario:core-locations-location-edit' },
    async ({ page, browser }) => {
      const newName = 'renamed location';
      await waitForBase(page);
      await createRegularLocation(browser, alphaLocation);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.locations);

      await openRowMenu(getRow(getTable(page, 'locations-table'), alphaLocation.name));
      await page.locator('.menu').getByText('Edit', { exact: true }).click();
      await page.waitForURL('**/edit');
      await page.getByTestId('field-name').fill(newName);
      const saveResponse = page.waitForResponse(
        (response) =>
          response.request().method() === 'PUT' && /\/network\/\d+$/.test(response.url()),
      );
      await page.getByTestId('save-location').click();
      expect((await saveResponse).ok()).toBeTruthy();
      await expect(page.locator('#action-modal')).not.toBeVisible();

      await page.goto(routes.base + routes.locations);
      const rows = getRows(getTable(page, 'locations-table'));
      await expect(rows).toHaveCount(1);
      await expect(rows.first()).toContainText(newName);
    },
  );

  test(
    'Location: edit port asks to save changes',
    { tag: '@scenario:core-locations-location-edit' },
    async ({ page, browser }) => {
      const newPort = '5099';
      await waitForBase(page);
      await createRegularLocation(browser, alphaLocation);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.locations);

      await openRowMenu(getRow(getTable(page, 'locations-table'), alphaLocation.name));
      await page.locator('.menu').getByText('Edit', { exact: true }).click();
      await page.waitForURL('**/edit');
      const editUrl = page.url();
      await page.getByTestId('field-port').fill(newPort);
      await page.getByTestId('save-location').click();

      const modal = page.locator('#action-modal');
      await expect(modal).toContainText('Save location changes');
      await expect(modal).toContainText('VPN WireGuard® Port');
      await modal.getByTestId('confirm-action-cancel').click();
      await modal.waitFor({ state: 'hidden' });
      await page.reload();
      await expect(page.getByTestId('field-port')).toHaveValue(alphaLocation.port);

      await page.getByTestId('field-port').fill(newPort);
      await page.getByTestId('save-location').click();
      const saveResponse = page.waitForResponse(
        (response) =>
          response.request().method() === 'PUT' && /\/network\/\d+$/.test(response.url()),
      );
      await modal.getByRole('button', { name: 'Save changes anyway' }).click();
      expect((await saveResponse).ok()).toBeTruthy();

      await page.goto(editUrl);
      await expect(page.getByTestId('field-port')).toHaveValue(newPort);
    },
  );

  test(
    'Location: edit network settings and access',
    { tag: '@scenario:core-locations-location-edit' },
    async ({ page, browser }) => {
      const group = 'vpn-users';
      await waitForBase(page);
      await createGroup(browser, group);
      await createRegularLocation(browser, alphaLocation);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.locations);

      await openRowMenu(getRow(getTable(page, 'locations-table'), alphaLocation.name));
      await page.locator('.menu').getByText('Edit', { exact: true }).click();
      await page.waitForURL('**/edit');
      const editUrl = page.url();
      await page.getByTestId('field-dns').fill('1.1.1.1');
      await page.getByTestId('field-keepalive_interval').fill('30');
      await page.getByTestId('field-peer_disconnect_threshold').fill('200');
      await page.getByTestId('field-mtu').fill('1380');
      await page.locator('.toggle', { hasText: 'All groups have access' }).click();
      await page.getByRole('button', { name: 'Edit groups' }).click();
      const selectionModal = page.locator('#selection-modal');
      await selectionModal
        .locator('.item', { hasText: group })
        .locator('.checkbox')
        .click();
      await selectionModal.getByRole('button', { name: 'Submit', exact: true }).click();
      await page.getByTestId('save-location').click();

      const modal = page.locator('#action-modal');
      await expect(modal).toContainText('Save location changes');
      for (const field of ['Gateway MTU', 'All groups have access', 'Location Access']) {
        await expect(modal).toContainText(field);
      }
      for (const field of ['DNS', 'Keep alive', 'Client disconnect threshold']) {
        await expect(modal).not.toContainText(field);
      }
      const saveResponse = page.waitForResponse(
        (response) =>
          response.request().method() === 'PUT' && /\/network\/\d+$/.test(response.url()),
      );
      await modal.getByRole('button', { name: 'Save changes anyway' }).click();
      expect((await saveResponse).ok()).toBeTruthy();

      await page.goto(editUrl);
      await expect(page.getByTestId('field-dns')).toHaveValue('1.1.1.1');
      await expect(page.getByTestId('field-keepalive_interval')).toHaveValue('30');
      await expect(page.getByTestId('field-peer_disconnect_threshold')).toHaveValue(
        '200',
      );
      await expect(page.getByTestId('field-mtu')).toHaveValue('1380');

      await page.goto(routes.base + routes.locations);
      const row = getRow(getTable(page, 'locations-table'), alphaLocation.name);
      await expect(row).toContainText('1380');
      await expect(row).toContainText(group);
      await expect(row).not.toContainText('All allowed');
    },
  );

  test.describe('Location firewall', () => {
    test.skip(!process.env.DEFGUARD_LICENSE_KEY, 'Requires DEFGUARD_LICENSE_KEY.');

    test(
      'Location: edit firewall option',
      { tag: '@scenario:core-locations-location-edit' },
      async ({ page, browser }) => {
        await waitForBase(page);
        await createRegularLocation(browser, alphaLocation);
        await loginBasic(page, defaultUserAdmin);
        await page.goto(routes.base + routes.locations);
        const row = getRow(getTable(page, 'locations-table'), alphaLocation.name);
        const firewallIcon = row.locator('.cell-with-check-icons .icon').first();
        await expect(firewallIcon).toHaveAttribute('data-kind', 'disabled');

        await openRowMenu(row);
        await page.locator('.menu').getByText('Edit', { exact: true }).click();
        await page.waitForURL('**/edit');
        const editUrl = page.url();
        await expect(page.getByTestId('field-firewall-disabled')).toHaveAttribute(
          'data-active',
          'true',
        );

        for (const option of ['deny', 'allow', 'disabled']) {
          await page.goto(editUrl);
          await page.getByTestId(`field-firewall-${option}`).click();
          const saveResponse = page.waitForResponse(
            (response) =>
              response.request().method() === 'PUT' &&
              /\/network\/\d+$/.test(response.url()),
          );
          await page.getByTestId('save-location').click();
          expect((await saveResponse).ok()).toBeTruthy();

          await page.goto(editUrl);
          await expect(page.getByTestId(`field-firewall-${option}`)).toHaveAttribute(
            'data-active',
            'true',
          );
          await page.goto(routes.base + routes.locations);
          await expect(firewallIcon).toHaveAttribute(
            'data-kind',
            option === 'disabled' ? 'disabled' : 'check-filled',
          );
        }
      },
    );

    // Scenario: scenarios/core/firewall/rule-location-firewall-policy.md
    test(
      "Firewall rule: location picker shows each location's firewall policy",
      { tag: '@scenario:core-firewall-rule-location-firewall-policy' },
      async ({ page, browser }) => {
        await step('Prerequisites: three locations, one per firewall option');
        const policies = {
          'open-location': 'allow',
          'closed-location': 'deny',
          'unmanaged-location': 'disabled',
        } as const;
        let n = 0;
        for (const name of Object.keys(policies)) {
          n++;
          await createRegularLocation(browser, {
            name,
            address: `10.${n}0.${n}0.1/24`,
            endpoint: `127.0.0.${n}`,
            port: `${5054 + n}`,
          });
        }
        await waitForBase(page);
        await loginBasic(page, defaultUserAdmin);
        for (const [name, option] of Object.entries(policies)) {
          await setLocationFirewall(page, name, option);
        }

        await step(
          "Steps 1-5: the tooltip next to each location in the rule's location picker",
        );
        await openRuleLocationPicker(page);
        await expectPolicyTooltip(page, 'closed-location', denyTooltip);
        await expectPolicyTooltip(page, 'open-location', allowTooltip);
        await expectPolicyTooltip(page, 'unmanaged-location', unmanagedTooltip);

        await step('Step 6: close the modal and the form without saving');
        await page
          .locator('#selection-modal')
          .getByRole('button', { name: 'Cancel', exact: true })
          .click();
        await expect(page.locator('#selection-modal')).toBeHidden();
        await page.goto(routes.base + routes.firewall.rules);

        await step(
          'Steps 7-8: open-location now blocks by default, and its tooltip follows',
        );
        await setLocationFirewall(page, 'open-location', 'deny');
        await openRuleLocationPicker(page);
        await expectPolicyTooltip(page, 'open-location', denyTooltip);
      },
    );
  });

  test.describe('Group-level MTU', () => {
    test.skip(!process.env.DEFGUARD_LICENSE_KEY, 'Requires DEFGUARD_LICENSE_KEY.');

    test('Group-level MTU overrides are saved', async ({ page, browser }) => {
      const firstGroup = 'mtu-first';
      const secondGroup = 'mtu-second';
      await waitForBase(page);
      await createGroup(browser, firstGroup);
      await createGroup(browser, secondGroup);
      await createRegularLocation(browser, alphaLocation);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.locations);

      await openRowMenu(getRow(getTable(page, 'locations-table'), alphaLocation.name));
      await page.locator('.menu').getByText('Edit', { exact: true }).click();
      await page.waitForURL('**/edit');
      const editUrl = page.url();
      await page.getByText('Assign custom MTU value for this location').click();
      await page.getByTestId('field-client_mtu').fill('1400');

      const addOverride = page.getByRole('button', { name: 'Add group-level MTU' });
      const modal = page.locator('#group-mtu-modal');
      const cards = page.locator('.group-mtu-card');
      for (const [mtu, groups] of [
        ['1380', [firstGroup]],
        ['1300', [secondGroup, 'admin']],
      ] as const) {
        await addOverride.click();
        await modal.locator('input').fill(mtu);
        await modal.getByRole('button', { name: 'Continue', exact: true }).click();
        for (const group of groups) {
          await modal.locator('.item', { hasText: group }).locator('.checkbox').click();
        }
        await modal.getByRole('button', { name: 'Submit', exact: true }).click();
        await modal.waitFor({ state: 'hidden' });
      }
      await expect(cards).toHaveCount(2);
      await expect(cards.filter({ hasText: '1380' })).toContainText(firstGroup);
      await expect(cards.filter({ hasText: '1300' })).toContainText(secondGroup);

      await addOverride.click();
      await expect(modal).toContainText('Every group already has a group-level MTU');
      await modal.getByRole('button', { name: 'Close', exact: true }).click();
      await modal.waitFor({ state: 'hidden' });

      await cards
        .filter({ hasText: '1380' })
        .getByRole('button', { name: 'Remove group-level MTU' })
        .click();
      await expect(cards).toHaveCount(1);
      await addOverride.click();
      await modal.locator('input').fill('1350');
      await modal.getByRole('button', { name: 'Continue', exact: true }).click();
      await expect(modal.locator('.item', { hasText: firstGroup })).toBeVisible();
      await modal.getByRole('button', { name: 'Cancel', exact: true }).click();
      await modal.waitFor({ state: 'hidden' });

      const saveResponse = page.waitForResponse(
        (response) =>
          response.request().method() === 'PUT' && /\/network\/\d+$/.test(response.url()),
      );
      await page.getByTestId('save-location').click();
      expect((await saveResponse).ok()).toBeTruthy();

      await page.goto(editUrl);
      await expect(page.getByTestId('field-client_mtu')).toHaveValue('1400');
      await expect(cards).toHaveCount(1);
      await expect(cards.first()).toContainText('1300');
      await expect(cards.first()).toContainText(secondGroup);
      await expect(cards.first()).not.toContainText(firstGroup);
    });
  });

  test('Delete location', async ({ page, browser }) => {
    await waitForBase(page);
    await createRegularLocation(browser, alphaLocation);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.locations);

    await openRowMenu(getRow(getTable(page, 'locations-table'), alphaLocation.name));
    await page.locator('.menu').getByText('Delete', { exact: true }).click();
    await expect(page.locator('#action-modal')).toContainText(alphaLocation.name);
    await page.getByTestId('confirm-action-submit').click();

    await expectEmptyState(getTable(page, 'locations-table'), 'no-data');
    await page.reload();
    await expectEmptyState(getTable(page, 'locations-table'), 'no-data');
    await expect(getRows(getTable(page, 'locations-table'))).toHaveCount(0);
  });
});

const denyTooltip =
  'Location access denied by default - network traffic not explicitly ' +
  'defined by the rules will be blocked.';
const allowTooltip =
  'Location access allowed by default - network traffic not explicitly ' +
  'defined by the rules will be passed.';
const unmanagedTooltip = 'Location access unmanaged (ACL disabled)';

// Edit the location, select a Firewall option and save
const setLocationFirewall = async (
  page: Page,
  name: string,
  option: 'allow' | 'deny' | 'disabled',
) => {
  await page.goto(routes.base + routes.locations);
  await openRowMenu(getRow(getTable(page, 'locations-table'), name));
  await page.locator('.menu').getByText('Edit', { exact: true }).click();
  await page.waitForURL('**/edit');
  const field = page.getByTestId(`field-firewall-${option}`);
  if ((await field.getAttribute('data-active')) === 'true') return;
  await field.click();
  const saveResponse = page.waitForResponse(
    (response) =>
      response.request().method() === 'PUT' && /\/network\/\d+$/.test(response.url()),
  );
  await page.getByTestId('save-location').click();
  expect((await saveResponse).ok()).toBeTruthy();
};

// Firewall → Rules → Create new rule → Include all locations off → Edit locations
const openRuleLocationPicker = async (page: Page) => {
  await page.goto(routes.base + routes.firewall.rules);
  await page.getByRole('button', { name: 'Create new rule' }).click();
  await page.locator('.toggle', { hasText: 'Include all locations' }).click();
  await page.getByRole('button', { name: 'Edit locations' }).click();
  await expect(page.locator('#selection-modal')).toBeVisible();
};

const expectPolicyTooltip = async (page: Page, name: string, text: string) => {
  await page
    .locator('#selection-modal .location-selection-item', { hasText: name })
    .locator('.icon')
    .hover();
  await expect(page.getByText(text, { exact: true })).toBeVisible();
};
