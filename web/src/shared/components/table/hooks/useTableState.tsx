import { useCallback, useMemo, useState } from 'react';
import type { DateRange } from '../../../defguard-ui/components/DateInput/types';
import {
  type ColumnFilterParams,
  mapColumnFiltersToApiParams,
} from '../../../utils/columnFilters';
import { mapApiParamsToColumnFilters } from '../../../utils/mapApiParamsToColumnFilters';
import type {
  TableColumnFiltersState,
  TableColumnOrderState,
  TableColumnVisibilityState,
  TableRowSelectionState,
  TableSortingState,
  TableStateUpdater,
} from '../types';

type Options = {
  initialSorting?: TableSortingState;
  initialSearch?: string;
  initialColumnOrder?: TableColumnOrderState;
  initialColumnVisibility?: TableColumnVisibilityState;
};

export type TableLayoutState = {
  search: string;
  setSearch: (value: string) => void;
  sorting: TableSortingState;
  setSorting: TableStateUpdater<TableSortingState>;
  columnFilters: TableColumnFiltersState;
  setColumnFilters: TableStateUpdater<TableColumnFiltersState>;
  dateRange: DateRange | null;
  setDateRange: (value: DateRange | null) => void;
  rowSelection: TableRowSelectionState;
  setRowSelection: TableStateUpdater<TableRowSelectionState>;
  columnOrder: TableColumnOrderState;
  setColumnOrder: TableStateUpdater<TableColumnOrderState>;
  columnVisibility: TableColumnVisibilityState;
  setColumnVisibility: TableStateUpdater<TableColumnVisibilityState>;
  filterParams: ColumnFilterParams;
  setFilterParams: (params: ColumnFilterParams) => void;
};

export const useTableState = ({
  initialSorting = [],
  initialSearch = '',
  initialColumnOrder = [],
  initialColumnVisibility = {},
}: Options = {}): TableLayoutState => {
  const [search, setSearch] = useState(initialSearch);
  const [sorting, setSorting] = useState<TableSortingState>(initialSorting);
  const [columnFilters, setColumnFilters] = useState<TableColumnFiltersState>([]);
  const [dateRange, setDateRange] = useState<DateRange | null>(null);
  const [rowSelection, setRowSelection] = useState<TableRowSelectionState>({});
  const [columnOrder, setColumnOrder] =
    useState<TableColumnOrderState>(initialColumnOrder);
  const [columnVisibility, setColumnVisibility] = useState<TableColumnVisibilityState>(
    initialColumnVisibility,
  );

  const filterParams = useMemo(
    () => mapColumnFiltersToApiParams(columnFilters),
    [columnFilters],
  );

  const setFilterParams = useCallback((params: ColumnFilterParams) => {
    setColumnFilters(mapApiParamsToColumnFilters(params));
  }, []);

  return {
    search,
    setSearch,
    sorting,
    setSorting,
    columnFilters,
    setColumnFilters,
    dateRange,
    setDateRange,
    rowSelection,
    setRowSelection,
    columnOrder,
    setColumnOrder,
    columnVisibility,
    setColumnVisibility,
    filterParams,
    setFilterParams,
  };
};
