import { expect, type Locator, type Page } from '@playwright/test';

export type TableEmptyStateVariant = 'no-data' | 'search' | 'filters' | 'search-filters';

export const getTable = (page: Page, testId?: string): Locator =>
  testId ? page.getByTestId(testId) : page.locator('.table-layout');

export const getTableSearch = (table: Locator): Locator =>
  table.locator('.table-layout-top input');

export const searchTable = async (table: Locator, query: string): Promise<void> => {
  await getTableSearch(table).fill(query);
};

export const getRows = (table: Locator): Locator => table.locator('.virtual-row');

// The table renders only the rows on screen. Search for the row first, so it is found
// however long the list is.
export const searchRow = async (table: Locator, query: string): Promise<Locator> => {
  await searchTable(table, query);
  return getRows(table).filter({ hasText: query });
};

export const getRow = (table: Locator, text: string): Locator =>
  getRows(table).filter({ hasText: text });

// header and body rows render the same direct children in the same order (select, expand, visible columns)
export const getCell = async (
  table: Locator,
  row: Locator,
  header: string,
): Promise<Locator> => {
  const headerCells = table.locator('.table-header > .cells > *');
  await headerCells.first().waitFor();
  const headers = (await headerCells.allInnerTexts()).map((text) => text.trim());
  const index = headers.indexOf(header);
  if (index === -1) {
    throw new Error(`Unknown column "${header}", visible: ${headers.join(', ')}`);
  }
  return row.locator(':scope > .table-row-container > *').nth(index);
};

export const getColumnFilterButton = (table: Locator, header: string): Locator =>
  table.locator('.table-header .header-cell', { hasText: header }).locator('.filter-btn');

export const openRowMenu = async (row: Locator): Promise<void> => {
  await row.locator(':scope > .table-row-container > .edit-cell .icon-button').click();
};

export const expectEmptyState = async (
  table: Locator,
  variant: TableEmptyStateVariant,
): Promise<void> => {
  await expect(table.getByTestId('table-empty-state')).toHaveAttribute(
    'data-variant',
    variant,
  );
};

export const resetTableSearch = async (table: Locator): Promise<void> => {
  await table.getByTestId('table-empty-state-reset-search').click();
};

export const resetTableFilters = async (table: Locator): Promise<void> => {
  await table.getByTestId('table-empty-state-reset-filters').click();
};

export const openTableSettings = async (table: Locator): Promise<void> => {
  await table.getByTestId('table-settings').click();
};

export const toggleRowSelection = async (row: Locator): Promise<void> => {
  await row
    .locator(':scope > .table-row-container > .table-cell .checkbox')
    .first()
    .click();
};

const tablePreferencesStorageKey = 'table-preferences';
const tablePreferencesStorageVersion = 1;

export type StoredTablePreferences = {
  revision: number;
  order?: string[];
  visibility?: Record<string, boolean>;
  sizing?: Record<string, number>;
};

export const getHeaderTexts = async (table: Locator): Promise<string[]> => {
  const headerCells = table.locator('.table-header > .cells > *');
  await headerCells.first().waitFor();
  return (await headerCells.allInnerTexts())
    .map((text) => text.trim())
    .filter((text) => text.length > 0);
};

export const getHeaderCell = (table: Locator, header: string): Locator =>
  table
    .locator('.table-header .header-cell')
    .filter({ has: table.page().getByText(header, { exact: true }) });

export const getColumnWidth = async (table: Locator, header: string): Promise<number> => {
  const box = await getHeaderCell(table, header).boundingBox();
  if (!box) throw new Error(`Column "${header}" is not rendered`);
  return box.width;
};

export const resizeColumn = async (
  table: Locator,
  header: string,
  delta: number,
): Promise<void> => {
  const page = table.page();
  const bar = getHeaderCell(table, header).locator('.resize-bar');
  await bar.hover();
  const box = await bar.boundingBox();
  if (!box) throw new Error(`Column "${header}" has no resize bar`);
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + delta, y, { steps: 10 });
  await page.mouse.up();
};

// --table-width holds the summed column sizes, the last header cell stretches visually either way
export const getTableWidths = async (
  table: Locator,
): Promise<{ columns: number; container: number }> =>
  table.locator('.table').evaluate((element) => {
    const scroll = element.querySelector('.table-scroll');
    return {
      columns: Number.parseFloat(
        getComputedStyle(element).getPropertyValue('--table-width'),
      ),
      container: scroll?.clientWidth ?? 0,
    };
  });

export const expectTableFillsWidth = async (table: Locator): Promise<void> => {
  await expect
    .poll(async () => {
      const { columns, container } = await getTableWidths(table);
      return Math.abs(columns - container);
    })
    .toBeLessThanOrEqual(2);
};

export const expectTableOverflows = async (table: Locator): Promise<void> => {
  await expect
    .poll(async () => {
      const { columns, container } = await getTableWidths(table);
      return columns - container;
    })
    .toBeGreaterThan(2);
};

export const getTableSettingsColumn = (page: Page, columnId: string): Locator =>
  page.getByTestId(`table-settings-column-${columnId}`);

export const toggleTableSettingsColumn = async (
  page: Page,
  columnId: string,
): Promise<void> => {
  await getTableSettingsColumn(page, columnId).locator('.toggle').click();
};

export const dragTableSettingsColumn = async (
  page: Page,
  columnId: string,
  targetColumnId: string,
): Promise<void> => {
  const handle = await getTableSettingsColumn(page, columnId)
    .locator('.drag-button')
    .boundingBox();
  const target = await getTableSettingsColumn(page, targetColumnId).boundingBox();
  if (!handle || !target) throw new Error('Table settings columns are not rendered');
  const x = handle.x + handle.width / 2;
  await page.mouse.move(x, handle.y + handle.height / 2);
  await page.mouse.down();
  // past the target's middle so the reorder swaps them, then settle before release
  const targetY =
    target.y + (target.y < handle.y ? target.height * 0.25 : target.height * 0.75);
  await page.mouse.move(x, targetY, { steps: 20 });
  await page.mouse.move(x, targetY + 1, { steps: 2 });
  await page.mouse.up();
};

export const closeTableSettings = async (page: Page): Promise<void> => {
  const drawer = page.locator('.drawer-modal.table-settings-modal');
  await drawer.locator('.modal-header .icon-button').click();
  await drawer.waitFor({ state: 'hidden' });
};

export const seedTablePreferences = async (
  page: Page,
  tables: Record<string, StoredTablePreferences>,
): Promise<void> => {
  await page.addInitScript(
    ({ key, value }) => {
      localStorage.setItem(key, value);
    },
    {
      key: tablePreferencesStorageKey,
      value: JSON.stringify({
        state: { tables },
        version: tablePreferencesStorageVersion,
      }),
    },
  );
};

export const getStoredTablePreferences = async (
  page: Page,
  tableId: string,
): Promise<StoredTablePreferences | undefined> =>
  page.evaluate(
    ({ key, id }) => {
      const raw = localStorage.getItem(key);
      return raw ? JSON.parse(raw).state.tables[id] : undefined;
    },
    { key: tablePreferencesStorageKey, id: tableId },
  );

export const getStoredTableSession = async (
  page: Page,
  key: string,
): Promise<Record<string, unknown> | undefined> =>
  page.evaluate((sessionKey) => {
    const raw = sessionStorage.getItem('table-session');
    return raw ? JSON.parse(raw).state.tables[sessionKey] : undefined;
  }, key);
