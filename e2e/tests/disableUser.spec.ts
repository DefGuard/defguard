import { expect, Page, test } from '@playwright/test';

import { defaultUserAdmin, routes, testsConfig, testUserTemplate } from '../config';
import { User } from '../types';
import { expectActivityEvent, expectActivityRow } from '../utils/activity';
import { createUser } from '../utils/controllers/createUser';
import { loginBasic } from '../utils/controllers/login';
import { logout } from '../utils/controllers/logout';
import { disableUser } from '../utils/controllers/toggleUserState';
import { dockerRestart } from '../utils/docker';
import { step } from '../utils/step';
import { getRow, getRows, getTable, openRowMenu } from '../utils/table';
import { waitForBase } from '../utils/waitForBase';
import { waitForRoute } from '../utils/waitForRoute';

// Scenario: scenarios/core/users/disable-user.md, split in two tests:
// * "User: disabled user is logged out": the user's side, steps 5 (session and login)
// * "User: disable and enable account": the admin's side, steps 1-4 and 7-8
//
// Not checked yet: step 6 and the VPN part of step 8 (the user's device is removed from
// the gateway and comes back). A check that read the gateway's WireGuard peers
// (utils/gateway.ts, `wg show all peers` in the gateway container) passed locally but
// cannot work in CI: the CI runners have a 4.14 kernel without WireGuard (added to Linux
// in 5.6), so the e2e gateway never creates its interface and has no peers at all.
// To bring the check back:
// * run the e2e jobs on a host with WireGuard in the kernel (Linux 5.6 or later), or run
//   the e2e gateway in userspace mode (DEFGUARD_USERSPACE, which needs a userspace
//   WireGuard program in the gateway image and /dev/net/tun in the container);
// * then, in "User: disable and enable account", create a location, adopt the gateway
//   (dockerRestartGateway, createRegularLocation, adoptGateway), give the user a device
//   (apiCreateDevice) and wait until the gateway has its key
//   (`expect.poll(gatewayPeers).toContain(key)`); expect it gone after the disable and
//   back after the enable.
// Real traffic is left to the client tests (see e2e-test-followups.md, "Disabled user
// loses VPN access").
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
    async ({ page, browser }) => {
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

      await step('Step 6 (VPN connection): not checked yet, see the comment at the top');

      await step('Step 7: enable the account again');
      await openRowMenu(row);
      await page.getByTestId('change-account-status').click();
      await page.getByRole('button', { name: 'Enable account' }).click();
      await expect(page.getByText('Account enabled')).toBeVisible();
      await expect(row).toContainText('Active');

      await step('Step 8: the user can log in');
      const userContext = await browser.newContext();
      const userPage = await userContext.newPage();
      await waitForBase(userPage);
      const accepted = await tryLogin(userPage, user);
      expect(accepted.ok()).toBeTruthy();
      await expect(userPage).not.toHaveURL(routes.base + routes.auth.login);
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
        // the page's own admin session
        await expectActivityEvent(page.request, expected);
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
