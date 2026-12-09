import { functionalUpdate, type RowData } from '@tanstack/react-table';
import { omit } from 'lodash-es';
import { useCallback, useEffect, useMemo } from 'react';
import { m } from '../../../../paraglide/messages';
import { useDgTable } from '../../../defguard-ui/components/table/hooks/useDgTable';
import type { DgRow, DgTable } from '../../../defguard-ui/components/table/tableFeatures';
import type { TableFilterMessages } from '../../../defguard-ui/components/table/types';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import {
  selectTablePreferences,
  useTablePreferencesStore,
} from '../store/useTablePreferencesStore';
import type { TableIdValue } from '../tableIds';
import type {
  TableColumnOrderState,
  TableColumns,
  TableColumnVisibilityState,
  TableStateUpdater,
} from '../types';
import { filterBySearch, type TableSearchFn } from '../utils/filterBySearch';
import {
  applyPreferredSizes,
  diffColumnOrder,
  diffColumnVisibility,
  filterKnownSizing,
  hasFillerColumn,
  mergeColumnOrder,
  resolveColumnVisibility,
  sanitizeColumnFilters,
  sanitizeSorting,
} from '../utils/tablePreferences';
import { type TableLayoutState, useTableState } from './useTableState';

type SearchOption = boolean | { placeholder?: string };

type StateOptions =
  | { state: TableLayoutState; id?: never; scope?: never }
  | { id: TableIdValue; scope?: string; state?: never };

type Options<TData extends RowData> = StateOptions & {
  data: TData[];
  columns: TableColumns<TData>;
  serverSide?: boolean;
  search?: SearchOption;
  searchFn?: TableSearchFn<TData>;
  dateRange?: boolean;
  disableSettings?: boolean;
  keepHiddenColumnFilters?: boolean;
  rowSelection?: boolean;
  getRowId?: (row: TData) => string;
  getRowCanExpand?: (row: DgRow<TData>) => boolean;
};

export type TableLayoutPreferences = {
  isDefault: boolean;
  reset: () => void;
};

export type TableLayoutController<TData extends RowData> = {
  table: DgTable<TData>;
  state: TableLayoutState;
  search: { placeholder: string } | null;
  dateRange: boolean;
  settings: boolean;
  keepHiddenColumnFilters: boolean;
  preferences: TableLayoutPreferences;
  getSelectedRows: () => TData[];
  resetSelection: () => void;
};

const resolveSearch = (search: SearchOption): { placeholder: string } | null => {
  if (search === false) return null;
  if (search === true) return { placeholder: m.controls_search() };
  return { placeholder: search.placeholder ?? m.controls_search() };
};

