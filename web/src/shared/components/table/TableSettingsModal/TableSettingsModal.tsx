import './style.scss';
import type { RowData } from '@tanstack/react-table';
import { m } from '../../../../paraglide/messages';
import { DrawerModal } from '../../../defguard-ui/components/DrawerModal/DrawerModal';
import type { DgTable } from '../../../defguard-ui/components/table/tableFeatures';
import { ColumnsOrderList } from './components/ColumnsOrderList/ColumnsOrderList';

type Props<TData extends RowData> = {
  table: DgTable<TData>;
  isOpen: boolean;
  onClose: () => void;
};

export const TableSettingsModal = <TData extends RowData>({
  table,
  isOpen,
  onClose,
}: Props<TData>) => {
  return (
    <DrawerModal
      title={m.cmp_table_settings_title()}
      isOpen={isOpen}
      onClose={onClose}
      contentClassName="table-settings-modal"
    >
      <div className="section">
        <p className="title">{m.cmp_table_settings_columns()}</p>
        <ColumnsOrderList table={table} />
      </div>
    </DrawerModal>
  );
};
