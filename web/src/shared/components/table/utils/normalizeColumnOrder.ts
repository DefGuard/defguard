import { uniq } from 'lodash-es';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import type { TableColumnOrderState } from '../types';

export type OrderableColumnDef = {
  id?: string;
  accessorKey?: unknown;
  header?: unknown;
  meta?: { lockPosition?: 'end' };
  columns?: readonly OrderableColumnDef[];
};

export const getLeafColumnDefs = <TColumn extends OrderableColumnDef>(
  columns: readonly TColumn[],
): readonly TColumn[] =>
  columns.flatMap((column) =>
    isPresent(column.columns)
      ? getLeafColumnDefs(column.columns as readonly TColumn[])
      : [column],
  );

// mirrors the id resolution of table-core constructColumn
export const getColumnDefId = ({ id, accessorKey, header }: OrderableColumnDef) =>
  id ??
  (isPresent(accessorKey) ? String(accessorKey).replaceAll('.', '_') : undefined) ??
  (typeof header === 'string' ? header : undefined);

export const splitColumnIds = (columns: readonly OrderableColumnDef[]) => {
  const orderable: string[] = [];
  const locked: string[] = [];
  for (const column of getLeafColumnDefs(columns)) {
    const id = getColumnDefId(column);
    if (!isPresent(id)) continue;
    if (column.meta?.lockPosition === 'end') {
      locked.push(id);
    } else {
      orderable.push(id);
    }
  }
  return { orderable, locked };
};

export const normalizeColumnOrder = (
  order: TableColumnOrderState,
  columns: readonly OrderableColumnDef[],
): TableColumnOrderState => {
  const { orderable: orderableIds, locked: lockedIds } = splitColumnIds(columns);
  const orderable = new Set(orderableIds);
  const ordered = uniq(order.filter((id) => orderable.has(id)));
  const placed = new Set(ordered);
  return [...ordered, ...orderableIds.filter((id) => !placed.has(id)), ...lockedIds];
};
