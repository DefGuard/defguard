import { groupBy } from 'lodash-es';
import { useMemo } from 'react';
import { m } from '../../../../../paraglide/messages';
import api from '../../../../../shared/api/api';
import type { AuthKey, AuthKeyTypeValue } from '../../../../../shared/api/types';
import { useTableLayout } from '../../../../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../../../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../../../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../../../../shared/components/table/tableIds';
import type { ButtonProps } from '../../../../../shared/defguard-ui/components/Button/types';
import type {
  MenuItemProps,
  MenuItemsGroup,
} from '../../../../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../../../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../../../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../../../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../../../../shared/defguard-ui/components/table/tableFeatures';
import { useClipboard } from '../../../../../shared/defguard-ui/hooks/useClipboard';
import { Snackbar } from '../../../../../shared/defguard-ui/providers/snackbar/snackbar';
import { isPresent } from '../../../../../shared/defguard-ui/utils/isPresent';
import { openModal } from '../../../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../../../shared/hooks/modalControls/modalTypes';
import { downloadText } from '../../../../../shared/utils/download';
import { formatFileName } from '../../../../../shared/utils/formatFileName';
import { useUserProfile } from '../../hooks/useUserProfilePage';

type RowData = {
  id: number;
  name: string;
  key?: string;
  key_type?: AuthKeyTypeValue;
  sshKey?: string;
  gpgKey?: string;
};

// provisioning a yubikey makes 2 keys but we want to show this keys as one
const mapData = (data: AuthKey[]): RowData[] => {
  const res: RowData[] = data
    .filter((key) => !isPresent(key.yubikey_id))
    .map(
      (key): RowData => ({
        id: key.id,
        name: key.name as string,
        key: key.key,
        key_type: key.key_type,
      }),
    );
  const yubiKeys = data.filter((key) => isPresent(key.yubikey_id));
  const yubiGrouped = groupBy(yubiKeys, 'yubikey_id');
  const groupedKeys = Object.keys(yubiGrouped);
  for (const objKey of groupedKeys) {
    const keys = yubiGrouped[objKey];
    const name = keys[0].yubikey_name as string;
    const id = keys[0].yubikey_id as number;
    let sshKey: string;
    let gpgKey: string;
    if (keys[0].key_type === 'ssh') {
      sshKey = keys[0].key as string;
      gpgKey = keys[1].key as string;
    } else {
      gpgKey = keys[0].key as string;
      sshKey = keys[1].key as string;
    }
    res.push({
      id,
      name,
      sshKey,
      gpgKey,
    });
  }
  return res;
};

const columnHelper = createDgColumnHelper<RowData>();

type Props = {
  primaryAction: ButtonProps;
};

export const ProfileAuthKeysTable = ({ primaryAction }: Props) => {
  const { writeToClipboard } = useClipboard();
  const username = useUserProfile((s) => s.user.username);

  const authKeys = useUserProfile((s) => s.authKeys);
  const mapped = useMemo(() => mapData(authKeys), [authKeys]);

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.profile_auth_keys_table_col_name(),
          enableSorting: true,
          sortFn: 'text',
          size: 200,
          meta: {
            flex: true,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'edit',
          size: tableEditColumnSize,
          header: '',
          enableSorting: false,
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
          cell: (info) => {
            const rowData = info.row.original;
            const { sshKey, gpgKey } = rowData;
            const itemsProps: MenuItemProps[] = [];
            const fileName = formatFileName(rowData.name);
            if (isPresent(gpgKey) && isPresent(sshKey)) {
              itemsProps.push({
                icon: 'download',
                text: `${m.controls_download()} SSH`,
                onClick: () => {
                  downloadText(sshKey, `${fileName}_ssh`, 'pub');
                },
              });
              itemsProps.push({
                icon: 'copy',
                text: `${m.controls_copy()} SSH`,
                onClick: () => {
                  void writeToClipboard(sshKey);
                },
              });
              itemsProps.push({
                icon: 'download',
                text: `${m.controls_download()} GPG`,
                onClick: () => {
                  downloadText(sshKey, `${fileName}_gpg`, 'pub');
                },
              });
              itemsProps.push({
                icon: 'copy',
                text: `${m.controls_copy()} GPG`,
                onClick: () => {
                  void writeToClipboard(gpgKey);
                },
              });
            } else {
              itemsProps.push({
                icon: 'download',
                text: m.controls_download(),
                onClick: () => {
                  if (rowData.key_type === 'gpg') {
                    downloadText(rowData.key as string, `${fileName}_gpg`, 'pub');
                  } else {
                    downloadText(rowData.key as string, `${fileName}_ssh`, 'pub');
                  }
                },
              });
              itemsProps.push({
                icon: 'copy',
                text: `${m.controls_copy()}`,
                onClick: () => {
                  void writeToClipboard(rowData.key as string);
                },
              });
            }
            const menuItems: MenuItemsGroup[] = [
              {
                items: [
                  ...itemsProps,
                  {
                    icon: 'edit',
                    text: m.controls_rename(),
                    onClick: () => {
                      openModal(ModalName.RenameAuthKey, {
                        id: rowData.id,
                        name: rowData.name,
                        username,
                        reservedNames: mapped.map((k) => k.name),
                      });
                    },
                  },
                  {
                    icon: 'delete',
                    testId: 'delete-key',
                    variant: 'danger',
                    text: m.controls_delete(),
                    onClick: () => {
                      openModal(ModalName.ConfirmAction, {
                        title: m.modal_delete_auth_key_title(),
                        contentMd: m.modal_delete_auth_key_content({
                          name: rowData.name,
                        }),
                        actionPromise: () =>
                          api.user.deleteAuthKey({ id: rowData.id, username }),
                        invalidateKeys: [['user', username, 'auth_key']],
                        submitProps: { text: m.controls_delete(), variant: 'critical' },
                        onSuccess: () =>
                          Snackbar.default(m.modal_delete_auth_key_success()),
                        onError: () => Snackbar.error(m.modal_delete_auth_key_error()),
                      });
                    },
                  },
                ],
              },
            ];
            return <TableEditCell menuItems={menuItems} />;
          },
        }),
      ]),
    [username, writeToClipboard, mapped],
  );

  const tableState = useTableState({
    id: TableId.ProfileAuthKeys,
    scope: username,
    initialSorting: [{ id: 'name', desc: false }],
  });
  const layout = useTableLayout({
    data: mapped,
    columns,
    state: tableState,
    disableSettings: true,
  });

  return (
    <TableLayout
      layout={layout}
      title={m.profile_auth_keys_header_title()}
      primaryAction={primaryAction}
      testId="profile-auth-keys-table"
    />
  );
};
