import { expect, test } from '@playwright/test';

import { defaultUserAdmin, routes } from '../config';
import { loginBasic } from '../utils/controllers/login';
import { createWebhook } from '../utils/controllers/webhook';
import { dockerRestart } from '../utils/docker';
import { getRow, getTable, openRowMenu } from '../utils/table';

test.describe('Test webhooks', () => {
  test.beforeEach(() => {
    dockerRestart();
  });
  const webhook_url = 'https://defguard.defguard/webhook';
  const webhook_description = 'example webhook';
  const webhook_secret = 'secret';

  test(
    'Create webhook and verify content',
    { tag: '@scenario:core-webhooks-webhook-added' },
    async ({ page, browser }) => {
      await createWebhook(browser, webhook_url, webhook_description, webhook_secret);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.webhooks, {
        waitUntil: 'load',
      });
      const webhookRow = getRow(getTable(page, 'webhooks-table'), webhook_url);
      await expect(webhookRow).toContainText(webhook_url);
      await expect(webhookRow).toContainText(webhook_description);
      await expect(webhookRow).toContainText('Active');
    },
  );

  const new_webhook_url = 'https://changed.defguard/webhook';
  const new_webhook_description = 'changed webhook';

  test(
    'Create, modify webhook and verify content',
    { tag: '@scenario:core-webhooks-webhook-modified' },
    async ({ page, browser }, testInfo) => {
      await createWebhook(browser, webhook_url, webhook_description, 'secret');
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.webhooks, {
        waitUntil: 'load',
      });
      const webhookRow = getRow(getTable(page, 'webhooks-table'), webhook_url);
      await expect(webhookRow).toContainText(webhook_url);
      await expect(webhookRow).toContainText(webhook_description);
      await expect(webhookRow).toContainText('Active');
      await openRowMenu(webhookRow);
      await page.getByTestId('edit').click();

      await page.getByTestId('field-url').fill(new_webhook_url);
      await page.getByTestId('field-description').fill(new_webhook_description);
      const responsePromise = page.waitForResponse('**/webhook/**');
      await page.getByTestId('submit').click();
      await responsePromise;
      await page.goto(routes.base + routes.webhooks, {
        waitUntil: 'load',
      });

      const new_webhookRow = getRow(getTable(page, 'webhooks-table'), new_webhook_url);
      await expect(new_webhookRow).toContainText(new_webhook_url);
      await expect(new_webhookRow).toContainText(new_webhook_description);
      await expect(new_webhookRow).toContainText('Active');
      // TEMPORARY (gather-test-results): fails on the first attempt only, so CI
      // retries it and it ends flaky. Remove after testing e2e results gathering.
      expect(
        testInfo.retry,
        'TEMPORARY: deliberately flaky, to test e2e results gathering',
      ).toBeGreaterThan(0);
    },
  );

  test(
    'Create webhook, change state and verify content',
    { tag: '@scenario:core-webhooks-webhook-state-changed' },
    async ({ page, browser }) => {
      // TEMPORARY (gather-test-results): remove after testing e2e results gathering.
      test.skip(true, 'TEMPORARY: deliberately skipped, to test e2e results gathering');
      await createWebhook(browser, webhook_url, webhook_description, webhook_secret);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.webhooks, {
        waitUntil: 'load',
      });
      const webhookRow = getRow(getTable(page, 'webhooks-table'), webhook_url);
      await expect(webhookRow).toContainText(webhook_url);
      await expect(webhookRow).toContainText(webhook_description);
      await expect(webhookRow).toContainText('Active');

      await openRowMenu(webhookRow);
      await page.getByTestId('change-state').click();
      await expect(webhookRow).toContainText(webhook_url);
      await expect(webhookRow).toContainText(webhook_description);
      await expect(webhookRow).toContainText('Disabled');

      await openRowMenu(webhookRow);
      await page.getByTestId('change-state').click();
      await expect(webhookRow).toContainText(webhook_url);
      await expect(webhookRow).toContainText(webhook_description);
      await expect(webhookRow).toContainText('Active');
    },
  );
  test(
    'Create webhook and delete it',
    { tag: '@scenario:core-webhooks-webhook-removed' },
    async ({ page, browser }) => {
      await createWebhook(browser, webhook_url, webhook_description, webhook_secret);
      await loginBasic(page, defaultUserAdmin);
      await page.goto(routes.base + routes.webhooks, {
        waitUntil: 'load',
      });
      const webhookRow = getRow(getTable(page, 'webhooks-table'), webhook_url);
      await expect(webhookRow).toContainText(webhook_url);
      await expect(webhookRow).toContainText(webhook_description);
      await expect(webhookRow).toContainText('Active');
      // TEMPORARY (gather-test-results): a deliberately wrong expectation, so the test
      // fails. Remove after testing e2e results gathering.
      await expect(
        webhookRow,
        'TEMPORARY: deliberate failure, to test e2e results gathering',
      ).toContainText('Deleted', { timeout: 2000 });
      await openRowMenu(webhookRow);
      await page.getByTestId('delete').click();
      await page.locator('button[data-variant="critical"]').click();

      await expect(webhookRow).not.toBeVisible();
    },
  );
});
