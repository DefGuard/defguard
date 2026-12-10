import { useMemo } from 'react';
import { m } from '../../../../../../../paraglide/messages';
import api from '../../../../../../../shared/api/api';
import type { ApiToken } from '../../../../../../../shared/api/types';
import { useTableLayout } from '../../../../../../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../../../../../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../../../../../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../../../../../../shared/components/table/tableIds';
import type { ButtonProps } from '../../../../../../../shared/defguard-ui/components/Button/types';
import { tableEditColumnSize } from '../../../../../../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../../../../../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../../../../../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../../../../../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../../../../../../shared/defguard-ui/providers/snackbar/snackbar';
import { openModal } from '../../../../../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../../../../../shared/hooks/modalControls/modalTypes';
import { displayDate } from '../../../../../../../shared/utils/displayDate';
import { useUserProfile } from '../../../../hooks/useUserProfilePage';

type RowData = ApiToken;

const columnHelper = createDgColumnHelper<RowData>();

type Props = {
  primaryAction: ButtonProps;
};

export const ProfileApiTokensTable = ({ primaryAction }: Props) => {
  const username = useUserProfile((s) => s.user.username);
  const data = useUserProfile((s) => s.apiTokens);

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          enableSorting: true,
          sortFn: 'text',
          header: m.profile_api_tokens_col_name(),
          size: 300,
          meta: {
            flex: true,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('created_at', {
          header: m.col_created_at(),
          size: 175,
          enableSorting: true,
          sortFn: 'dateIso',
          cell: (info) => (
            <TableCell>
              <span>{displayDate(info.getValue())}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'edit',
          header: '',
          size: tableEditColumnSize,
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
          cell: (info) => {
            const rowData = info.row.original;

            return (
              <TableEditCell
                menuItems={[
                  {
                    items: [
                      {
                        icon: 'edit',
                        testId: 'edit',
                        text: m.controls_rename(),
                        onClick: () => {
                          openModal(ModalName.RenameApiToken, {
                            id: rowData.id,
                            name: rowData.name,
                            username,
                          });
                        },
                      },
                      {
                        icon: 'delete',
                        testId: 'delete',
                        variant: 'danger',
                        text: m.controls_delete(),
                        onClick: () => {
                          openModal(ModalName.ConfirmAction, {
                            title: m.modal_delete_api_token_title(),
                            contentMd: m.modal_delete_api_token_content({
                              name: rowData.name,
                            }),
                            actionPromise: () =>
                              api.user.deleteApiToken({ id: rowData.id, username }),
                            invalidateKeys: [['user', username, 'api_token']],
                            submitProps: {
                              text: m.controls_delete(),
                              variant: 'critical',
                            },
                            onSuccess: () =>
                              Snackbar.default(m.modal_delete_api_token_success()),
                            onError: () =>
                              Snackbar.error(m.modal_delete_api_token_error()),
                          });
                        },
                      },
                    ],
                  },
                ]}
              />
            );
          },
        }),
      ]),
    [username],
  );

  const tableState = useTableState({
    id: TableId.ProfileApiTokens,
    scope: username,
    initialSorting: [{ id: 'name', desc: false }],
  });
  const layout = useTableLayout({
    data,
    columns,
    state: tableState,
    disableSettings: true,
  });

  return (
    <TableLayout
      layout={layout}
      title={m.profile_api_tokens_title()}
      primaryAction={primaryAction}
      testId="profile-api-tokens-table"
    />
  );
};
