import './style.scss';
import { Reorder } from 'motion/react';
import { useMemo, useRef, useState } from 'react';
import {
  getSettingsColumnLock,
  orderSettingsColumns,
  toggleSettingsColumn,
} from '../../helpers';
import type { TableSettingsColumn } from '../../types';
import { ColumnItem } from '../ColumnItem/ColumnItem';

type Props = {
  initialColumns: TableSettingsColumn[];
  onChange: (columns: TableSettingsColumn[]) => void;
};

export const ColumnsOrderList = ({ initialColumns, onChange }: Props) => {
  const listRef = useRef<HTMLUListElement>(null);
  const [columns, setColumns] = useState(initialColumns);
  // handlers read the ref, a drop can land before the last reorder has re-rendered
  const columnsRef = useRef(initialColumns);
  const orderChangedRef = useRef(false);
  const order = useMemo(() => columns.map((column) => column.id), [columns]);

  const applyColumns = (next: TableSettingsColumn[]) => {
    columnsRef.current = next;
    setColumns(next);
  };

  const commitOrder = () => {
    if (!orderChangedRef.current) return;
    orderChangedRef.current = false;
    onChange(columnsRef.current);
  };

  const toggleColumn = (id: string) => {
    const next = toggleSettingsColumn(columnsRef.current, id);
    if (next === columnsRef.current) return;
    applyColumns(next);
    onChange(next);
  };

  return (
    <Reorder.Group
      ref={listRef}
      axis="y"
      values={order}
      onReorder={(nextOrder) => {
        applyColumns(orderSettingsColumns(columnsRef.current, nextOrder));
        orderChangedRef.current = true;
      }}
      className="columns-order-list"
    >
      {columns.map((column) => (
        <ColumnItem
          key={column.id}
          column={column}
          dragConstraints={listRef}
          lock={getSettingsColumnLock(columns, column)}
          onToggle={() => {
            toggleColumn(column.id);
          }}
          onDragEnd={commitOrder}
        />
      ))}
    </Reorder.Group>
  );
};
