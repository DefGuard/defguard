import { expect, Locator, Page, test } from '@playwright/test';

import { defaultUserAdmin, routes, testsConfig, testUserTemplate } from '../config';
import { expectActivityEvent, expectActivityRow } from '../utils/activity';
import {
  apiEnrollmentActivateUser,
  apiEnrollmentCreateDevice,
  apiEnrollmentStart,
} from '../utils/api/enrollment';
import { apiClearMailbox, apiWaitForMail } from '../utils/api/mailpit';
import { apiCreateUser, apiLogin } from '../utils/api/users';
import { createUser } from '../utils/controllers/createUser';
import { createUserEnrollment } from '../utils/controllers/enrollment';
import { createGroup } from '../utils/controllers/groups';
import { loginBasic } from '../utils/controllers/login';
import { setupSMTP } from '../utils/controllers/settings';
import { dockerRestart } from '../utils/docker';
import { step } from '../utils/step';
import {
  expectEmptyState,
  getCell,
  getRow,
  getTable,
  openRowMenu,
  searchRow,
  toggleRowSelection,
} from '../utils/table';
import { waitForBase } from '../utils/waitForBase';

test.describe('Test users bulk actions', () => {
  test.beforeEach(() => dockerRestart());

  test(
    'Bulk disable users',
    { tag: '@scenario:core-users-users-bulk-disabled-enabled-deleted' },
    async ({ page }) => {
      const testUser = { ...testUserTemplate, username: 'testuserfirst' };
      const testUser2 = {
        ...testUserTemplate,
        username: 'testusersecond',
        mail: 'test2@test.com',
        phone: '9087654321',
      };

      await waitForBase(page);
      await loginBasic(page, defaultUserAdmin);
      await apiCreateUser(page, testUser);
      await apiCreateUser(page, testUser2);
      await page.goto(routes.base + routes.identity.users);

      const firstUser = getRow(getTable(page, 'users-table'), testUser.username);
      const secondUser = getRow(getTable(page, 'users-table'), testUser2.username);
      await toggleRowSelection(firstUser);
      await toggleRowSelection(secondUser);

      await page.getByTestId('users-bulk-actions').click();
      await page.getByTestId('users-bulk-disable').click();
      await page
        .locator('.modal')
        .getByRole('button', { name: 'Disable', exact: true })
        .click();
      await page.locator('.modal').waitFor({ state: 'hidden' });

      await expect(firstUser).toContainText('Disabled');
      await expect(secondUser).toContainText('Disabled');
    },
  );

  test(
    'Bulk enable users',
    { tag: '@scenario:core-users-users-bulk-disabled-enabled-deleted' },
    async ({ page }) => {
      const testUser = { ...testUserTemplate, username: 'testuserfirst' };
      const testUser2 = {
        ...testUserTemplate,
        username: 'testusersecond',
        mail: 'test2@test.com',
        phone: '9087654321',
      };

      await waitForBase(page);
      await loginBasic(page, defaultUserAdmin);
      await apiCreateUser(page, testUser);
      await apiCreateUser(page, testUser2);
      await page.goto(routes.base + routes.identity.users);

      const firstUser = getRow(getTable(page, 'users-table'), testUser.username);
      const secondUser = getRow(getTable(page, 'users-table'), testUser2.username);

      await toggleRowSelection(firstUser);
      await toggleRowSelection(secondUser);
      await page.getByTestId('users-bulk-actions').click();
      await page.getByTestId('users-bulk-disable').click();
      await page
        .locator('.modal')
        .getByRole('button', { name: 'Disable', exact: true })
        .click();
      await page.locator('.modal').waitFor({ state: 'hidden' });
      await expect(firstUser).toContainText('Disabled');
      await expect(secondUser).toContainText('Disabled');

      // row selection persists across bulk actions, re-clicking checkboxes would deselect
      await page.getByTestId('users-bulk-actions').click();
      await page.getByTestId('users-bulk-enable').click();
      await page
        .locator('.modal')
        .getByRole('button', { name: 'Enable', exact: true })
        .click();
      await page.locator('.modal').waitFor({ state: 'hidden' });

      await expect(firstUser).toContainText('Active');
      await expect(secondUser).toContainText('Active');
    },
  );

  test(
    'Bulk delete users',
    { tag: '@scenario:core-users-users-bulk-disabled-enabled-deleted' },
    async ({ page }) => {
      const testUser = { ...testUserTemplate, username: 'testuserfirst' };
      const testUser2 = {
        ...testUserTemplate,
        username: 'testusersecond',
        mail: 'test2@test.com',
        phone: '9087654321',
      };

      await waitForBase(page);
      await loginBasic(page, defaultUserAdmin);
      await apiCreateUser(page, testUser);
      await apiCreateUser(page, testUser2);
      await page.goto(routes.base + routes.identity.users);

      const firstUser = getRow(getTable(page, 'users-table'), testUser.username);
      const secondUser = getRow(getTable(page, 'users-table'), testUser2.username);
      await expect(firstUser).toBeVisible();
      await expect(secondUser).toBeVisible();

      await toggleRowSelection(firstUser);
      await toggleRowSelection(secondUser);
      await page.getByTestId('users-bulk-actions').click();
      await page.getByTestId('users-bulk-delete').click();
      await page
        .locator('.modal')
        .getByRole('button', { name: 'Delete', exact: true })
        .click();
      await page.locator('.modal').waitFor({ state: 'hidden' });

      await expect(firstUser).toHaveCount(0);
      await expect(secondUser).toHaveCount(0);
    },
  );

  test('Delete single user', async ({ page, request }) => {
    const testUser = { ...testUserTemplate, username: 'testuserfirst' };

    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await apiCreateUser(page, testUser);
    expect(await apiLogin(request, testUser.username, testUser.password)).toBe(200);
    await page.goto(routes.base + routes.identity.users);

    const userRow = getRow(getTable(page, 'users-table'), testUser.username);
    await openRowMenu(userRow);
    await page.locator('.menu').getByText('Delete account', { exact: true }).click();
    await page
      .locator('.modal')
      .getByRole('button', { name: 'Delete account', exact: true })
      .click();
    await page.locator('.modal').waitFor({ state: 'hidden' });

    await expect(userRow).toHaveCount(0);
    expect(await apiLogin(request, testUser.username, testUser.password)).toBe(401);
  });

  test('Edit user details', async ({ page }) => {
    const testUser = { ...testUserTemplate, username: 'testuserfirst' };
    const updated = {
      username: 'testuseredited',
      mail: 'edited@test.com',
      firstName: 'Edited first',
      lastName: 'Edited last',
      phone: '555444333',
    };

    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await apiCreateUser(page, testUser);
    await page.goto(routes.base + routes.identity.users);

    const userRow = getRow(getTable(page, 'users-table'), testUser.username);
    await openRowMenu(userRow);
    await page.locator('.menu').getByText('Edit details', { exact: true }).click();
    const modal = page.locator('#edit-user-modal');
    await modal.waitFor({ state: 'visible' });
    await modal.getByTestId('field-username').fill(updated.username);
    await modal.getByTestId('field-email').fill(updated.mail);
    await modal.getByTestId('field-first_name').fill(updated.firstName);
    await modal.getByTestId('field-last_name').fill(updated.lastName);
    await modal.getByTestId('field-phone').fill(updated.phone);
    const responsePromise = page.waitForResponse(
      (resp) =>
        resp.url().endsWith(`/user/${testUser.username}`) &&
        resp.request().method() === 'PUT',
    );
    await modal.getByRole('button', { name: 'Save changes', exact: true }).click();
    expect((await responsePromise).status()).toBe(200);
    await modal.waitFor({ state: 'hidden' });

    await page.reload();
    await expect(getRow(getTable(page, 'users-table'), updated.username)).toBeVisible();
    await expect(getRow(getTable(page, 'users-table'), testUser.username)).toHaveCount(0);

    await page.goto(routes.base + routes.profile + updated.username + routes.tab.details);
    const card = page.locator('#general-card');
    await expect(card.getByTestId('field-username')).toHaveValue(updated.username);
    await expect(card.getByTestId('field-email')).toHaveValue(updated.mail);
    await expect(card.getByTestId('field-first_name')).toHaveValue(updated.firstName);
    await expect(card.getByTestId('field-last_name')).toHaveValue(updated.lastName);
    await expect(card.getByTestId('field-phone')).toHaveValue(updated.phone);
  });

  test('Add new device for enrolled user', async ({ page, browser, request }) => {
    const testUser = { ...testUserTemplate, username: 'testuserfirst' };
    const devicePubkey = 'DwcCqbwTEvI4erU8RrTUg3fRILhBVzy3rrTqEPGYKIA=';

    await waitForBase(page);
    const { token: activationToken } = await createUserEnrollment(browser, testUser);
    await apiEnrollmentStart(request, activationToken);
    await apiEnrollmentActivateUser(request, testUser.password, testUser.phone);

    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.identity.users);
    const userRow = getRow(getTable(page, 'users-table'), testUser.username);
    await expect(userRow).toContainText('Enrolled');
    await openRowMenu(userRow);
    await page.locator('.menu').getByText('Add new device', { exact: true }).click();
    const modal = page.locator('#add-new-device-modal');
    await modal.waitFor({ state: 'visible' });
    await modal.getByTestId('add-new-device-manually').click();
    await modal.getByRole('button', { name: 'Submit', exact: true }).click();

    const deliveryStep = modal.locator('#add-new-device-delivery-step');
    await deliveryStep.waitFor({ state: 'visible' });
    const deviceToken = await deliveryStep
      .locator('.copy-field .track p')
      .nth(1)
      .textContent();
    expect(deviceToken).toBeTruthy();
    await deliveryStep.getByRole('button', { name: 'Close', exact: true }).click();

    await apiEnrollmentCreateDevice(request, deviceToken as string, {
      name: 'enrolled device',
      pubkey: devicePubkey,
    });

    await page.goto(
      routes.base + routes.profile + testUser.username + routes.tab.devices,
    );
    await expect(page.getByText('enrolled device', { exact: true })).toBeVisible();
  });

  test('Initiate self-enrollment for not enrolled user', async ({
    page,
    browser,
    request,
  }) => {
    const testUser = { ...testUserTemplate, username: 'pendinguser' };
    await setupSMTP(browser);
    const { token: firstToken } = await createUserEnrollment(browser, testUser);
    await waitForBase(page);
    await loginBasic(page, defaultUserAdmin);
    await page.goto(routes.base + routes.identity.users);

    await openRowMenu(getRow(getTable(page, 'users-table'), defaultUserAdmin.username));
    await expect(page.locator('.menu')).toBeVisible();
    await expect(
      page.locator('.menu').getByText('Initiate self-enrollment', { exact: true }),
    ).toHaveCount(0);
    await page.keyboard.press('Escape');

    const row = getRow(getTable(page, 'users-table'), testUser.username);
    await openRowMenu(row);
    const initiateEnrollment = page
      .locator('.menu')
      .getByText('Initiate self-enrollment', { exact: true });
    await expect(initiateEnrollment).toBeVisible();
    await expect(
      page.locator('.menu').getByText('Add new device', { exact: true }),
    ).toHaveCount(0);
    await initiateEnrollment.click();

    const modal = page.locator('#enrollment-token-modal');
    await expect(modal).toContainText('Initiate self-enrollment for user');
    await expect(modal).toContainText(
      'Provide the user with their token and URL in a convenient manner so they can ' +
        'complete the enrollment process independently.',
    );
    await expect(modal.getByTestId('activation-url-field')).toContainText(
      testsConfig.ENROLLMENT_URL,
    );
    const tokenField = modal.getByTestId('activation-token-field');
    await expect(tokenField).not.toBeEmpty();
    const token = (await tokenField.textContent()) ?? '';
    expect(token).not.toBe(firstToken);
    await expect(modal.getByRole('button', { name: 'Close' })).toBeVisible();
    await expect(modal.getByTestId('field-email')).toBeHidden();

    await apiClearMailbox(request);
    await modal
      .locator('.checkbox', { hasText: 'Send enrollment details to user by email' })
      .click();
    await expect(modal.getByTestId('field-email')).toHaveValue(testUser.mail);
    await expect(modal.getByRole('button', { name: 'Close' })).toHaveCount(0);
    await modal.getByRole('button', { name: 'Send email' }).click();
    await expect(page.getByText('Enrollment email sent successfully')).toBeVisible();
    await expect(modal).toBeHidden();

    const mail = await apiWaitForMail(request, testUser.mail);
    expect(mail.Subject).toBe('Defguard: User enrollment');
    expect(mail.Text).toContain(`URL: ${testsConfig.ENROLLMENT_URL}/`);
    const mailToken = mail.Text.split('Token: ')[1].split('\n')[0].trim();
    const enrollment = await apiEnrollmentStart(request, mailToken);
    expect(enrollment.user.login).toBe(testUser.username);
  });
});

