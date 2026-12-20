import {
  APIRequestContext,
  Browser,
  BrowserContext,
  expect,
  Page,
  test,
} from '@playwright/test';

import { defaultUserAdmin, routes, testsConfig, testUserTemplate } from '../config';
import { User } from '../types';
import { expectActivityEvent, expectActivityRow } from '../utils/activity';
import { apiClearMailbox, apiWaitForMail } from '../utils/api/mailpit';
import { apiLogin } from '../utils/api/users';
import { createUser } from '../utils/controllers/createUser';
import { loginBasic, loginTOTP } from '../utils/controllers/login';
import { enableTOTP } from '../utils/controllers/mfa/enableTOTP';
import { setupSMTP } from '../utils/controllers/settings';
import { dockerRestart } from '../utils/docker';
import { getPageClipboard } from '../utils/getPageClipboard';
import { step } from '../utils/step';
import { generateFreshTotp } from '../utils/totp';
import { waitForBase } from '../utils/waitForBase';
import { waitForRoute } from '../utils/waitForRoute';

// Scenarios: scenarios/core/user-profile/enable-totp-mfa-method.md,
// enable-email-mfa-method.md and enable-passkey-mfa-method.md. Each has two cases, one
// test each: the first MFA method (recovery codes, then logged out) and a method added
// while another one is enabled (no recovery codes). The other method is set up with
// the Authenticator App helper; the Authenticator App test uses email.

const recoveryTitle = 'Download recovery codes';
const smtpMissing = 'SMTP configuration has not been completed by the administrator.';
const activationSubject = 'Multi-Factor Authentication activation';
const loginCodeSubject = 'Defguard: Multi-Factor Authentication code for login';

test.describe('MFA methods', () => {
  const user: User = { ...testUserTemplate, username: 'test' };

  test.beforeEach(async ({ browser }) => {
    dockerRestart();
    await createUser(browser, user);
  });

  test(
    'MFA: enable Authenticator App as the first method',
    { tag: '@scenario:core-user-profile-enable-totp-mfa-method' },
    async ({ page, browser, request }) => {
      await expectNoEnableForAdmin(browser, user, ['totp-row']);

      await waitForBase(page);
      await loginBasic(page, user);
      const row = await openProfileRow(page, user, 'totp-row');
      await expect(row).toContainText('Disabled');
      await enableTotpOnPage(page);
      await completeRecoveryCodes(page);

      await expectRowStatus(browser, user, 'totp-row', 'Enabled');
      await expectEvent(page, request, 'mfa_totp_enabled', user);
    },
  );

  test(
    'MFA: enable Authenticator App with another method enabled',
    { tag: '@scenario:core-user-profile-enable-totp-mfa-method' },
    async ({ page, browser, request }) => {
      await step(
        'The other method: email codes, enabled the same way as in the email test',
      );
      await setupSMTP(browser);
      await apiClearMailbox(request);
      await waitForBase(page);
      await loginBasic(page, user);
      await openProfileRow(page, user, 'email-codes-row');
      await enableEmailOnPage(page, request, user);
      await completeRecoveryCodes(page);
      await loginWithEmailCode(page, request, user);

      const row = await openProfileRow(page, user, 'totp-row');
      await expect(row).toContainText('Disabled');
      await enableTotpOnPage(page);
      await expectNoRecoveryCodes(page, row);

      await expectRowStatus(browser, user, 'totp-row', 'Enabled');
      await expectEvent(page, request, 'mfa_totp_enabled', user);
    },
  );

  test(
    'MFA: enable email code as the first method',
    { tag: '@scenario:core-user-profile-enable-email-mfa-method' },
    async ({ page, browser, request }) => {
      await setupSMTP(browser);
      await apiClearMailbox(request);
      await expectNoEnableForAdmin(browser, user, ['email-codes-row']);

      await waitForBase(page);
      await loginBasic(page, user);
      const row = await openProfileRow(page, user, 'email-codes-row');
      await expect(row).toContainText('Disabled');
      await enableEmailOnPage(page, request, user);
      await completeRecoveryCodes(page);

      await expectRowStatus(browser, user, 'email-codes-row', 'Enabled');
      await expectEvent(page, request, 'mfa_email_enabled', user);
    },
  );

  test(
    'MFA: enable email code with another method enabled',
    { tag: '@scenario:core-user-profile-enable-email-mfa-method' },
    async ({ page, browser, request }) => {
      await setupSMTP(browser);
      const { secret } = await enableTOTP(browser, user);
      await apiClearMailbox(request);

      await waitForBase(page);
      await loginTOTP(page, user, secret);
      const row = await openProfileRow(page, user, 'email-codes-row');
      await expect(row).toContainText('Disabled');
      await enableEmailOnPage(page, request, user);
      await expectNoRecoveryCodes(page, row);

      await expectRowStatus(browser, user, 'email-codes-row', 'Enabled');
      await expectEvent(page, request, 'mfa_email_enabled', user);
    },
  );

  test(
    'MFA: email code unavailable without SMTP',
    { tag: '@scenario:core-user-profile-enable-email-mfa-method' },
    async ({ page }) => {
      await waitForBase(page);
      await loginBasic(page, user);
      const row = await openProfileRow(page, user, 'email-codes-row');
      await expect(row).toContainText('Unavailable');
      await expect(row).toContainText(smtpMissing);
      // no menu, so it cannot be enabled
      await expect(row.locator('.icon-button')).toHaveCount(0);
      await expect(page.getByTestId('enable-email')).toHaveCount(0);
    },
  );

  test(
    'MFA: add passkey as the first method',
    { tag: '@scenario:core-user-profile-enable-passkey-mfa-method' },
    async ({ page, browser, request }) => {
      await expectNoEnableForAdmin(browser, user, ['passkeys-header']);

      await waitForBase(page);
      await loginBasic(page, user);
      await openProfileRow(page, user, 'passkeys-header');
      await expect(page.getByTestId('passkeys-empty')).toBeVisible();
      await addPasskeyOnPage(page, page.context(), 'first-key');
      await completeRecoveryCodes(page);

      await expectPasskeyListed(browser, user, 'first-key');
      await expectEvent(page, request, 'mfa_security_key_added', user);
    },
  );

  test(
    'MFA: add passkey with another method enabled',
    { tag: '@scenario:core-user-profile-enable-passkey-mfa-method' },
    async ({ page, browser, request }) => {
      const { secret } = await enableTOTP(browser, user);

      await waitForBase(page);
      await loginTOTP(page, user, secret);
      const header = await openProfileRow(page, user, 'passkeys-header');
      await expect(page.getByTestId('passkeys-empty')).toBeVisible();
      await addPasskeyOnPage(page, page.context(), 'second-key');
      await expectNoRecoveryCodes(page, header);
      await expect(page.getByText('second-key')).toBeVisible();

      await expectPasskeyListed(browser, user, 'second-key');
      await expectEvent(page, request, 'mfa_security_key_added', user);
    },
  );
});

