import { useMutation, useQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useCallback, useMemo } from 'react';
import { m } from '../../../paraglide/messages';
import { AclListTab, type AclListTabValue } from '../../../shared/aclTabs';
import api from '../../../shared/api/api';
import {
  type AclDestination,
  AclProtocolName,
  type AclRule,
} from '../../../shared/api/types';
import { TableValuesListCell } from '../../../shared/components/TableValuesListCell/TableValuesListCell';
import { useTableLayout } from '../../../shared/components/table/hooks/useTableLayout';
import { TableLayout } from '../../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../../shared/components/table/tableIds';
import { matchesSearch } from '../../../shared/components/table/utils/matchesSearch';
import type { ButtonProps } from '../../../shared/defguard-ui/components/Button/types';
import { ButtonMenu } from '../../../shared/defguard-ui/components/ButtonMenu/MenuButton';
import type { MenuItemsGroup } from '../../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../../shared/defguard-ui/components/table/tableFeatures';
import { isPresent } from '../../../shared/defguard-ui/utils/isPresent';
import { openModal } from '../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../shared/hooks/modalControls/modalTypes';
import { getLicenseInfoQueryOptions } from '../../../shared/query';
import { canUseBusinessFeature, licenseActionCheck } from '../../../shared/utils/license';
import { resourceById } from '../../../shared/utils/resourceById';
import { ruleNamesByResourceId } from '../../../shared/utils/ruleNamesByResourceId';
import { useAclBulkActions } from '../../Acl/hooks/useAclBulkActions';

type Props = {
  title: string;
  destinations: AclDestination[];
  rules: AclRule[];
  tab: AclListTabValue;
  primaryProps: ButtonProps;
  enableSearch?: boolean;
  disableBlockedModal?: boolean;
};

type RowData = AclDestination;

const columnHelper = createDgColumnHelper<RowData>();

