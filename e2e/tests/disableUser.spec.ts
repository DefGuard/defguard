import { expect, Page, test } from '@playwright/test';

import { defaultUserAdmin, routes, testsConfig, testUserTemplate } from '../config';
import { NetworkForm, User } from '../types';
import { expectActivityEvent, expectActivityRow } from '../utils/activity';
import { apiCreateDevice } from '../utils/api/clientMfa';
import { apiLogin } from '../utils/api/users';
import { createUser } from '../utils/controllers/createUser';
import { loginBasic } from '../utils/controllers/login';
import { logout } from '../utils/controllers/logout';
import { disableUser } from '../utils/controllers/toggleUserState';
import { adoptGateway } from '../utils/controllers/vpn/adoptGateway';
import { createRegularLocation } from '../utils/controllers/vpn/createNetwork';
import { dockerRestart, dockerRestartGateway } from '../utils/docker';
import { gatewayPeers } from '../utils/gateway';
import { step } from '../utils/step';
import { getRow, getRows, getTable, openRowMenu } from '../utils/table';
import { waitForBase } from '../utils/waitForBase';
import { waitForRoute } from '../utils/waitForRoute';

const location: NetworkForm = {
  name: 'disable user location',
  address: '10.10.10.1/24',
  endpoint: '127.0.0.1',
  port: '5055',
};

// Scenario: scenarios/core/users/disable-user.md, split in two tests:
// * "User: disabled user is logged out": the user's side, steps 5 (session and login)
// * "User: disable and enable account": the admin's side, steps 1-4 and 7-8, and step 6
//   (VPN connection) checked at the gateway: the user's device must be removed from the
//   gateway's WireGuard peers. Real traffic is left to the client tests (see
//   e2e-test-followups.md, "Disabled user loses VPN access").
test.describe('Users', () => {
  const user: User = { ...testUserTemplate, username: 'test' };

  test.beforeEach(async ({ browser }) => {
    dockerRestart();
    await createUser(browser, user);
  });

  test(
    'User: disabled user is logged out',
    { tag: '@scenario:core-users-disable-user' },
    async ({ page, browser }) => {
      await step('Prerequisite: the user is logged in to the web UI');
      await waitForBase(page);
      await loginBasic(page, user);
      await expect(page).not.toHaveURL(routes.base + routes.auth.login);

      await step('Steps 1-4: the admin disables the account (in another browser)');
      await disableUser(browser, user);

      await step(
        "Step 5: core deleted the user's session when disabling it, so any request " +
          'with it is refused: an ordinary API call, and logging out of it',
      );
      const me = await page.request.get(testsConfig.CORE_BASE_URL + '/me');
      expect(me.status()).toBe(401);
      const logoutResponse = page.waitForResponse('**/logout');
      await logout(page);
      expect((await logoutResponse).status()).toBe(401);

      await step('A page that needs a login sends the user to the login page');
      await page.goto(routes.base + routes.profile + user.username);
      await waitForRoute(page, routes.auth.login);
      await expect(page).toHaveURL(routes.base + routes.auth.login);

      await step('The user cannot log in again');
      const rejected = await tryLogin(page, user);
      expect(rejected.ok()).toBeFalsy();
      await expect(page).toHaveURL(routes.base + routes.auth.login);
    },
  );

  test(
    'User: disable and enable account',
    { tag: '@scenario:core-users-disable-user' },
    async ({ page, browser, request }) => {
      await step('Prerequisite: a location served by the e2e gateway');
      dockerRestartGateway();
      await createRegularLocation(browser, location);
      await adoptGateway(browser, location.name, 'test-gateway');

      await step(
        'Prerequisite: the user has a device in the location, so the gateway has its ' +
          'peer',
      );
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);
      const devicePubkey = await apiCreateDevice(request, user.username, 'test-device');
      await expect.poll(gatewayPeers).toContain(devicePubkey);

      await step(
        'Steps 1-4: disable the account from the row menu and confirm the dialog',
      );
      await waitForBase(page);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.identity.users);
      const table = getTable(page, 'users-table');
      const row = getRow(table, user.username);
      await openRowMenu(row);
      await page.getByTestId('change-account-status').click();
      await page.getByRole('button', { name: 'Disable account' }).click();
      await expect(page.getByText('Account disabled')).toBeVisible();
      await expect(row).toContainText('Disabled');
      // the row stays in the list
      await page.reload();
      await expect(getRows(table)).toHaveCount(2);
      await expect(row).toContainText('Disabled');

      await step('Step 5 (the user is logged out): "User: disabled user is logged out"');

      await step("Step 6: the gateway no longer has the user's device");
      await expect.poll(gatewayPeers).not.toContain(devicePubkey);

      await step('Step 7: enable the account again');
      await openRowMenu(row);
      await page.getByTestId('change-account-status').click();
      await page.getByRole('button', { name: 'Enable account' }).click();
      await expect(page.getByText('Account enabled')).toBeVisible();
      await expect(row).toContainText('Active');

      await step('Step 8: the user can log in, and the device is back on the gateway');
      const userContext = await browser.newContext();
      const userPage = await userContext.newPage();
      await waitForBase(userPage);
      const accepted = await tryLogin(userPage, user);
      expect(accepted.ok()).toBeTruthy();
      await expect(userPage).not.toHaveURL(routes.base + routes.auth.login);
      await expect.poll(gatewayPeers).toContain(devicePubkey);
      await userContext.close();

      await step(
        'Activity log: one User disabled and one User enabled event, done by the ' +
          'admin',
      );
      for (const event of [
        { event: 'user_disabled', description: `Disabled user ${user.username}` },
        { event: 'user_enabled', description: `Enabled user ${user.username}` },
      ]) {
        const expected = { ...event, username: defaultUserAdmin.username };
        await expectActivityEvent(request, expected);
        await expectActivityRow(page, expected);
      }
    },
  );
});

// Log in on the login page and return core's answer to the password step
const tryLogin = async (page: Page, user: User) => {
  await page.goto(routes.base + routes.auth.login);
  await page.getByTestId('field-username').fill(user.username);
  await page.getByTestId('field-password').fill(user.password);
  const response = page.waitForResponse(
    (resp) => resp.url().endsWith('/api/v1/auth') && resp.request().method() === 'POST',
  );
  await page.getByTestId('sign-in').click();
  return response;
};
