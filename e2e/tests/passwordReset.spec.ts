import { expect, test } from '@playwright/test';

import { defaultUserAdmin, routes, testsConfig, testUserTemplate } from '../config';
import { User } from '../types';
import { expectActivityEvent, expectActivityRow } from '../utils/activity';
import { apiClearMailbox, apiSearchMail, apiWaitForMail } from '../utils/api/mailpit';
import { apiLogin } from '../utils/api/users';
import { createUser } from '../utils/controllers/createUser';
import { loginBasic } from '../utils/controllers/login';
import { logout } from '../utils/controllers/logout';
import {
  getPasswordResetLink,
  selectPasswordReset,
  setEmail,
  setPassword,
  waitForEdgePasswordResetEnabled,
} from '../utils/controllers/passwordReset';
import { setupSMTP } from '../utils/controllers/settings';
import { disableUser } from '../utils/controllers/toggleUserState';
import { dockerRestart } from '../utils/docker';
import { step } from '../utils/step';
import { waitForBase } from '../utils/waitForBase';
import { waitForRoute } from '../utils/waitForRoute';

const newPassword = '!7(8o3aN8RoF';
// An address that belongs to no user
const unknownEmail = 'nobody@example.com';
// Shown on Edge after a reset request, whether or not the address has an account
const requestSentText =
  'If the provided email address is assigned to any account, ' +
  'the password reset will be initiated';

test.describe('Reset password', () => {
  const user: User = { ...testUserTemplate, username: 'test' };

  test.beforeEach(async ({ browser }) => {
    dockerRestart();
    await createUser(browser, user);
  });

  // Scenario: scenarios/core/password-mgmt/password-reset-requested.md
  test(
    'Password reset: request',
    { tag: '@scenario:core-password-mgmt-password-reset-requested' },
    async ({ page, browser, request }) => {
      await step('Prerequisites: SMTP configured, the reset option shown on Edge');
      await waitForBase(page);
      await setupSMTP(browser);
      await apiClearMailbox(request);
      await waitForEdgePasswordResetEnabled(page);

      await step('Step 4 first: request a reset for an address that belongs to no user');
      await page.goto(testsConfig.ENROLLMENT_URL);
      await selectPasswordReset(page);
      await setEmail(unknownEmail, page);
      await expect(page.getByText(requestSentText)).toBeVisible();
      const unknownUrl = page.url();
      const unknownPage = await page.locator('body').innerText();

      await step("Steps 1-3: open Edge, choose the reset option, enter the user's email");
      await page.goto(testsConfig.ENROLLMENT_URL);
      await selectPasswordReset(page);
      await setEmail(user.mail, page);
      await expect(page.getByText(requestSentText)).toBeVisible();

      await step(
        'The page does not reveal whether the account exists: both requests end on ' +
          'the same page with the same text',
      );
      expect(page.url()).toBe(unknownUrl);
      expect(await page.locator('body').innerText()).toBe(unknownPage);

      await step('The user receives the reset email with a reset link');
      const resetLink = await getPasswordResetLink(request, user.mail);
      expect(resetLink).toMatch(/\/password-reset\?token=\S+$/);

      await step(
        'No email goes to the unknown address. It was requested first, so by the time ' +
          "the user's email has arrived, an email to it would have been sent too.",
      );
      expect(await apiSearchMail(request, unknownEmail)).toHaveLength(0);

      await step(
        'One Password reset requested event, for the user; none for the unknown ' +
          'address',
      );
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);
      await expectActivityEvent(request, { event: 'password_reset_requested' });
      const event = { event: 'password_reset_requested', username: user.username };
      await expectActivityEvent(request, event);
      await loginBasic(page, defaultUserAdmin);
      await expectActivityRow(page, event);
    },
  );

  // Scenario: scenarios/core/password-mgmt/password-reset-started-completed.md
  test(
    'Password reset: start and complete',
    { tag: '@scenario:core-password-mgmt-password-reset-started-completed' },
    async ({ page, browser, request }) => {
      await waitForBase(page);
      await setupSMTP(browser);
      await apiClearMailbox(request);
      await waitForEdgePasswordResetEnabled(page);
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);

      await step('Step 1: the user is logged in to the web UI in browser A');
      const contextA = await browser.newContext();
      const pageA = await contextA.newPage();
      await waitForBase(pageA);
      await loginBasic(pageA, user);
      await expect(pageA).not.toHaveURL(routes.base + routes.auth.login);

      await step('Prerequisite: a password reset link (requested on Edge)');
      await page.goto(testsConfig.ENROLLMENT_URL);
      await selectPasswordReset(page);
      await setEmail(user.mail, page);
      const resetLink = await getPasswordResetLink(request, user.mail);

      await step(
        'Steps 2-3: open the link in browser B and start the reset: first event',
      );
      await page.goto(resetLink);
      await page.getByTestId('field-password').waitFor({ state: 'visible' });
      await expectActivityEvent(request, {
        event: 'password_reset_started',
        username: user.username,
      });

      await step('Step 4: enter and confirm a new password: second event');
      await setPassword(newPassword, page);
      const goToLogin = page.locator('button[data-variant="primary"]');
      await expect(goToLogin).toBeVisible();
      await goToLogin.click();
      await expectActivityEvent(request, {
        event: 'password_reset_completed',
        username: user.username,
      });

      const doneMail = await apiWaitForMail(
        request,
        user.mail,
        'Defguard: Password reset success',
      );
      expect(doneMail.Subject).toBe('Defguard: Password reset success');

      await step(
        'Step 5: browser A is logged out: core refuses its session, a reload shows ' +
          'the login page',
      );
      const me = await pageA.request.get(testsConfig.CORE_BASE_URL + '/me');
      expect(me.status()).toBe(401);
      await pageA.reload();
      await waitForRoute(pageA, routes.auth.login);
      await expect(pageA).toHaveURL(routes.base + routes.auth.login);

      await step('The password is changed: the old one is refused');
      expect(await apiLogin(pageA.request, user.username, user.password)).not.toBe(200);
      await contextA.close();

      await step('Step 6: the same link is rejected when reused');
      await page.goto(resetLink);
      await expect(
        page.locator('h1', { hasText: 'Link expired or invalid.' }),
      ).toBeVisible();
      await expect(page.getByTestId('field-password')).toBeHidden();

      await step('The new password works');
      await waitForBase(page);
      await loginBasic(page, { ...user, password: newPassword });
      await logout(page);

      await step('Both events on the Activity log page');
      await loginBasic(page, defaultUserAdmin);
      for (const event of ['password_reset_started', 'password_reset_completed']) {
        await expectActivityRow(page, { event, username: user.username });
      }
    },
  );

  test(
    'Reset disabled user password',
    { tag: '@scenario:core-password-mgmt-password-reset-disabled-user' },
    async ({ page, browser, request }) => {
      await waitForBase(page);
      await setupSMTP(browser);
      await apiClearMailbox(request);
      await waitForEdgePasswordResetEnabled(page);
      await page.goto(testsConfig.ENROLLMENT_URL);
      await selectPasswordReset(page);
      await setEmail(user.mail, page);
      const resetLink = await getPasswordResetLink(request, user.mail);
      await disableUser(browser, user);
      await page.goto(resetLink);

      await expect(
        page.locator('h1', { hasText: 'Link expired or invalid.' }),
      ).toBeVisible();
      await expect(page.locator('button[data-variant="primary"]')).toBeVisible();

      await expect(page.getByTestId('field-password')).toBeHidden();
    },
  );
});
