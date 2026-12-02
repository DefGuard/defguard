import { Browser } from 'playwright';

import { defaultUserAdmin, routes } from '../../../config';
import { getPageClipboard } from '../../getPageClipboard';
import { getRow, getRows, getTable, openRowMenu } from '../../table';
import { waitForBase } from '../../waitForBase';
import { loginBasic } from '../login';

export const copyOpenIdClientId = async (browser: Browser, clientId: number) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await waitForBase(page);
  await loginBasic(page, defaultUserAdmin);
  await page.goto(routes.base + routes.openid_apps, { waitUntil: 'load' });
  const deviceRow = getRows(getTable(page, 'openid-table')).nth(clientId - 1);
  await openRowMenu(deviceRow);
  await page.getByTestId('copy-id').click();
  const id = await getPageClipboard(page);
  await context.close();
  return id;
};

export const copyOpenIdClientIdAndSecret = async (
  browser: Browser,
  clientName: string,
) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await waitForBase(page);
  await loginBasic(page, defaultUserAdmin);
  await page.goto(routes.base + routes.openid_apps, { waitUntil: 'load' });
  const userRow = getRow(getTable(page, 'openid-table'), clientName);
  await openRowMenu(userRow);
  await page.getByTestId('copy-id').click();
  const id = await getPageClipboard(page);

  await openRowMenu(userRow);
  await page.getByTestId('copy-secret').click();

  const secret = await getPageClipboard(page);

  await context.close();
  return [id, secret];
};
