import { beforeEach, describe, expect, it } from 'vitest';
import {
  selectTablePreferences,
  useTablePreferencesStore,
} from '../src/shared/components/table/store/useTablePreferencesStore';
import {
  TableId,
  tablePreferencesRevision,
} from '../src/shared/components/table/tableIds';
import {
  applyPreferredSizes,
  diffColumnOrder,
  diffColumnVisibility,
  mergeColumnOrder,
  type PreferenceColumnDef,
  resolveColumnVisibility,
  sanitizeColumnFilters,
  sanitizeSorting,
} from '../src/shared/components/table/utils/tablePreferences';
import { clampResizingColumnSize } from '../src/shared/defguard-ui/components/table/utils/clampResizingColumnSize';

const column = (
  id: string,
  overrides: Partial<PreferenceColumnDef> = {},
): PreferenceColumnDef => ({ id, header: id, ...overrides });

const columns: PreferenceColumnDef[] = [
  column('name', { meta: { flex: true } }),
  column('status'),
  column('login'),
  column('email'),
  column('edit', {
    enableHiding: false,
    enableResizing: false,
    meta: { lockPosition: 'end' },
  }),
];

describe('mergeColumnOrder', () => {
  it('returns the default order without stored order', () => {
    expect(mergeColumnOrder([], columns)).toEqual([
      'name',
      'status',
      'login',
      'email',
      'edit',
    ]);
  });

  it('keeps a stored custom order', () => {
    expect(mergeColumnOrder(['email', 'login', 'status', 'name'], columns)).toEqual([
      'email',
      'login',
      'status',
      'name',
      'edit',
    ]);
  });

  it('places a new column after its default predecessor', () => {
    expect(mergeColumnOrder(['email', 'name', 'login'], columns)).toEqual([
      'email',
      'name',
      'status',
      'login',
      'edit',
    ]);
  });

  it('places a new first column at the start', () => {
    expect(mergeColumnOrder(['email', 'login', 'status'], columns)).toEqual([
      'name',
      'email',
      'login',
      'status',
      'edit',
    ]);
  });

  it('chains several new columns in their default order', () => {
    expect(mergeColumnOrder(['email', 'name'], columns)).toEqual([
      'email',
      'name',
      'status',
      'login',
      'edit',
    ]);
  });

  it('drops removed and duplicate ids and keeps locked columns last', () => {
    expect(
      mergeColumnOrder(['edit', 'removed', 'email', 'email', 'login'], columns),
    ).toEqual(['name', 'status', 'email', 'login', 'edit']);
  });
});

describe('diffColumnOrder', () => {
  it('is undefined for the default order', () => {
    expect(diffColumnOrder(['name', 'status', 'login', 'email', 'edit'], columns)).toBe(
      undefined,
    );
    expect(diffColumnOrder([], columns)).toBe(undefined);
  });

  it('stores only orderable ids of a custom order', () => {
    expect(
      diffColumnOrder(['login', 'name', 'status', 'email', 'edit'], columns),
    ).toEqual(['login', 'name', 'status', 'email']);
  });
});

describe('column visibility', () => {
  it('stores only hidden hideable columns', () => {
    expect(
      diffColumnVisibility(
        { name: true, email: false, edit: false, gone: false },
        columns,
      ),
    ).toEqual({ email: false });
    expect(diffColumnVisibility({ name: true }, columns)).toBe(undefined);
  });

  it('ignores stored ids of removed or unhideable columns', () => {
    expect(
      resolveColumnVisibility({ email: false, removed: false, edit: false }, columns),
    ).toEqual({ email: false });
  });

  it('drops stored visibility that would hide every orderable column', () => {
    const hideable = columns.filter(({ id }) => id !== 'edit');
    expect(
      resolveColumnVisibility(
        { name: false, status: false, login: false, email: false },
        hideable,
      ),
    ).toEqual({});
  });
});