// Open the user's own profile and return the row (or header) of one MFA method
const openProfileRow = (page: Page, user: User, testId: string) =>
  test.step(`Open the profile's ${testId} row`, async () => {
    await page.goto(routes.base + routes.profile + user.username + routes.tab.details);
    const row = page.getByTestId(testId);
    await row.waitFor();
    return row;
  });

// Steps: row menu → Enable, the setup dialog, scan (read the secret), verify the code
const enableTotpOnPage = (page: Page) =>
  test.step('Enable Authenticator App: scan the QR code and enter a code', async () => {
    await page.getByTestId('totp-row').locator('.icon-button').click();
    await page.getByTestId('enable-totp').click();
    const modal = page.locator('.modal').filter({ hasText: 'Authentication App Setup' });
    await expect(modal).toBeVisible();
    await expect(modal.getByText('Step 1')).toBeVisible();
    await expect(modal.locator('.qr svg, .qr canvas').first()).toBeVisible();
    const secret = (await page.getByTestId('totp-code').locator('p').textContent()) ?? '';
    expect(secret).toMatch(/^[A-Z2-7]{16,}$/);
    await expect(modal.getByText('Step 2')).toBeVisible();
    await page.getByTestId('field-code').fill(await generateFreshTotp(secret));
    await page.getByTestId('submit-totp').click();
    await expect(page.getByText('Authentication app MFA enabled')).toBeVisible();
  });

// Steps: row menu → Enable, enter the code from the activation email
const enableEmailOnPage = (page: Page, request: APIRequestContext, user: User) =>
  test.step('Enable email codes: enter the code from the activation email', async () => {
    await page.getByTestId('email-codes-row').locator('.icon-button').click();
    await page.getByTestId('enable-email').click();
    const modal = page.locator('.modal').filter({ hasText: 'Email MFA setup' });
    await expect(modal).toContainText(user.mail);
    const mail = await apiWaitForMail(request, user.mail, activationSubject);
    const code = mail.Text.match(/^\s*(\d{6})\s*$/m)?.[1];
    expect(code, 'a 6-digit code in the activation email').toBeDefined();
    await page.getByTestId('field-code').fill(code ?? '');
    await page.getByTestId('submit').click();
  });

// Steps: Add Passkey, a name, the browser's passkey registration (virtual authenticator)
const addPasskeyOnPage = (page: Page, context: BrowserContext, name: string) =>
  test.step(`Add passkey ${name}`, async () => {
    await page.getByTestId('passkeys-header').locator('.icon-button').click();
    await page.getByTestId('add-passkey').click();
    await page.getByTestId('field-name').fill(name);
    const authenticator = await context.newCDPSession(page);
    await authenticator.send('WebAuthn.enable');
    const { authenticatorId } = await authenticator.send(
      'WebAuthn.addVirtualAuthenticator',
      {
        options: {
          protocol: 'ctap2',
          transport: 'usb',
          hasResidentKey: true,
          hasUserVerification: true,
          isUserVerified: true,
        },
      },
    );
    await page.getByTestId('submit').click();
    // the registration flow ran: the authenticator now holds one credential
    await expect
      .poll(async () => {
        const { credentials } = await authenticator.send('WebAuthn.getCredentials', {
          authenticatorId,
        });
        return credentials.length;
      })
      .toBe(1);
  });

