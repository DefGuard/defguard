import './style.scss';
import { useState } from 'react';
import { m } from '../../../../paraglide/messages';
import { Button } from '../../../defguard-ui/components/Button/Button';
import { DrawerModal } from '../../../defguard-ui/components/DrawerModal/DrawerModal';
import { ColumnsOrderList } from './components/ColumnsOrderList/ColumnsOrderList';
import type { TableSettingsColumn } from './types';

type Props = {
  isOpen: boolean;
  initialColumns: TableSettingsColumn[];
  isDefault: boolean;
  onChange: (columns: TableSettingsColumn[]) => void;
  onReset: () => void;
  onClose: () => void;
};

export const TableSettingsModal = ({
  isOpen,
  initialColumns,
  isDefault,
  onChange,
  onReset,
  onClose,
}: Props) => {
  const [listKey, setListKey] = useState(0);

  return (
    <DrawerModal
      title={m.cmp_table_settings_title()}
      isOpen={isOpen}
      onClose={onClose}
      contentClassName="table-settings-modal"
    >
      <div className="section">
        <div className="top">
          <p className="title">{m.cmp_table_settings_columns()}</p>
          {!isDefault && (
            <Button
              className="reset"
              variant="empty"
              testId="table-settings-reset"
              text={m.cmp_table_settings_reset()}
              onClick={() => {
                onReset();
                setListKey((current) => current + 1);
              }}
            />
          )}
        </div>
        <ColumnsOrderList
          key={listKey}
          initialColumns={initialColumns}
          onChange={onChange}
        />
      </div>
    </DrawerModal>
  );
};