describe('applyPreferredSizes', () => {
  it('sets stored sizes on resizable columns only', () => {
    const result = applyPreferredSizes(
      columns,
      { email: 320, edit: 200, removed: 100 },
      false,
    );
    expect(result.find(({ id }) => id === 'email')?.size).toBe(320);
    expect(result.find(({ id }) => id === 'edit')?.size).toBe(undefined);
  });

  it('keeps a resized flex column flexible without a filler column', () => {
    const result = applyPreferredSizes(columns, { name: 500 }, false);
    expect(result[0]).toMatchObject({ size: 500, meta: { flex: true } });
  });

  it('pins a resized flex column when a filler column takes the spare width', () => {
    const result = applyPreferredSizes(columns, { name: 500 }, true);
    expect(result[0]).toMatchObject({ size: 500, meta: { flex: false } });
  });

  it('returns columns unchanged without stored sizes', () => {
    expect(applyPreferredSizes(columns, undefined, false)).toEqual(columns);
  });
});

describe('sanitizing session state', () => {
  const fallback = [{ id: 'name', desc: false }];

  it('keeps valid sorting by reference', () => {
    const sorting = [{ id: 'email', desc: true }];
    expect(sanitizeSorting(sorting, columns, fallback)).toBe(sorting);
  });

  it('falls back when sorting points at a removed column', () => {
    expect(sanitizeSorting([{ id: 'removed', desc: true }], columns, fallback)).toBe(
      fallback,
    );
  });

  it('drops filters of removed columns', () => {
    expect(
      sanitizeColumnFilters(
        [
          { id: 'status', value: ['active'] },
          { id: 'removed', value: ['x'] },
        ],
        columns,
      ),
    ).toEqual([{ id: 'status', value: ['active'] }]);
  });
});

describe('clampResizingColumnSize', () => {
  it('holds a dragged flex column at its fill width', () => {
    expect(
      clampResizingColumnSize({ name: 120, email: 200 }, 'name', { name: 300 }),
    ).toEqual({ name: 300, email: 200 });
  });

  it('leaves wider sizes and other columns alone', () => {
    const sizing = { name: 420, email: 90 };
    expect(clampResizingColumnSize(sizing, 'name', { name: 300 })).toBe(sizing);
    expect(clampResizingColumnSize(sizing, 'email', { name: 300 })).toBe(sizing);
    expect(clampResizingColumnSize(sizing, false, { name: 500 })).toBe(sizing);
  });
});

describe('useTablePreferencesStore', () => {
  beforeEach(() => {
    useTablePreferencesStore.setState({ tables: {} });
  });

  it('removes the entry once nothing differs from the defaults', () => {
    const { update } = useTablePreferencesStore.getState();
    update(TableId.Users, { order: ['email', 'name'] });
    update(TableId.Users, { sizing: { email: 300 } });
    expect(
      selectTablePreferences(TableId.Users)(useTablePreferencesStore.getState()),
    ).toEqual({
      revision: tablePreferencesRevision[TableId.Users],
      order: ['email', 'name'],
      sizing: { email: 300 },
    });
    update(TableId.Users, { order: undefined, sizing: undefined });
    expect(useTablePreferencesStore.getState().tables).toEqual({});
  });

  it('ignores and replaces entries stored under another revision', () => {
    useTablePreferencesStore.setState({
      tables: {
        [TableId.Users]: { revision: 0, order: ['email', 'name'], sizing: { email: 1 } },
      },
    });
    const select = selectTablePreferences(TableId.Users);
    expect(select(useTablePreferencesStore.getState())).toBe(undefined);

    useTablePreferencesStore
      .getState()
      .update(TableId.Users, { visibility: { email: false } });
    expect(select(useTablePreferencesStore.getState())).toEqual({
      revision: tablePreferencesRevision[TableId.Users],
      visibility: { email: false },
    });
  });

  it('persists to localStorage', () => {
    useTablePreferencesStore.getState().update(TableId.Groups, { sizing: { name: 250 } });
    const stored = JSON.parse(localStorage.getItem('table-preferences') ?? '{}');
    expect(stored.state.tables[TableId.Groups].sizing).toEqual({ name: 250 });
  });
});
