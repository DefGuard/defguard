import { useMemo, useState } from 'react';
import type { DateRange } from '../../../defguard-ui/components/DateInput/types';
import {
  type ColumnFilterParams,
  mapColumnFiltersToApiParams,
} from '../../../utils/columnFilters';
import type {
  TableColumnFiltersState,
  TableRowSelectionState,
  TableSortingState,
  TableStateUpdater,
} from '../types';

type Options = {
  initialSorting?: TableSortingState;
  initialSearch?: string;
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
  filterParams: ColumnFilterParams;
};

export const useTableState = ({
  initialSorting = [],
  initialSearch = '',
}: Options = {}): TableLayoutState => {
  const [search, setSearch] = useState(initialSearch);
  const [sorting, setSorting] = useState<TableSortingState>(initialSorting);
  const [columnFilters, setColumnFilters] = useState<TableColumnFiltersState>([]);
  const [dateRange, setDateRange] = useState<DateRange | null>(null);
  const [rowSelection, setRowSelection] = useState<TableRowSelectionState>({});

  const filterParams = useMemo(
    () => mapColumnFiltersToApiParams(columnFilters),
    [columnFilters],
  );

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
    filterParams,
  };
};
