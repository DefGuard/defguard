import type { RowData } from '@tanstack/react-table';
import { useCallback, useMemo } from 'react';
import { m } from '../../../../paraglide/messages';
import { useDgTable } from '../../../defguard-ui/components/table/hooks/useDgTable';
import type { DgRow, DgTable } from '../../../defguard-ui/components/table/tableFeatures';
import type { TableFilterMessages } from '../../../defguard-ui/components/table/types';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import type { TableColumns } from '../types';
import { filterBySearch, type TableSearchFn } from '../utils/filterBySearch';
import { normalizeColumnOrder } from '../utils/normalizeColumnOrder';
import { type TableLayoutState, useTableState } from './useTableState';

type SearchOption = boolean | { placeholder?: string };

type Options<TData extends RowData> = {
  data: TData[];
  columns: TableColumns<TData>;
  state?: TableLayoutState;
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

export type TableLayoutController<TData extends RowData> = {
  table: DgTable<TData>;
  state: TableLayoutState;
  search: { placeholder: string } | null;
  dateRange: boolean;
  settings: boolean;
  keepHiddenColumnFilters: boolean;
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
  const internalState = useTableState();
  const state = outsideState ?? internalState;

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

  const columnOrder = useMemo(
    () => normalizeColumnOrder(state.columnOrder, columns),
    [state.columnOrder, columns],
  );

  const visibleData = useMemo(
    () =>
      serverSide || !isPresent(searchFn)
        ? data
        : filterBySearch(data, state.search, searchFn),
    [data, serverSide, searchFn, state.search],
  );

  const table = useDgTable({
    data: visibleData,
    columns,
    state: {
      sorting: state.sorting,
      columnFilters: state.columnFilters,
      rowSelection: state.rowSelection,
      columnOrder,
      columnVisibility: state.columnVisibility,
    },
    onSortingChange: state.setSorting,
    onColumnFiltersChange: state.setColumnFilters,
    onRowSelectionChange: state.setRowSelection,
    onColumnOrderChange: state.setColumnOrder,
    onColumnVisibilityChange: state.setColumnVisibility,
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
    getSelectedRows,
    resetSelection,
  };
};
