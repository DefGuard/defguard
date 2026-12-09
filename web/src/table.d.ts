import '@tanstack/react-table';
import type { CellData, RowData, TableFeatures } from '@tanstack/react-table';
import type { SelectionOption } from './shared/components/SelectionSection/type';
import type { TableFilterMessages } from './shared/defguard-ui/components/table/types';

declare module '@tanstack/react-table' {
  interface ColumnMeta<
    TFeatures extends TableFeatures,
    TData extends RowData,
    TValue extends CellData = CellData,
  > {
    flex?: boolean;
    filterOptions?: SelectionOption<unknown>[];
    // kept after every reorderable column regardless of the user's column order
    lockPosition?: 'end';
    // takes the spare width, so a resized flex column can keep the user's width
    filler?: boolean;
  }

  interface TableMeta<TFeatures extends TableFeatures, TData extends RowData> {
    filterMessages?: TableFilterMessages;
    // smallest width per flex column that still fills the table, written by TableBody
    flexFillMin?: Record<string, number>;
  }
}
