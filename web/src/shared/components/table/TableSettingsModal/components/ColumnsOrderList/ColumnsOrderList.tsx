import './style.scss';
import type { RowData } from '@tanstack/react-table';
import { keyBy } from 'lodash-es';
import { Reorder } from 'motion/react';
import { useMemo, useRef, useState } from 'react';
import type { DgTable } from '../../../../../defguard-ui/components/table/tableFeatures';
import { isPresent } from '../../../../../defguard-ui/utils/isPresent';
import type { TableSettingsColumn } from '../../types';
import { ColumnItem } from '../ColumnItem/ColumnItem';

type Props<TData extends RowData> = {
  table: DgTable<TData>;
};

const getSettingsColumns = <TData extends RowData>(
  table: DgTable<TData>,
): TableSettingsColumn[] =>
  table
    .getAllLeafColumns()
    .filter((column) => column.columnDef.meta?.lockPosition !== 'end')
    .map((column) => {
      const { header } = column.columnDef;
      return {
        id: column.id,
        label: typeof header === 'string' && header.length > 0 ? header : column.id,
        visible: column.getIsVisible(),
      };
    });

const orderColumns = (
  columns: TableSettingsColumn[],
  order: string[],
): TableSettingsColumn[] => {
  const columnsById = keyBy(columns, 'id');
  return order.map((id) => columnsById[id]).filter(isPresent);
};

export const ColumnsOrderList = <TData extends RowData>({ table }: Props<TData>) => {
  const listRef = useRef<HTMLUListElement>(null);
  const [columns, setColumns] = useState(() => getSettingsColumns(table));
  const order = useMemo(() => columns.map((column) => column.id), [columns]);

  return (
    <Reorder.Group
      ref={listRef}
      axis="y"
      values={order}
      onReorder={(nextOrder) => {
        setColumns((current) => orderColumns(current, nextOrder));
      }}
      className="columns-order-list"
    >
      {columns.map((column) => (
        <ColumnItem
          key={column.id}
          column={column}
          dragConstraints={listRef}
          onToggle={() => {
            setColumns((current) =>
              current.map((item) =>
                item.id === column.id ? { ...item, visible: !item.visible } : item,
              ),
            );
          }}
        />
      ))}
    </Reorder.Group>
  );
};
