import type { RowData } from '@tanstack/react-table';
import type { DgTable } from '../../../defguard-ui/components/table/tableFeatures';
import type { TableSettingsColumn } from '../TableSettingsModal/types';

export const getTableSettingsColumns = <TData extends RowData>(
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
        canHide: column.getCanHide(),
      };
    });
