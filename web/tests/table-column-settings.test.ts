import { describe, expect, it } from 'vitest';
import {
  getSettingsColumnLock,
  isDefaultSettingsColumns,
  orderSettingsColumns,
  toggleSettingsColumn,
} from '../src/shared/components/table/TableSettingsModal/helpers';
import {
  type TableSettingsColumn,
  TableSettingsColumnLock,
} from '../src/shared/components/table/TableSettingsModal/types';
import {
  type FlexCandidate,
  resolveFlexColumnIds,
} from '../src/shared/defguard-ui/components/table/utils/resolveFlexColumnIds';

const candidate = (
  id: string,
  overrides: Partial<FlexCandidate> = {},
): FlexCandidate => ({
  id,
  visible: true,
  flex: false,
  locked: false,
  ...overrides,
});

const settingsColumn = (
  id: string,
  overrides: Partial<TableSettingsColumn> = {},
): TableSettingsColumn => ({
  id,
  label: id,
  visible: true,
  canHide: true,
  ...overrides,
});

describe('resolveFlexColumnIds', () => {
  it('keeps visible flex columns', () => {
    expect(
      resolveFlexColumnIds([
        candidate('name', { flex: true }),
        candidate('email'),
        candidate('edit', { locked: true }),
      ]),
    ).toEqual(['name']);
  });

  it('does not reassign flex while one flex column is still visible', () => {
    expect(
      resolveFlexColumnIds([
        candidate('name', { flex: true, visible: false }),
        candidate('description', { flex: true }),
      ]),
    ).toEqual(['description']);
  });

  it('hands flex of a hidden column to the following visible column', () => {
    expect(
      resolveFlexColumnIds([
        candidate('name', { flex: true, visible: false }),
        candidate('status', { visible: false }),
        candidate('email'),
        candidate('edit', { locked: true }),
      ]),
    ).toEqual(['email']);
  });

  it('prefers the following column on a tie', () => {
    expect(
      resolveFlexColumnIds([
        candidate('status'),
        candidate('name', { flex: true, visible: false }),
        candidate('email'),
      ]),
    ).toEqual(['email']);
  });

  it('falls back to the preceding column and skips locked columns', () => {
    expect(
      resolveFlexColumnIds([
        candidate('status'),
        candidate('email', { visible: false }),
        candidate('description', { flex: true, visible: false }),
        candidate('fill', { locked: true }),
      ]),
    ).toEqual(['status']);
  });

  it('returns nothing when only locked columns are visible', () => {
    expect(
      resolveFlexColumnIds([
        candidate('name', { flex: true, visible: false }),
        candidate('edit', { locked: true }),
      ]),
    ).toEqual([]);
  });
});

describe('table settings column helpers', () => {
  it('reorders columns by id', () => {
    const columns = [settingsColumn('a'), settingsColumn('b'), settingsColumn('c')];
    expect(orderSettingsColumns(columns, ['c', 'a', 'b']).map(({ id }) => id)).toEqual([
      'c',
      'a',
      'b',
    ]);
  });

  it('toggles a column visibility', () => {
    const columns = [settingsColumn('a'), settingsColumn('b')];
    expect(toggleSettingsColumn(columns, 'a')).toEqual([
      settingsColumn('a', { visible: false }),
      settingsColumn('b'),
    ]);
  });

  it('keeps the last visible column visible', () => {
    const columns = [settingsColumn('a'), settingsColumn('b', { visible: false })];
    expect(getSettingsColumnLock(columns, columns[0])).toBe(
      TableSettingsColumnLock.LastVisible,
    );
    expect(toggleSettingsColumn(columns, 'a')).toBe(columns);
  });

  it('lets a hidden column be shown again', () => {
    const columns = [settingsColumn('a'), settingsColumn('b', { visible: false })];
    expect(getSettingsColumnLock(columns, columns[1])).toBeNull();
  });

  it('does not hide a column that cannot be hidden', () => {
    const columns = [settingsColumn('a', { canHide: false }), settingsColumn('b')];
    expect(getSettingsColumnLock(columns, columns[0])).toBe(
      TableSettingsColumnLock.NotHideable,
    );
    expect(toggleSettingsColumn(columns, 'a')).toBe(columns);
  });

  it('treats definition order with every column visible as default', () => {
    const columns = [settingsColumn('a'), settingsColumn('b')];
    expect(isDefaultSettingsColumns(columns, ['a', 'b', 'edit'])).toBe(true);
  });

  it('detects reordered columns', () => {
    const columns = [settingsColumn('b'), settingsColumn('a')];
    expect(isDefaultSettingsColumns(columns, ['a', 'b', 'edit'])).toBe(false);
  });

  it('detects hidden columns', () => {
    const columns = [settingsColumn('a'), settingsColumn('b', { visible: false })];
    expect(isDefaultSettingsColumns(columns, ['a', 'b', 'edit'])).toBe(false);
  });
});
