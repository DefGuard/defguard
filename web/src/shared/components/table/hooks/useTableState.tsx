import { functionalUpdate, type Updater } from '@tanstack/react-table';
import { useCallback, useEffect, useMemo, useState } from 'react';
import type { DateRange } from '../../../defguard-ui/components/DateInput/types';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import {
  type ColumnFilterParams,
  mapColumnFiltersToApiParams,
} from '../../../utils/columnFilters';
import { mapApiParamsToColumnFilters } from '../../../utils/mapApiParamsToColumnFilters';
import {
  getTableSessionKey,
  type TableSessionState,
  useTableSessionStore,
} from '../store/useTableSessionStore';
import type { TableIdValue } from '../tableIds';
import type {
  TableColumnFiltersState,
  TableRowSelectionState,
  TableSortingState,
  TableStateUpdater,
} from '../types';

type Options = {
  id: TableIdValue;
  // separates session state of one table rendered for different entities
  scope?: string;
  initialSorting?: TableSortingState;
  initialSearch?: string;
  persist?: boolean;
};

export type TableLayoutState = {
  id: TableIdValue;
  initialSorting: TableSortingState;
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
  setFilterParams: (params: ColumnFilterParams) => void;
};

type SessionValues = {
  search: string;
  sorting: TableSortingState;
  columnFilters: TableColumnFiltersState;
  dateRange: DateRange | null;
};

type Session = {
  key: string;
  values: SessionValues;
};

const emptySorting: TableSortingState = [];

const parseDateRange = (stored: TableSessionState['dateRange']): DateRange | null => {
  if (!isPresent(stored)) return null;
  const start = new Date(stored.start);
  const end = new Date(stored.end);
  if (Number.isNaN(start.getTime()) || Number.isNaN(end.getTime())) return null;
  return { start, end };
};

const readSession = (
  key: string,
  persist: boolean,
  initialSorting: TableSortingState,
  initialSearch: string,
): Session => {
  const defaults: SessionValues = {
    search: initialSearch,
    sorting: initialSorting,
    columnFilters: [],
    dateRange: null,
  };
  const stored = persist ? useTableSessionStore.getState().tables[key] : undefined;
  if (!isPresent(stored)) return { key, values: defaults };
  return {
    key,
    values: {
      search: stored.search ?? defaults.search,
      sorting: stored.sorting ?? defaults.sorting,
      columnFilters: stored.columnFilters ?? defaults.columnFilters,
      dateRange: parseDateRange(stored.dateRange),
    },
  };
};

export const useTableState = ({
  id,
  scope,
  initialSorting = emptySorting,
  initialSearch = '',
  persist = true,
}: Options): TableLayoutState => {
  const key = getTableSessionKey(id, scope);
  const [session, setSession] = useState<Session>(() =>
    readSession(key, persist, initialSorting, initialSearch),
  );
  const [rowSelection, setRowSelection] = useState<TableRowSelectionState>({});

  let current = session;
  if (session.key !== key) {
    current = readSession(key, persist, initialSorting, initialSearch);
    setSession(current);
  }
  const { search, sorting, columnFilters, dateRange } = current.values;

  useEffect(() => {
    if (!persist) return;
    const { values } = session;
    useTableSessionStore.getState().save(session.key, {
      search: values.search,
      sorting: values.sorting,
      columnFilters: values.columnFilters,
      dateRange: isPresent(values.dateRange)
        ? {
            start: values.dateRange.start.toISOString(),
            end: values.dateRange.end.toISOString(),
          }
        : null,
    });
  }, [persist, session]);

  const updateValue = useCallback(
    <K extends keyof SessionValues>(field: K, updater: Updater<SessionValues[K]>) => {
      setSession((previous) => {
        const nextValue = functionalUpdate(updater, previous.values[field]);
        if (nextValue === previous.values[field]) return previous;
        return { ...previous, values: { ...previous.values, [field]: nextValue } };
      });
    },
    [],
  );

  const setSearch = useCallback(
    (value: string) => {
      updateValue('search', value);
    },
    [updateValue],
  );

  const setSorting = useCallback<TableStateUpdater<TableSortingState>>(
    (updater) => {
      updateValue('sorting', updater);
    },
    [updateValue],
  );

  const setColumnFilters = useCallback<TableStateUpdater<TableColumnFiltersState>>(
    (updater) => {
      updateValue('columnFilters', updater);
    },
    [updateValue],
  );

  const setDateRange = useCallback(
    (value: DateRange | null) => {
      updateValue('dateRange', value);
    },
    [updateValue],
  );

  const filterParams = useMemo(
    () => mapColumnFiltersToApiParams(columnFilters),
    [columnFilters],
  );

  const setFilterParams = useCallback(
    (params: ColumnFilterParams) => {
      updateValue('columnFilters', mapApiParamsToColumnFilters(params));
    },
    [updateValue],
  );

  return {
    id,
    initialSorting,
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
    setFilterParams,
  };
};