test.describe('Users', () => {
  test.beforeEach(() => dockerRestart());

  // Scenario: scenarios/core/users/edit-user-groups.md
  test(
    'User: edit groups',
    { tag: '@scenario:core-users-edit-user-groups' },
    async ({ page, browser, request }) => {
      const user = { ...testUserTemplate, username: 'test' };
      const groups = ['admin', 'alpha-team', 'beta-team', 'gamma-ops'];
      for (const group of groups.slice(1)) {
        await createGroup(browser, group);
      }
      await createUser(browser, user);

      await step("Steps 1-4: the user's row menu → Edit groups");
      await waitForBase(page);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.identity.users);
      const table = getTable(page, 'users-table');
      // a short list: the row is on screen without searching
      let row = getRow(table, user.mail);
      await openRowMenu(row);
      await page.getByTestId('edit-groups').click();

      await step('The dialog lists every group, unselected');
      const modal = page.locator('.modal').filter({ hasText: 'Edit user groups' });
      await expect(modal).toBeVisible();
      const items = modal.locator('.items-box .item');
      await expect(items).toHaveText(groups);
      for (const group of groups) {
        await expect(groupCheckbox(modal, group)).toHaveAttribute('data-active', 'false');
      }
      // nothing selected yet: "Show selected only" is off and disabled
      const selectedOnly = modal.locator('.toggle', { hasText: 'Show selected only' });
      await expect(selectedOnly).toHaveAttribute('aria-disabled', 'true');

      await step('Step 5: the search narrows the list');
      const search = modal.getByPlaceholder('Filter/Search');
      await search.fill('team');
      await expect(items).toHaveText(['alpha-team', 'beta-team']);
      await search.fill('');
      await expect(items).toHaveText(groups);

      await step('Step 6: each checkbox toggles on its own');
      await groupCheckbox(modal, 'alpha-team').click();
      await groupCheckbox(modal, 'gamma-ops').click();
      await expect(groupCheckbox(modal, 'alpha-team')).toHaveAttribute(
        'data-active',
        'true',
      );
      await expect(groupCheckbox(modal, 'gamma-ops')).toHaveAttribute(
        'data-active',
        'true',
      );
      await expect(groupCheckbox(modal, 'beta-team')).toHaveAttribute(
        'data-active',
        'false',
      );
      await groupCheckbox(modal, 'gamma-ops').click();
      await expect(groupCheckbox(modal, 'gamma-ops')).toHaveAttribute(
        'data-active',
        'false',
      );
      await expect(groupCheckbox(modal, 'alpha-team')).toHaveAttribute(
        'data-active',
        'true',
      );

      await step('Step 8: "Show selected only" lists only the selected groups');
      await expect(selectedOnly).toHaveAttribute('aria-disabled', 'false');
      await selectedOnly.click();
      await expect(items).toHaveText(['alpha-team']);
      await selectedOnly.click();
      await expect(items).toHaveText(groups);

      await step('Step 7: "Select all" selects every group; then leave "admin" out');
      await modal.locator('.actions .checkbox', { hasText: 'Select all' }).click();
      for (const group of groups) {
        await expect(groupCheckbox(modal, group)).toHaveAttribute('data-active', 'true');
      }
      await groupCheckbox(modal, 'admin').click();
      await expect(groupCheckbox(modal, 'admin')).toHaveAttribute('data-active', 'false');

      await step(
        'Step 9: Submit → the dialog closes and the Groups column shows the groups',
      );
      await modal.getByRole('button', { name: 'Submit' }).click();
      await expect(modal).toBeHidden();
      const groupsCell = await getCell(table, row, 'Groups');
      for (const group of ['alpha-team', 'beta-team', 'gamma-ops']) {
        await expect(groupsCell).toContainText(group);
      }
      await expect(groupsCell).not.toContainText('admin');
      // saved: still there after a full page reload, and the dialog shows the same
      // selection
      await page.reload();
      row = await searchRow(table, user.mail);
      const groupsCellAfterReload = await getCell(table, row, 'Groups');
      for (const group of ['alpha-team', 'beta-team', 'gamma-ops']) {
        await expect(groupsCellAfterReload).toContainText(group);
      }
      await openRowMenu(row);
      await page.getByTestId('edit-groups').click();
      await expect(groupCheckbox(modal, 'admin')).toHaveAttribute('data-active', 'false');
      for (const group of ['alpha-team', 'beta-team', 'gamma-ops']) {
        await expect(groupCheckbox(modal, group)).toHaveAttribute('data-active', 'true');
      }

      await step('User groups modified event');
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);
      const event = {
        event: 'user_groups_modified',
        username: defaultUserAdmin.username,
        description: new RegExp(
          `^User groups modified! User:${user.username} Before: \\[\\] ` +
            'After \\["alpha-team", "beta-team", "gamma-ops"\\]$',
        ),
      };
      await expectActivityEvent(request, event);
      await expectActivityRow(page, event);
    },
  );

  // Scenario: scenarios/core/users/user-added.md
  test(
    'User: add manually',
    { tag: '@scenario:core-users-user-added' },
    async ({ page, browser, request }) => {
      const user = {
        ...testUserTemplate,
        username: 'newuser',
        mail: 'newuser@example.com',
      };
      await createGroup(browser, 'alpha-team');

      await step('Steps 1-3');
      await waitForBase(page);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.identity.users);
      const table = getTable(page, 'users-table');
      const form = await openAddUserForm(page);

      await step('Step 4: login preferences and account information');
      await fillAddUserForm(form, user);
      // Step 5: assign the user to a group
      await form.locator('.checkbox', { hasText: 'Assign user to group(s)' }).click();
      // Step 6: Add user, then the group step
      await form.getByTestId('add-user-submit').click();
      await expect(form).toContainText('Assign user to group(s)');
      await form.locator('.item', { hasText: 'alpha-team' }).locator('.checkbox').click();
      await form.getByRole('button', { name: 'Submit', exact: true }).click();
      await expect(form).toBeHidden();

      await step(
        'The new user is in the list at once (a short list: on screen without ' +
          'searching), the search finds them, and they are still there after a full ' +
          'page reload',
      );
      await expectUserRow(table, getRow(table, user.mail), user, 'alpha-team');
      await expectUserRow(
        table,
        await searchRow(table, user.username),
        user,
        'alpha-team',
      );
      await page.reload();
      await expectUserRow(table, await searchRow(table, user.mail), user, 'alpha-team');

      await step('Step 7: the same username, and the same email, are rejected');
      const again = await openAddUserForm(page);
      await fillAddUserForm(again, { ...user, mail: 'other@example.com' });
      await again.getByTestId('add-user-submit').click();
      await expect(again).toContainText('Username is already in use');
      await again.getByTestId('field-username').fill('otheruser');
      await again.getByTestId('field-email').fill(user.mail);
      await again.getByTestId('add-user-submit').click();
      await expect(again).toContainText('Email is already in use');
      await expect(again).toBeVisible();
      await page.keyboard.press('Escape');
      // neither attempt added a user: one user with that email, none called otheruser
      await page.reload();
      await expect(await searchRow(table, user.mail)).toHaveCount(1);
      await searchRow(table, 'otheruser');
      await expectEmptyState(table, 'search');

      await step('User added event');
      expect(
        await apiLogin(request, defaultUserAdmin.username, defaultUserAdmin.password),
      ).toBe(200);
      const event = {
        event: 'user_added',
        username: defaultUserAdmin.username,
        description: `Added user ${user.username} with email ${user.mail} and self-enrollment disabled`,
      };
      await expectActivityEvent(request, event);
      await expectActivityRow(page, event);

      await step('Step 8: the new user can log in with the given password');
      await page.context().clearCookies();
      await loginBasic(page, user);
      await expect(page).toHaveURL(
        routes.base + routes.profile + user.username + routes.tab.details,
      );
    },
  );
});

