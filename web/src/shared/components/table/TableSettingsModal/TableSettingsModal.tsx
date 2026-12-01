import './style.scss';
import { m } from '../../../../paraglide/messages';
import { DrawerModal } from '../../../defguard-ui/components/DrawerModal/DrawerModal';
import { ColumnsOrderList } from './components/ColumnsOrderList/ColumnsOrderList';
import type { TableSettingsColumn } from './types';

type Props = {
  isOpen: boolean;
  initialColumns: TableSettingsColumn[];
  onChange: (columns: TableSettingsColumn[]) => void;
  onClose: () => void;
};

export const TableSettingsModal = ({
  isOpen,
  initialColumns,
  onChange,
  onClose,
}: Props) => {
  return (
    <DrawerModal
      title={m.cmp_table_settings_title()}
      isOpen={isOpen}
      onClose={onClose}
      contentClassName="table-settings-modal"
    >
      <div className="section">
        <p className="title">{m.cmp_table_settings_columns()}</p>
        <ColumnsOrderList initialColumns={initialColumns} onChange={onChange} />
      </div>
    </DrawerModal>
  );
};
