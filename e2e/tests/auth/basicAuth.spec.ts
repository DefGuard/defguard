import { expect, test } from '@playwright/test';

import { defaultUserAdmin, routes, testUserTemplate } from '../../config';
import { User } from '../../types';
import { expectActivityEvent, expectActivityRow } from '../../utils/activity';
import { apiLogin } from '../../utils/api/users';
import { createUser } from '../../utils/controllers/createUser';
import { loginBasic } from '../../utils/controllers/login';
import { disableUser } from '../../utils/controllers/toggleUserState';
import { dockerRestart } from '../../utils/docker';
import { step } from '../../utils/step';
import { waitForBase } from '../../utils/waitForBase';
import { waitForRoute } from '../../utils/waitForRoute';

test.describe('Basic authentication', () => {
  let testUser: User;

  test.beforeEach(() => {
    dockerRestart();
    testUser = { ...testUserTemplate, username: 'test' };
  });

  test(
    'Basic auth with default admin',
    { tag: '@scenario:core-auth-user-login' },
    async ({ page }) => {
      await waitForBase(page);
      const responsePromise = page.waitForResponse('**/auth');
      await loginBasic(page, defaultUserAdmin);
      const response = await responsePromise;
      expect(response.ok()).toBeTruthy();
    },
  );

  test(
    'User: log in as a newly added user',
    { tag: '@scenario:core-auth-user-login' },
    async ({ page, browser, request }) => {
      await waitForBase(page);
      await createUser(browser, testUser);
      const responsePromise = page.waitForResponse('**/auth');
      await loginBasic(page, testUser);
      const response = await responsePromise;
      expect(response.ok()).toBeTruthy();

      await step('User login event of this user, in core and on the Activity log page');
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);
      const event = { event: 'user_login', username: testUser.username };
      await expectActivityEvent(request, event);
      await page.context().clearCookies();
      await loginBasic(page, defaultUserAdmin);
      await expectActivityRow(page, event);
    },
  );

  test('Login as disabled user', async ({ page, browser }) => {
    await waitForBase(page);
    await createUser(browser, testUser);
    await disableUser(browser, testUser);
    await page.goto(routes.base);
    await waitForRoute(page, routes.auth.login);
    await page.getByTestId('field-username').fill(testUser.username);
    await page.getByTestId('field-password').fill(testUser.password);
    await page.getByTestId('sign-in').click();
    const responsePromise = page.waitForResponse('**/auth');
    const response = await responsePromise;
    expect(response.ok()).toBeFalsy();
  });
});
