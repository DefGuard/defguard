import type {
  ColumnDef,
  ColumnFiltersState,
  ColumnOrderState,
  ColumnVisibilityState,
  OnChangeFn,
  RowData,
  RowSelectionState,
  SortingState,
} from '@tanstack/react-table';
import type { DefguardTableFeatures } from '../../defguard-ui/components/table/tableFeatures';

export type TableSortingState = SortingState;

export type TableColumnFiltersState = ColumnFiltersState;

export type TableRowSelectionState = RowSelectionState;

export type TableColumnOrderState = ColumnOrderState;

export type TableColumnVisibilityState = ColumnVisibilityState;

export type TableStateUpdater<T> = OnChangeFn<T>;

export type TableColumns<TData extends RowData> = Array<
  // biome-ignore lint/suspicious/noExplicitAny: column value types differ per column
  ColumnDef<DefguardTableFeatures, TData, any>
>;
