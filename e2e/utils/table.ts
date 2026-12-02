import { expect, type Locator, type Page } from '@playwright/test';

export type TableEmptyStateVariant = 'no-data' | 'search' | 'filters' | 'search-filters';

export const getTable = (page: Page, testId?: string): Locator =>
  testId ? page.getByTestId(testId) : page.locator('.table-layout');

export const getTableSearch = (table: Locator): Locator =>
  table.locator('.table-layout-top input[type="search"]');

export const searchTable = async (table: Locator, query: string): Promise<void> => {
  await getTableSearch(table).fill(query);
};

export const getRows = (table: Locator): Locator => table.locator('.virtual-row');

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
