import { uniq } from 'lodash-es';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import type { TableColumnOrderState } from '../types';

type OrderableColumnDef = {
  id?: string;
  accessorKey?: unknown;
  header?: unknown;
  meta?: { lockPosition?: 'end' };
  columns?: readonly OrderableColumnDef[];
};

const getLeafColumnDefs = (
  columns: readonly OrderableColumnDef[],
): readonly OrderableColumnDef[] =>
  columns.flatMap((column) =>
    isPresent(column.columns) ? getLeafColumnDefs(column.columns) : [column],
  );

// mirrors the id resolution of table-core constructColumn
const getColumnDefId = ({ id, accessorKey, header }: OrderableColumnDef) =>
  id ??
  (isPresent(accessorKey) ? String(accessorKey).replaceAll('.', '_') : undefined) ??
  (typeof header === 'string' ? header : undefined);

export const normalizeColumnOrder = (
  order: TableColumnOrderState,
  columns: readonly OrderableColumnDef[],
): TableColumnOrderState => {
  const orderableIds: string[] = [];
  const lockedIds: string[] = [];
  for (const column of getLeafColumnDefs(columns)) {
    const id = getColumnDefId(column);
    if (!isPresent(id)) continue;
    if (column.meta?.lockPosition === 'end') {
      lockedIds.push(id);
    } else {
      orderableIds.push(id);
    }
  }
  const orderable = new Set(orderableIds);
  const ordered = uniq(order.filter((id) => orderable.has(id)));
  const placed = new Set(ordered);
  return [...ordered, ...orderableIds.filter((id) => !placed.has(id)), ...lockedIds];
};
