import { isEqual, keyBy } from 'lodash-es';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import {
  type TableSettingsColumn,
  TableSettingsColumnLock,
  type TableSettingsColumnLockValue,
} from './types';

export const orderSettingsColumns = (
  columns: TableSettingsColumn[],
  order: string[],
): TableSettingsColumn[] => {
  const columnsById = keyBy(columns, 'id');
  return order.map((id) => columnsById[id]).filter(isPresent);
};

export const getSettingsColumnLock = (
  columns: TableSettingsColumn[],
  column: TableSettingsColumn,
): TableSettingsColumnLockValue | null => {
  if (!column.visible) return null;
  if (!column.canHide) return TableSettingsColumnLock.NotHideable;
  const othersVisible = columns.some((other) => other.visible && other.id !== column.id);
  return othersVisible ? null : TableSettingsColumnLock.LastVisible;
};

export const toggleSettingsColumn = (
  columns: TableSettingsColumn[],
  id: string,
): TableSettingsColumn[] => {
  const column = columns.find((item) => item.id === id);
  if (!isPresent(column) || isPresent(getSettingsColumnLock(columns, column))) {
    return columns;
  }
  return columns.map((item) =>
    item.id === id ? { ...item, visible: !item.visible } : item,
  );
};

export const isDefaultSettingsColumns = (
  columns: TableSettingsColumn[],
  defaultOrder: string[],
): boolean =>
  columns.every(({ visible }) => visible) &&
  isEqual(
    columns.map(({ id }) => id),
    defaultOrder.slice(0, columns.length),
  );
