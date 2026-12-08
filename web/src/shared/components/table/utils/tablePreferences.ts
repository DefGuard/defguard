import { isEqual, uniq } from 'lodash-es';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import type {
  TableColumnFiltersState,
  TableColumnOrderState,
  TableColumnVisibilityState,
  TableSortingState,
} from '../types';
import {
  getColumnDefId,
  getLeafColumnDefs,
  type OrderableColumnDef,
  splitColumnIds,
} from './normalizeColumnOrder';

export type PreferenceColumnDef = Omit<OrderableColumnDef, 'meta' | 'columns'> & {
  size?: number;
  enableHiding?: boolean;
  enableResizing?: boolean;
  enableSorting?: boolean;
  meta?: { lockPosition?: 'end'; flex?: boolean; filler?: boolean };
  columns?: readonly PreferenceColumnDef[];
};

export type TableColumnSizingPreferences = Record<string, number>;

const getLeafDefsById = (columns: readonly PreferenceColumnDef[]) => {
  const result = new Map<string, PreferenceColumnDef>();
  for (const column of getLeafColumnDefs(columns)) {
    const id = getColumnDefId(column);
    if (isPresent(id)) result.set(id, column);
  }
  return result;
};

export const mergeColumnOrder = (
  stored: TableColumnOrderState,
  columns: readonly PreferenceColumnDef[],
): TableColumnOrderState => {
  const { orderable, locked } = splitColumnIds(columns);
  const known = new Set(orderable);
  const result = uniq(stored.filter((id) => known.has(id)));
  // new columns land right after their default predecessor, so a custom order keeps them in context
  for (const [index, id] of orderable.entries()) {
    if (result.includes(id)) continue;
    let insertAt = 0;
    for (let previous = index - 1; previous >= 0; previous--) {
      const position = result.indexOf(orderable[previous]);
      if (position !== -1) {
        insertAt = position + 1;
        break;
      }
    }
    result.splice(insertAt, 0, id);
  }
  return [...result, ...locked];
};

export const diffColumnOrder = (
  order: TableColumnOrderState,
  columns: readonly PreferenceColumnDef[],
): TableColumnOrderState | undefined => {
  const { orderable } = splitColumnIds(columns);
  const merged = mergeColumnOrder(order, columns).slice(0, orderable.length);
  return isEqual(merged, orderable) ? undefined : merged;
};

const getHideableIds = (columns: readonly PreferenceColumnDef[]) => {
  const hideable = new Set<string>();
  for (const [id, column] of getLeafDefsById(columns)) {
    if (column.enableHiding !== false) hideable.add(id);
  }
  return hideable;
};

export const diffColumnVisibility = (
  visibility: TableColumnVisibilityState,
  columns: readonly PreferenceColumnDef[],
): TableColumnVisibilityState | undefined => {
  const hideable = getHideableIds(columns);
  const hidden = Object.entries(visibility).filter(
    ([id, visible]) => !visible && hideable.has(id),
  );
  return hidden.length > 0 ? Object.fromEntries(hidden) : undefined;
};

export const resolveColumnVisibility = (
  stored: TableColumnVisibilityState | undefined,
  columns: readonly PreferenceColumnDef[],
): TableColumnVisibilityState => {
  if (!isPresent(stored)) return {};
  const hidden = diffColumnVisibility(stored, columns);
  if (!isPresent(hidden)) return {};
  const { orderable } = splitColumnIds(columns);
  const anyVisible = orderable.some((id) => hidden[id] !== false);
  return anyVisible ? hidden : {};
};

export const hasFillerColumn = (columns: readonly PreferenceColumnDef[]) =>
  getLeafColumnDefs(columns).some((column) => column.meta?.filler === true);

export const applyPreferredSizes = <TColumn extends PreferenceColumnDef>(
  columns: readonly TColumn[],
  sizing: TableColumnSizingPreferences | undefined,
  hasFiller: boolean,
): TColumn[] => {
  if (!isPresent(sizing)) return [...columns];
  return columns.map((column) => {
    if (isPresent(column.columns)) {
      return {
        ...column,
        columns: applyPreferredSizes(column.columns, sizing, hasFiller),
      };
    }
    const id = getColumnDefId(column);
    const size = isPresent(id) ? sizing[id] : undefined;
    if (!isPresent(size) || column.enableResizing === false) return column;
    // a filler column takes the spare width, so a resized flex column keeps the user's width
    if (hasFiller && column.meta?.flex) {
      return { ...column, size, meta: { ...column.meta, flex: false } };
    }
    return { ...column, size };
  });
};

export const filterKnownSizing = (
  sizing: TableColumnSizingPreferences,
  columns: readonly PreferenceColumnDef[],
): TableColumnSizingPreferences | undefined => {
  const defs = getLeafDefsById(columns);
  const known = Object.entries(sizing).filter(([id, size]) => {
    const column = defs.get(id);
    return isPresent(column) && column.enableResizing !== false && size > 0;
  });
  return known.length > 0 ? Object.fromEntries(known) : undefined;
};

export const sanitizeSorting = (
  sorting: TableSortingState,
  columns: readonly PreferenceColumnDef[],
  fallback: TableSortingState,
): TableSortingState => {
  const defs = getLeafDefsById(columns);
  const valid = sorting.filter(({ id }) => {
    const column = defs.get(id);
    return isPresent(column) && column.enableSorting !== false;
  });
  if (valid.length === sorting.length) return sorting;
  return valid.length > 0 ? valid : fallback;
};

export const sanitizeColumnFilters = (
  filters: TableColumnFiltersState,
  columns: readonly PreferenceColumnDef[],
): TableColumnFiltersState => {
  const defs = getLeafDefsById(columns);
  const valid = filters.filter(({ id }) => defs.has(id));
  return valid.length === filters.length ? filters : valid;
};
