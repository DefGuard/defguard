import { useMutation, useQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useCallback, useMemo } from 'react';
import { m } from '../../paraglide/messages';
import { AclListTab, type AclListTabValue } from '../../shared/aclTabs';
import api from '../../shared/api/api';
import {
  type AclAlias,
  AclProtocolName,
  type AclRule,
  type LicenseInfo,
} from '../../shared/api/types';
import { TableValuesListCell } from '../../shared/components/TableValuesListCell/TableValuesListCell';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../shared/components/table/tableIds';
import { matchesSearch } from '../../shared/components/table/utils/matchesSearch';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import { ButtonMenu } from '../../shared/defguard-ui/components/ButtonMenu/MenuButton';
import type { MenuItemsGroup } from '../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
import { openModal } from '../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../shared/hooks/modalControls/modalTypes';
import { getLicenseInfoQueryOptions } from '../../shared/query';
import { canUseBusinessFeature, licenseActionCheck } from '../../shared/utils/license';
import { resourceById } from '../../shared/utils/resourceById';
import { ruleNamesByResourceId } from '../../shared/utils/ruleNamesByResourceId';
import { useAclBulkActions } from '../Acl/hooks/useAclBulkActions';

type RowData = AclAlias;

const columnHelper = createDgColumnHelper<RowData>();

type Props = {
  data: RowData[];
  rules: AclRule[];
  tab: AclListTabValue;
  title: string;
  license: LicenseInfo | null | undefined;
  primaryAction?: ButtonProps;
  enableSearch?: boolean;
  disableBlockedModal?: boolean;
};

export const AliasTable = ({
  data: rowData,
  rules,
  tab,
  title,
  license,
  primaryAction,
  enableSearch = false,
  disableBlockedModal = false,
}: Props) => {
  const navigate = useNavigate();

  const { data: licenseInfo, isFetching: isLicenseFetching } = useQuery(
    getLicenseInfoQueryOptions,
  );

  const rulesById = useMemo(() => resourceById(rules), [rules]);
  const rulesByAliasId = useMemo(
    () => ruleNamesByResourceId(rules, (rule) => rule.aliases),
    [rules],
  );

  const { mutate: applyAliases } = useMutation({
    mutationFn: api.acl.alias.applyAliases,
    meta: {
      invalidate: ['acl'],
    },
  });

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.acl_alias_col_name(),
          enableSorting: true,
          sortFn: 'text',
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
        columnHelper.accessor('addresses', {
          header: m.acl_alias_col_cidr_range_address(),
          enableSorting: false,
          size: 430,
          cell: (info) => {
            const value = info.getValue();
            return <TableValuesListCell values={value.split(',')} />;
          },
        }),
        columnHelper.accessor('ports', {
          header: m.acl_col_ports(),
          enableSorting: false,
          size: 145,
          cell: (info) => <TableValuesListCell values={info.getValue().split(',')} />,
        }),
        columnHelper.accessor('protocols', {
          header: m.acl_col_protocols(),
          enableSorting: false,
          size: 163,
          cell: (info) => {
            const value = info.getValue();
            if (value.length === 0) {
              return (
                <TableCell>
                  <span>{m.acl_protocols_all()}</span>
                </TableCell>
              );
            }
            const nameMap = value.map((protocol) => AclProtocolName[protocol]);
            return <TableValuesListCell values={nameMap} />;
          },
        }),
        columnHelper.accessor('rules', {
          header: m.acl_col_used_in_rules(),
          size: 400,
          enableSorting: false,
          cell: (info) => {
            const row = info.row.original;
            const aliasId = row.parent_id ?? row.id;
            const inRules = rulesByAliasId[aliasId] ?? [];
            return <TableValuesListCell values={inRules} />;
          },
        }),
        columnHelper.display({
          id: 'edit',
          header: '',
          enableSorting: false,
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
                    testId: 'alias-row-edit',
                    onClick: () => {
                      if (licenseInfo === undefined) return;
                      licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                        navigate({
                          to: '/acl/edit-alias',
                          search: {
                            alias: row.id,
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
                    testId: 'alias-row-delete',
                    disabled: disableBlockedModal && row.rules.length > 0,
                    onClick: () => {
                      if (licenseInfo === undefined) return;
                      licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                        if (row.rules.length > 0) {
                          const ruleNames = row.rules.map(
                            (ruleId) =>
                              rulesById?.[ruleId]?.name ??
                              m.acl_rule_fallback_name({ id: ruleId }),
                          );
                          openModal(ModalName.DeleteAliasDestinationBlocked, {
                            title: m.modal_delete_acl_blocked_title(),
                            description: m.modal_delete_acl_alias_blocked_body(),
                            rules: ruleNames,
                          });
                          return;
                        }
                        openModal(ModalName.DeleteAliasDestinationConfirm, {
                          title: m.modal_delete_acl_alias_title(),
                          description: m.modal_delete_acl_alias_body(),
                          target: {
                            kind: 'alias',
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
                testId: 'alias-row-duplicate',
                onClick: () => {
                  if (licenseInfo === undefined) return;
                  licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                    navigate({
                      to: '/acl/add-alias',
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
                testId: 'alias-row-deploy',
                onClick: () => {
                  if (licenseInfo === undefined) return;
                  licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
                    applyAliases([row.id]);
                  });
                },
              });
            }
            return (
              <TableEditCell
                menuItems={menuItems}
                disabled={isLicenseFetching}
                testId="alias-row-menu"
              />
            );
          },
        }),
      ]),
    [
      rulesById,
      rulesByAliasId,
      applyAliases,
      disableBlockedModal,
      navigate,
      isLicenseFetching,
      licenseInfo,
      tab,
    ],
  );

  const searchAlias = useCallback(
    (alias: RowData, query: string) =>
      matchesSearch(
        query,
        alias.name,
        ...(rulesByAliasId[alias.parent_id ?? alias.id] ?? []),
      ),
    [rulesByAliasId],
  );

  const tableState = useTableState({
    id: TableId.Aliases,
    initialSorting: [{ id: 'name', desc: false }],
  });
  const layout = useTableLayout({
    data: rowData,
    columns,
    state: tableState,
    search: enableSearch,
    searchFn: searchAlias,
    rowSelection: true,
    getRowId: (row) => String(row.id),
  });
  const { getSelectedRows, resetSelection } = layout;
  const selectedAliases = getSelectedRows();

  const bulkMenuItems = useAclBulkActions({
    kind: 'alias',
    selected: selectedAliases,
    variant: tab,
    license,
    clearSelection: resetSelection,
  });

  return (
    <TableLayout
      layout={layout}
      title={title}
      primaryAction={primaryAction}
      testId={`aliases-${tab}-table`}
      actions={
        selectedAliases.length > 0 && (
          <ButtonMenu
            variant="outlined"
            text={m.acl_aliases_bulk_actions()}
            iconRight="arrow-small"
            iconRightRotation="down"
            placement="bottom-start"
            testId="aliases-bulk-actions"
            menuItems={bulkMenuItems}
          />
        )
      }
    />
  );
};
