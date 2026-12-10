import { useMemo } from 'react';
import { m } from '../../../../paraglide/messages';
import api from '../../../../shared/api/api';
import type {
  GroupClientTrafficPolicies,
  GroupInfo,
  NetworkLocation,
  User,
} from '../../../../shared/api/types';
import { useTableLayout } from '../../../../shared/components/table/hooks/useTableLayout';
import { TableLayout } from '../../../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../../../shared/components/table/tableIds';
import { matchesSearch } from '../../../../shared/components/table/utils/matchesSearch';
import { Badge } from '../../../../shared/defguard-ui/components/Badge/Badge';
import type { ButtonProps } from '../../../../shared/defguard-ui/components/Button/types';
import type { MenuItemProps } from '../../../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../../../shared/defguard-ui/providers/snackbar/snackbar';
import { openModal } from '../../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../../shared/hooks/modalControls/modalTypes';

type Props = {
  groups: GroupInfo[];
  groupClientTrafficPolicies: GroupClientTrafficPolicies;
  locations: NetworkLocation[];
  users: User[];
};

type RowData = GroupInfo;

const columnHelper = createDgColumnHelper<RowData>();

const searchGroup = (group: RowData, query: string) => matchesSearch(query, group.name);

export const GroupsTable = ({
  groups,
  groupClientTrafficPolicies,
  locations,
  users,
}: Props) => {
  const reservedNames = useMemo(() => groups.map((g) => g.name), [groups]);

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.groups_col_name(),
          size: 250,
          enableSorting: true,
          sortFn: 'text',
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          size: 108,
          id: 'users_count',
          header: m.groups_col_users_count(),
          cell: (info) => {
            const row = info.row.original;
            return (
              <TableCell>
                <span>{row.members.length}</span>
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('is_admin', {
          size: 108,
          header: m.groups_col_type(),
          cell: (info) => {
            const isAdmin = info.getValue();
            return (
              <TableCell>
                {isAdmin && <Badge variant="success" text={m.groups_type_admin()} />}
                {!isAdmin && <Badge text={m.groups_type_user()} />}
              </TableCell>
            );
          },
        }),
        columnHelper.display({
          id: 'traffic_policy',
          size: 200,
          header: m.groups_col_traffic_policy(),
          cell: (info) => {
            const groupId = info.row.original.id;
            let policy = '-';
            if (groupClientTrafficPolicies.none.includes(groupId)) {
              policy = m.groups_traffic_policy_none();
            } else if (groupClientTrafficPolicies.disable_all_traffic.includes(groupId)) {
              policy = m.groups_traffic_policy_disable_all();
            } else if (groupClientTrafficPolicies.force_all_traffic.includes(groupId)) {
              policy = m.groups_traffic_policy_force_all();
            }
            return (
              <TableCell>
                <span>{policy}</span>
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('vpn_locations', {
          size: 350,
          header: m.groups_col_locations(),
          meta: {
            flex: true,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue().join(', ')}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'edit',
          size: tableEditColumnSize,
          header: '',
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
          cell: (info) => {
            const rowData = info.row.original;
            const menuItems: MenuItemProps[] = [
              {
                text: m.controls_edit(),
                icon: 'edit',
                onClick: () => {
                  openModal(ModalName.CreateEditGroup, {
                    reservedNames,
                    users,
                    groupInfo: rowData,
                  });
                },
              },
              {
                text: m.controls_delete(),
                icon: 'delete',
                variant: 'danger',
                onClick: () => {
                  const affectedLocations = locations.filter(
                    (location) =>
                      !location.allow_all_groups &&
                      location.allowed_groups.includes(rowData.name),
                  );
                  const blockedLocations = affectedLocations.filter(
                    (location) => location.allowed_groups.length === 1,
                  );
                  if (blockedLocations.length > 0) {
                    openModal(ModalName.ConfirmAction, {
                      title: m.modal_delete_group_title(),
                      contentMd: m.modal_delete_group_blocked_body({
                        name: rowData.name,
                      }),
                      actionPromise: () => api.group.deleteGroup(rowData.id),
                      invalidateKeys: [['group'], ['group-info'], ['network'], ['user']],
                      cancelProps: { text: m.controls_close() },
                    });
                    return;
                  }
                  openModal(ModalName.ConfirmAction, {
                    title: m.modal_delete_group_title(),
                    contentMd:
                      affectedLocations.length > 0
                        ? m.modal_delete_group_affected_locations_body({
                            name: rowData.name,
                          })
                        : m.modal_delete_group_body({ name: rowData.name }),
                    actionPromise: () => api.group.deleteGroup(rowData.id),
                    invalidateKeys: [['group'], ['group-info'], ['network'], ['user']],
                    submitProps: { text: m.controls_delete(), variant: 'critical' },
                    onSuccess: () => Snackbar.default(m.modal_delete_group_success()),
                    onError: () => Snackbar.error(m.modal_delete_group_error()),
                  });
                },
              },
            ];
            return <TableEditCell menuItems={[{ items: menuItems }]} />;
          },
        }),
      ]),
    [groupClientTrafficPolicies, locations, reservedNames, users],
  );

  const addButtonProps = useMemo(
    (): ButtonProps => ({
      iconLeft: 'add-user',
      text: m.groups_add(),
      testId: 'add-new-group',
      onClick: () => {
        openModal(ModalName.CreateEditGroup, {
          reservedNames,
          users,
        });
      },
    }),
    [reservedNames, users],
  );

  const layout = useTableLayout({
    id: TableId.Groups,
    data: groups,
    columns,
    search: { placeholder: m.groups_search_placeholder() },
    searchFn: searchGroup,
  });

  return (
    <TableLayout
      layout={layout}
      title={m.groups_table_title()}
      primaryAction={addButtonProps}
      testId="groups-table"
    />
  );
};
