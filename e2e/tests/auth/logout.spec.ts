import { expect, test } from '@playwright/test';

import { defaultUserAdmin, routes, testsConfig, testUserTemplate } from '../../config';
import { User } from '../../types';
import { expectActivityEvent, expectActivityRow } from '../../utils/activity';
import { apiLogin } from '../../utils/api/users';
import { createUser } from '../../utils/controllers/createUser';
import { loginBasic } from '../../utils/controllers/login';
import { logout } from '../../utils/controllers/logout';
import { dockerRestart } from '../../utils/docker';
import { step } from '../../utils/step';
import { waitForBase } from '../../utils/waitForBase';
import { waitForRoute } from '../../utils/waitForRoute';

test.describe('Logout', () => {
  let testUser: User;

  test.beforeEach(() => {
    dockerRestart();
    testUser = { ...testUserTemplate, username: 'test' };
  });

  test(
    'User: log out',
    { tag: '@scenario:core-auth-user-logout' },
    async ({ page, browser, request }) => {
      await waitForBase(page);
      await createUser(browser, testUser);
      await loginBasic(page, testUser);
      const responsePromise = page.waitForResponse('**/logout');
      await logout(page);
      const response = await responsePromise;
      expect(response.status()).toBe(200);
      await waitForRoute(page, routes.auth.login);
      await expect(page).toHaveURL(routes.base + routes.auth.login);

      await step(
        "The user is logged out: core no longer accepts the browser's session, and a " +
          'page that needs a login sends the user back to the login page',
      );
      const me = await page.request.get(testsConfig.CORE_BASE_URL + '/me');
      expect(me.status()).toBe(401);
      await page.goto(routes.base + routes.profile + testUser.username);
      await waitForRoute(page, routes.auth.login);
      await expect(page).toHaveURL(routes.base + routes.auth.login);

      await step('User logout event of this user, in core and on the Activity log page');
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);
      const event = { event: 'user_logout', username: testUser.username };
      await expectActivityEvent(request, event);
      await loginBasic(page, defaultUserAdmin);
      await expectActivityRow(page, event);
    },
  );
});