export const useTableLayout = <TData extends RowData>({
  data,
  columns,
  state: outsideState,
  id,
  scope,
  getRowId,
  getRowCanExpand,
  serverSide = false,
  search = false,
  searchFn,
  dateRange = false,
  disableSettings = false,
  keepHiddenColumnFilters = false,
  rowSelection = false,
}: Options<TData>): TableLayoutController<TData> => {
  const tableId = outsideState?.id ?? (id as TableIdValue);
  const internalState = useTableState({
    id: tableId,
    scope,
    persist: !isPresent(outsideState),
  });
  const state = outsideState ?? internalState;

  const preferences = useTablePreferencesStore(selectTablePreferences(tableId));
  const updatePreferences = useTablePreferencesStore((store) => store.update);
  const resetStoredPreferences = useTablePreferencesStore((store) => store.reset);

  const filterMessages = useMemo(
    (): TableFilterMessages => ({
      searchPlaceholder: m.controls_search(),
      clearButton: m.controls_reset(),
      applyButton: m.controls_submit(),
      emptyState: m.search_empty_common_title(),
      noOptions: m.cmp_selection_section_no_options_title(),
    }),
    [],
  );

  const hasFiller = useMemo(() => hasFillerColumn(columns), [columns]);

  const preferredColumns = useMemo(
    () => applyPreferredSizes(columns, preferences?.sizing, hasFiller),
    [columns, preferences?.sizing, hasFiller],
  );

  const columnOrder = useMemo(
    () => mergeColumnOrder(preferences?.order ?? [], columns),
    [preferences?.order, columns],
  );

  const columnVisibility = useMemo(
    () => resolveColumnVisibility(preferences?.visibility, columns),
    [preferences?.visibility, columns],
  );

  const sorting = useMemo(
    () => sanitizeSorting(state.sorting, columns, state.initialSorting),
    [state.sorting, columns, state.initialSorting],
  );

  const columnFilters = useMemo(
    () =>
      keepHiddenColumnFilters
        ? state.columnFilters
        : sanitizeColumnFilters(state.columnFilters, columns),
    [keepHiddenColumnFilters, state.columnFilters, columns],
  );

  const visibleData = useMemo(
    () =>
      serverSide || !isPresent(searchFn)
        ? data
        : filterBySearch(data, state.search, searchFn),
    [data, serverSide, searchFn, state.search],
  );

  const onColumnOrderChange: TableStateUpdater<TableColumnOrderState> = (updater) => {
    const next = functionalUpdate(updater, columnOrder);
    updatePreferences(tableId, { order: diffColumnOrder(next, columns) });
  };

  const onColumnVisibilityChange: TableStateUpdater<TableColumnVisibilityState> = (
    updater,
  ) => {
    const next = functionalUpdate(updater, columnVisibility);
    updatePreferences(tableId, { visibility: diffColumnVisibility(next, columns) });
  };

  const table = useDgTable({
    data: visibleData,
    columns: preferredColumns,
    state: {
      sorting,
      columnFilters,
      rowSelection: state.rowSelection,
      columnOrder,
      columnVisibility,
    },
    onSortingChange: state.setSorting,
    onColumnFiltersChange: state.setColumnFilters,
    onRowSelectionChange: state.setRowSelection,
    onColumnOrderChange,
    onColumnVisibilityChange,
    manualSorting: serverSide,
    manualFiltering: serverSide,
    enableSorting: true,
    enableSortingRemoval: false,
    enableRowSelection: rowSelection,
    enableExpanding: isPresent(getRowCanExpand),
    columnResizeMode: 'onChange',
    getRowId,
    getRowCanExpand,
    meta: {
      filterMessages,
    },
  });

  useEffect(() => {
    let resizingColumnId: string | false = false;
    const subscription = table.atoms.columnResizing.subscribe((resizing) => {
      const finishedColumnId = resizingColumnId;
      resizingColumnId = resizing?.isResizingColumn ?? false;
      if (!finishedColumnId || resizingColumnId) return;
      const column = table.getColumn(finishedColumnId);
      if (!isPresent(column)) return;
      const size = Math.round(column.getSize());
      const sizing =
        selectTablePreferences(tableId)(useTablePreferencesStore.getState())?.sizing ??
        {};
      // a flex column held at its fill width has no preference, storing it would pin that width
      const fillMin = table.options.meta?.flexFillMin?.[finishedColumnId];
      const next =
        isPresent(fillMin) && size <= fillMin + 1
          ? omit(sizing, finishedColumnId)
          : { ...sizing, [finishedColumnId]: size };
      updatePreferences(tableId, {
        sizing: Object.keys(next).length > 0 ? next : undefined,
      });
    });
    return () => {
      subscription.unsubscribe();
    };
  }, [table, tableId, updatePreferences]);

  const isDefault =
    !isPresent(diffColumnOrder(columnOrder, columns)) &&
    Object.keys(columnVisibility).length === 0 &&
    !isPresent(filterKnownSizing(preferences?.sizing ?? {}, columns));

  const resetPreferences = useCallback(() => {
    resetStoredPreferences(tableId);
    table.resetColumnSizing(true);
  }, [resetStoredPreferences, table, tableId]);

  const getSelectedRows = useCallback(
    () => table.getFilteredSelectedRowModel().rows.map((row) => row.original),
    [table],
  );

  const resetSelection = useCallback(() => {
    state.setRowSelection({});
  }, [state.setRowSelection]);

  const searchConfig = useMemo(() => resolveSearch(search), [search]);

  return {
    table,
    state,
    search: searchConfig,
    dateRange,
    settings: !disableSettings,
    keepHiddenColumnFilters,
    preferences: { isDefault, reset: resetPreferences },
    getSelectedRows,
    resetSelection,
  };
};