// First method: the recovery codes dialog, copy the codes, confirm, Complete → logged out
const completeRecoveryCodes = (page: Page) =>
  test.step('Save the recovery codes; the user is logged out', async () => {
    const modal = page.locator('.modal').filter({ hasText: recoveryTitle });
    await expect(modal).toBeVisible();
    await page.getByTestId('copy-recovery-codes').click();
    const codes = (await getPageClipboard(page))
      .split('\n')
      .filter((line) => line.trim());
    expect(codes.length).toBeGreaterThan(0);
    for (const code of codes) {
      await expect(modal).toContainText(code);
    }
    await page.getByTestId('confirm-code-save').click();
    const saved = page.waitForResponse(
      (response) =>
        response.request().method() === 'PUT' &&
        response.url().endsWith('/api/v1/auth/mfa'),
    );
    await page.getByTestId('finish-recovery-codes').click();
    expect((await saved).ok()).toBeTruthy();

    // logged out: the login page, and core no longer accepts the session
    await waitForRoute(page, routes.auth.login);
    const me = await page.request.get(testsConfig.CORE_BASE_URL + '/me');
    expect(me.status()).toBe(401);
  });

// Another method was enabled before: the method is enabled without recovery codes,
// and the user stays on the profile
const expectNoRecoveryCodes = (page: Page, row: ReturnType<Page['getByTestId']>) =>
  test.step('No recovery codes are shown when another method is enabled', async () => {
    if ((await row.getAttribute('data-testid')) !== 'passkeys-header') {
      await expect(row).toContainText('Enabled');
    }
    await expect(page.locator('.modal').filter({ hasText: recoveryTitle })).toHaveCount(
      0,
    );
    await expect(page).toHaveURL(/\/user\/test/);
  });

// Log in after enabling email codes as the first method: the login code comes by email
const loginWithEmailCode = (page: Page, request: APIRequestContext, user: User) =>
  test.step('Log in with an email code', async () => {
    await apiClearMailbox(request);
    await loginBasic(page, user);
    await waitForRoute(page, routes.auth.email);
    const mail = await apiWaitForMail(request, user.mail, loginCodeSubject);
    const code = mail.Text.match(/^\s*(\d{6})\s*$/m)?.[1] ?? '';
    await page.getByTestId('field-code').fill(code);
    await page.locator('[type="submit"]').click();
    await page.waitForURL((url) => !url.pathname.startsWith('/auth'));
  });

// The admin opens the user's profile: no menu to enable the given methods
const expectNoEnableForAdmin = (browser: Browser, user: User, testIds: string[]) =>
  test.step('An admin viewing the profile cannot enable the method', async () => {
    await asAdmin(browser, async (page) => {
      await page.goto(routes.base + routes.profile + user.username);
      for (const testId of testIds) {
        const row = page.getByTestId(testId);
        await row.waitFor();
        await expect(row.locator('.icon-button')).toHaveCount(0);
      }
      for (const testId of ['enable-totp', 'enable-email', 'add-passkey']) {
        await expect(page.getByTestId(testId)).toHaveCount(0);
      }
    });
  });

// The method's status, as the admin sees it on the user's profile
const expectRowStatus = async (
  browser: Browser,
  user: User,
  testId: string,
  status: string,
) =>
  test.step(`The admin sees ${testId} as ${status}`, async () => {
    await asAdmin(browser, async (page) => {
      await page.goto(routes.base + routes.profile + user.username);
      await expect(page.getByTestId(testId)).toContainText(status);
    });
  });

const expectPasskeyListed = (browser: Browser, user: User, name: string) =>
  test.step(`The admin sees passkey ${name}`, async () => {
    await asAdmin(browser, async (page) => {
      await page.goto(routes.base + routes.profile + user.username);
      await page.getByTestId('passkeys-header').waitFor();
      await expect(page.getByTestId('passkeys-empty')).toHaveCount(0);
      await expect(page.getByText(name, { exact: true })).toBeVisible();
    });
  });

// The event, for the user, in core and on the Activity log page (read by the admin)
const expectEvent = async (
  page: Page,
  request: APIRequestContext,
  event: string,
  user: User,
) =>
  test.step(`Activity log: ${event}`, async () => {
    expect(
      await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
    ).toBe(200);
    const expected = { event, username: user.username };
    await expectActivityEvent(request, expected);
    await asAdmin(page.context().browser() as Browser, (adminPage) =>
      expectActivityRow(adminPage, expected),
    );
  });

const asAdmin = async (browser: Browser, action: (page: Page) => Promise<void>) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await waitForBase(page);
  await loginBasic(page, defaultUserAdmin);
  await action(page);
  await context.close();
};