export const DestinationsTable = ({
  primaryProps,
  destinations,
  rules,
  tab,
  title,
  enableSearch = false,
  disableBlockedModal = false,
}: Props) => {
  const rulesById = useMemo(() => resourceById(rules), [rules]);
  const rulesByDestinationId = useMemo(
    () => ruleNamesByResourceId(rules, (rule) => rule.destinations),
    [rules],
  );
  const navigate = useNavigate();

  const { data: licenseInfo, isFetching: licenseFetching } = useQuery(
    getLicenseInfoQueryOptions,
  );

  const { mutate: applyDestinations } = useMutation({
    mutationFn: api.acl.destination.applyDestinations,
    meta: {
      invalidate: ['acl'],
    },
  });
  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.acl_destination_col_name(),
          size: 210,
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
          id: 'destinations',
          header: m.acl_destination_col_addresses(),
          size: 300,
          cell: (info) => {
            const row = info.row.original;
            if (row.any_address) {
              return (
                <TableCell>
                  <span>{m.acl_destination_any_address()}</span>
                </TableCell>
              );
            }
            return <TableValuesListCell values={row.addresses.split(',')} />;
          },
        }),
        columnHelper.display({
          id: 'ports',
          header: m.acl_col_ports(),
          size: 230,
          cell: (info) => {
            const row = info.row.original;
            if (row.any_port) {
              return (
                <TableCell>
                  <span>{m.acl_destination_any_port()}</span>
                </TableCell>
              );
            }
            return <TableValuesListCell values={row.ports.split(',')} />;
          },
        }),
        columnHelper.display({
          id: 'protocols',
          header: m.acl_col_protocols(),
          size: 230,
          cell: (info) => {
            const row = info.row.original;
            if (row.any_protocol) {
              return (
                <TableCell>
                  <span>{m.acl_destination_any_protocol()}</span>
                </TableCell>
              );
            }
            const display = row.protocols.map((protocol) => AclProtocolName[protocol]);
            return <TableValuesListCell values={display} />;
          },
        }),
        columnHelper.display({
          id: 'rules',
          header: m.acl_col_used_in_rules(),
          size: 500,
          cell: (info) => {
            if (!isPresent(rulesById)) return null;
            const row = info.row.original;
            const destinationId = row.parent_id ?? row.id;
            const display = rulesByDestinationId[destinationId] ?? [];
            return <TableValuesListCell values={display} />;
          },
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
            const row = info.row.original;
            const menuItems: MenuItemsGroup[] = [
              {
                items: [
                  {
                    text: m.controls_edit(),
                    icon: 'edit',
                    testId: 'destination-row-edit',
                    onClick: () => {
                      if (licenseInfo === undefined) return;
                      licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                        navigate({
                          to: '/acl/edit-destination',
                          search: {
                            destination: row.id,
                            tab,
                          },
                        });
                      });
                    },
                  },
                  {
                    text: m.controls_delete(),
                    icon: 'delete',
                    variant: 'danger',
                    testId: 'destination-row-delete',
                    disabled: disableBlockedModal && row.rules.length > 0,
                    onClick: () => {
                      if (licenseInfo === undefined) return;
                      licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                        if (row.rules.length > 0) {
                          const ruleNames = isPresent(rulesById)
                            ? row.rules.map(
                                (ruleId) =>
                                  rulesById[ruleId]?.name ??
                                  m.acl_rule_fallback_name({ id: ruleId }),
                              )
                            : row.rules.map((ruleId) =>
                                m.acl_rule_fallback_name({ id: ruleId }),
                              );
                          openModal(ModalName.DeleteAliasDestinationBlocked, {
                            title: m.modal_delete_acl_blocked_title(),
                            description: m.modal_delete_acl_destination_blocked_body(),
                            rules: ruleNames,
                          });
                          return;
                        }
                        openModal(ModalName.DeleteAliasDestinationConfirm, {
                          title: m.modal_delete_acl_destination_title(),
                          description: m.modal_delete_acl_destination_body(),
                          target: {
                            kind: 'destination',
                            id: row.id,
                          },
                        });
                      });
                    },
                  },
                ],
              },
            ];
            if (tab === AclListTab.Deployed) {
              menuItems[0].items.splice(1, 0, {
                text: m.controls_duplicate(),
                icon: 'duplicate',
                testId: 'destination-row-duplicate',
                onClick: () => {
                  if (licenseInfo === undefined) return;
                  licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                    navigate({
                      to: '/acl/add-destination',
                      search: {
                        duplicate: row.id,
                        tab,
                      },
                    });
                  });
                },
              });
            }
            if (row.state === 'Modified') {
              menuItems[0].items.splice(1, 0, {
                text: m.controls_deploy(),
                icon: 'deploy',
                testId: 'destination-row-deploy',
                onClick: () => {
                  if (licenseInfo === undefined) return;
                  licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                    applyDestinations([row.id]);
                  });
                },
              });
            }
            return (
              <TableEditCell
                menuItems={menuItems}
                disabled={licenseFetching}
                testId="destination-row-menu"
              />
            );
          },
        }),
      ]),
    [
      navigate,
      rulesById,
      rulesByDestinationId,
      licenseFetching,
      licenseInfo,
      disableBlockedModal,
      applyDestinations,
      tab,
    ],
  );

  const searchDestination = useCallback(
    (destination: RowData, query: string) =>
      matchesSearch(
        query,
        destination.name,
        ...(rulesByDestinationId[destination.parent_id ?? destination.id] ?? []),
      ),
    [rulesByDestinationId],
  );

  const layout = useTableLayout({
    id: TableId.Destinations,
    data: destinations,
    columns,
    search: enableSearch,
    searchFn: searchDestination,
    rowSelection: true,
    getRowId: (row) => String(row.id),
  });
  const { getSelectedRows, resetSelection } = layout;
  const selected = getSelectedRows();

  const bulkMenuItems = useAclBulkActions({
    kind: 'destination',
    selected,
    variant: tab,
    license: licenseInfo,
    clearSelection: resetSelection,
  });

  return (
    <TableLayout
      layout={layout}
      title={title}
      primaryAction={primaryProps}
      testId={`destinations-${tab}-table`}
      actions={
        selected.length > 0 && (
          <ButtonMenu
            variant="outlined"
            text={m.acl_destinations_bulk_actions()}
            iconRight="arrow-small"
            iconRightRotation="down"
            placement="bottom-start"
            testId="destinations-bulk-actions"
            menuItems={bulkMenuItems}
          />
        )
      }
    />
  );
};