// Exactly one row for the user, with their details and group
const expectUserRow = async (
  table: Locator,
  row: Locator,
  user: typeof testUserTemplate,
  group: string,
) => {
  await expect(row).toHaveCount(1);
  await expect(row).toContainText(`${user.firstName} ${user.lastName}`);
  await expect(await getCell(table, row, 'Login')).toHaveText(user.username);
  await expect(await getCell(table, row, 'Email')).toHaveText(user.mail);
  await expect(await getCell(table, row, 'Groups')).toContainText(group);
};

const groupCheckbox = (modal: Locator, group: string) =>
  modal.locator('.items-box .item', { hasText: group }).locator('.track');

const openAddUserForm = async (page: Page) => {
  await page.getByTestId('add-user').click();
  await page.getByTestId('add-user-manually').click();
  const form = page.locator('#add-user-modal');
  await form.getByTestId('field-username').waitFor();
  return form;
};

const fillAddUserForm = async (form: Locator, user: typeof testUserTemplate) => {
  await form.getByTestId('field-username').fill(user.username);
  await form.getByTestId('field-email').fill(user.mail);
  await form.getByTestId('field-password').fill(user.password);
  await form.getByTestId('field-first_name').fill(user.firstName);
  await form.getByTestId('field-last_name').fill(user.lastName);
  await form.getByTestId('field-phone').fill(user.phone);
};
