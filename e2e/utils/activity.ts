import { APIRequestContext, expect, Page } from '@playwright/test';
import { readFileSync } from 'fs';
import path from 'path';

import { routes, testsConfig } from '../config';
import { getRows, getTable } from './table';

// Checks of the activity log. Events are named by core's keys, e.g. `user_disabled`;
// the label the UI shows ("User disabled") is read from the web app's messages, so a
// renamed label needs no change here.
//
// expectActivityEvent asks core's API: exact, and not limited to what the table renders.
// expectActivityRow checks the Activity log page shows the event with its label.

export type ActivityEntry = {
  id: number;
  timestamp: string;
  event: string;
  // the user who did it (for `user_disabled`, the admin); the subject is in `description`
  username: string;
  location: string | null;
  module: string;
  description: string | null;
  device: string;
  ip: string;
};

export type ExpectedActivity = {
  event: string;
  username?: string;
  location?: string;
  // a string must match the whole description
  description?: string | RegExp;
};

const messagesPath = path.resolve(
  __dirname,
  '..',
  '..',
  'web',
  'messages',
  'en',
  'activity.json',
);

export const activityLabel = (event: string): string => {
  const messages: Record<string, string> = JSON.parse(readFileSync(messagesPath, 'utf8'));
  const label = messages[`activity_event_${event}`];
  if (!label) {
    throw new Error(`No UI label for activity event "${event}" in ${messagesPath}`);
  }
  return label;
};

const matches = (entry: ActivityEntry, expected: ExpectedActivity): boolean =>
  entry.event === expected.event &&
  (expected.username === undefined || entry.username === expected.username) &&
  (expected.location === undefined || entry.location === expected.location) &&
  (expected.description === undefined ||
    (typeof expected.description === 'string'
      ? entry.description === expected.description
      : expected.description.test(entry.description ?? '')));

// `api` must be logged in as an admin.
export const apiGetActivity = async (
  api: APIRequestContext,
  event: string,
): Promise<ActivityEntry[]> => {
  const entries: ActivityEntry[] = [];
  for (let page = 1; ; page++) {
    const response = await api.get(testsConfig.CORE_BASE_URL + '/activity_log', {
      params: { event, page },
    });
    expect(response.status()).toBe(200);
    const body = await response.json();
    entries.push(...body.data);
    if (!body.pagination.next_page) return entries;
  }
};

// Wait until core has logged exactly `count` matching events.
export const expectActivityEvent = async (
  api: APIRequestContext,
  expected: ExpectedActivity,
  count = 1,
): Promise<void> => {
  await expect
    .poll(
      async () =>
        (await apiGetActivity(api, expected.event)).filter((entry) =>
          matches(entry, expected),
        ).length,
      { message: `activity events matching ${JSON.stringify(expected, replacer)}` },
    )
    .toBe(count);
};

// Wait until the Activity log page shows exactly `count` rows with the event's label and
// the given texts. The table renders only the rows on screen (newest first), so use it
// for a test's own recent events.
export const expectActivityRow = async (
  page: Page,
  expected: ExpectedActivity,
  count = 1,
): Promise<void> => {
  let rows = getRows(getTable(page, 'activity-log-table')).filter({
    has: page.getByText(activityLabel(expected.event), { exact: true }),
  });
  for (const text of [expected.username, expected.location, expected.description]) {
    if (text !== undefined) {
      rows = rows.filter({
        has: page.getByText(text, { exact: typeof text === 'string' }),
      });
    }
  }
  await expect(async () => {
    await page.goto(routes.base + routes.activity);
    await expect(rows).toHaveCount(count, { timeout: 1000 });
  }).toPass();
};

const replacer = (_key: string, value: unknown) =>
  value instanceof RegExp ? value.toString() : value;
