import './RulesTable.scss';
import { useMutation } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { cloneDeep } from 'radashi';
import { useCallback, useMemo } from 'react';
import { m } from '../../paraglide/messages';
import { AclListTab, type AclListTabValue } from '../../shared/aclTabs';
import api from '../../shared/api/api';
import {
  type AclAlias,
  type AclDestination,
  type AclRule,
  AclStatus,
  type AclStatusValue,
  type LicenseInfo,
  type NetworkLocation,
  type ResourceById,
} from '../../shared/api/types';
import { TableValuesListCell } from '../../shared/components/TableValuesListCell/TableValuesListCell';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../shared/components/table/tableIds';
import { matchesSearch } from '../../shared/components/table/utils/matchesSearch';
import { Badge } from '../../shared/defguard-ui/components/Badge/Badge';
import { BadgeVariant } from '../../shared/defguard-ui/components/Badge/types';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import { ButtonMenu } from '../../shared/defguard-ui/components/ButtonMenu/MenuButton';
import type {
  MenuItemProps,
  MenuItemsGroup,
} from '../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../shared/defguard-ui/providers/snackbar/snackbar';
import { displayDate } from '../../shared/utils/displayDate';
import { canUseBusinessFeature, licenseActionCheck } from '../../shared/utils/license';
import { useAclBulkActions } from '../Acl/hooks/useAclBulkActions';

type RowData = AclRule;

const columnHelper = createDgColumnHelper<RowData>();

const searchRule = (rule: RowData, query: string) =>
  matchesSearch(query, rule.name, rule.modified_by);

type Props = {
  license: LicenseInfo | null;
  aliases: ResourceById<AclAlias>;
  destinations: ResourceById<AclDestination>;
  locations: ResourceById<NetworkLocation>;
  data: AclRule[];
  title: string;
  buttonProps: ButtonProps;
  variant: AclListTabValue;
  enableSearch?: boolean;
};

const setRuleEnabled = async (id: number, enabled: boolean) => {
  const rule = cloneDeep((await api.acl.rule.getRule(id)).data);
  rule.enabled = enabled;
  return api.acl.rule.editRule(rule);
};

export const RulesTable = ({
  title,
  buttonProps,
  aliases,
  destinations,
  locations,
  data,
  license,
  variant,
  enableSearch = false,
}: Props) => {
  const navigate = useNavigate();

  const renderResourceBadge = useCallback(
    (marker: 'A' | 'D', key: string, text: string) => (
      <Badge
        className="rules-table-destination-badge"
        data-marker={marker}
        variant={BadgeVariant.Neutral}
        text={text}
        key={key}
      />
    ),
    [],
  );

  const { mutate: deleteRule } = useMutation({
    mutationFn: api.acl.rule.deleteRule,
    meta: {
      invalidate: ['acl'],
    },
  });

  const { mutate: toggleRule } = useMutation({
    mutationFn: ({ id, enabled }: { id: number; enabled: boolean }) =>
      setRuleEnabled(id, enabled),
    meta: {
      invalidate: ['acl'],
    },
  });

  const { mutate: deployRule } = useMutation({
    mutationFn: api.acl.rule.applyRules,
    onSuccess: () => {
      Snackbar.default(m.acl_rules_deploy_success());
    },
    meta: {
      invalidate: ['acl'],
    },
  });

  const tableState = useTableState({
    id: TableId.Rules,
    initialSorting: [{ id: 'name', desc: false }],
  });

  const renderStatusCell = useCallback(
    (ruleState: AclStatusValue, isEnabled: boolean) => {
      if (ruleState === AclStatus.Applied) {
        return (
          <TableCell>
            {isEnabled ? (
              <Badge variant={BadgeVariant.Success} text={m.state_active()} />
            ) : (
              <Badge variant={BadgeVariant.Critical} text={m.state_disabled()} />
            )}
          </TableCell>
        );
      }

      if (ruleState === AclStatus.Deleted) {
        return (
          <TableCell>
            <Badge variant={BadgeVariant.Critical} text={m.acl_rules_state_deleted()} />
          </TableCell>
        );
      } else {
        return (
          <TableCell>
            <Badge variant={BadgeVariant.Warning} text={ruleState} />
          </TableCell>
        );
      }
    },
    [],
  );

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.acl_rules_col_name(),
          enableSorting: true,
          sortFn: 'text',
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
          id: 'predefined-destinations',
          header: m.acl_rules_col_predefined_destinations(),
          size: 300,
          cell: (info) => {
            const row = info.row.original;
            return (
              <TableCell className="rules-table-destination-cell">
                {row.destinations.map((destinationId) => {
                  const destination = destinations[destinationId];
                  if (!destination) return null;
                  return renderResourceBadge(
                    'D',
                    `destination-${destinationId}`,
                    destination.name,
                  );
                })}
              </TableCell>
            );
          },
        }),
        columnHelper.display({
          id: 'manual-destinations',
          header: m.acl_rules_col_manual_destination(),
          size: 300,
          cell: (info) => {
            const row = info.row.original;

            if (!row.use_manual_destination_settings) {
              return <TableCell className="rules-table-destination-cell" />;
            }

            const manualAddresses = row.addresses.trim();
            const hasManualAddresses = manualAddresses.length > 0;

            return (
              <TableCell>
                {row.any_address ? (
                  <span>{m.acl_destination_any_address()}</span>
                ) : (
                  hasManualAddresses && <span>{manualAddresses}</span>
                )}
                {row.aliases.map((aliasId) => {
                  const alias = aliases[aliasId];
                  if (!alias) return null;
                  return renderResourceBadge('A', `alias-${aliasId}`, alias.name);
                })}
              </TableCell>
            );
          },
        }),
        columnHelper.display({
          id: 'locations',
          header: m.acl_rules_col_locations(),
          minSize: 220,
          cell: (info) => {
            const row = info.row.original;
            if (row.all_locations) {
              return (
                <TableCell>
                  <Badge
                    variant={BadgeVariant.Success}
                    text={m.acl_rules_all_locations()}
                    icon="check-filled"
                  />
                </TableCell>
              );
            }
            const locationNames = row.locations
              .map((locationId) => locations[locationId]?.name ?? '')
              .filter((name) => name.length);

            return <TableValuesListCell values={locationNames} />;
          },
        }),
        columnHelper.accessor('modified_at', {
          size: 175,
          header: m.edges_col_last_modified(),
          enableSorting: true,
          sortFn: 'dateIso',
          cell: (info) => (
            <TableCell>
              <span>{displayDate(info.getValue())}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('modified_by', {
          size: 175,
          header: m.edges_col_modified_by(),
          enableSorting: true,
          sortFn: 'text',
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'status',
          header: m.col_status(),
          size: 125,
          minSize: 125,
          enableSorting: false,
          cell: (info) => {
            const row = info.row.original;
            return renderStatusCell(row.state, row.enabled);
          },
        }),
        columnHelper.display({
          id: 'edit',
          header: '',
          size: tableEditColumnSize,
          enableSorting: false,
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
          cell: (info) => {
            const row = info.row.original;
            const topItems: MenuItemProps[] = [
              {
                icon: 'edit',
                text: m.controls_edit(),
                onClick: () => {
                  licenseActionCheck(canUseBusinessFeature(license), () => {
                    navigate({
                      to: '/acl/edit-rule',
                      search: {
                        rule: row.id,
                        tab: variant,
                      },
                    });
                  });
                },
              },
            ];
            switch (variant) {
              case AclListTab.Deployed:
                if (row.enabled) {
                  topItems.push({
                    icon: 'disabled',
                    text: m.controls_disable(),
                    onClick: () => {
                      licenseActionCheck(canUseBusinessFeature(license), () => {
                        toggleRule({ id: row.id, enabled: false });
                      });
                    },
                  });
                } else {
                  topItems.push({
                    icon: 'check',
                    text: m.controls_enable(),
                    onClick: () => {
                      licenseActionCheck(canUseBusinessFeature(license), () => {
                        toggleRule({ id: row.id, enabled: true });
                      });
                    },
                  });
                }
                topItems.push({
                  icon: 'duplicate',
                  text: m.controls_duplicate(),
                  testId: 'rule-row-duplicate',
                  onClick: () => {
                    licenseActionCheck(canUseBusinessFeature(license), () => {
                      navigate({
                        to: '/acl/add-rule',
                        search: {
                          duplicate: row.id,
                          tab: variant,
                        },
                      });
                    });
                  },
                });
                break;
              case AclListTab.Pending:
                topItems.push({
                  icon: 'deploy',
                  text: m.controls_deploy(),

                  onClick: () => {
                    licenseActionCheck(canUseBusinessFeature(license), () => {
                      deployRule([row.id]);
                    });
                  },
                });
                break;
            }
            const menuItems: MenuItemsGroup[] = [
              {
                items: topItems,
              },
              {
                items: [
                  {
                    icon: 'delete',
                    variant: 'danger',
                    text: m.controls_delete(),
                    onClick: () => {
                      licenseActionCheck(canUseBusinessFeature(license), () => {
                        deleteRule(row.id);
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
    [
      aliases,
      destinations,
      deleteRule,
      locations,
      navigate,
      renderStatusCell,
      renderResourceBadge,
      license,
      variant,
      toggleRule,
      deployRule,
    ],
  );

  const layout = useTableLayout({
    data,
    columns,
    state: tableState,
    search: enableSearch,
    searchFn: searchRule,
    rowSelection: true,
    getRowId: (row) => String(row.id),
  });
  const { getSelectedRows, resetSelection } = layout;
  const selectedRules = getSelectedRows();

  const bulkMenuItems = useAclBulkActions({
    kind: 'rule',
    selected: selectedRules,
    variant,
    license,
    clearSelection: resetSelection,
  });

  return (
    <TableLayout
      layout={layout}
      title={title}
      primaryAction={buttonProps}
      testId={`rules-${variant}-table`}
      actions={
        selectedRules.length > 0 && (
          <ButtonMenu
            variant="outlined"
            text={m.acl_rules_bulk_actions()}
            iconRight="arrow-small"
            iconRightRotation="down"
            placement="bottom-start"
            testId="rules-bulk-actions"
            menuItems={bulkMenuItems}
          />
        )
      }
    />
  );
};
