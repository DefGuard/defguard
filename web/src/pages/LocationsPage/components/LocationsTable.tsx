import { useSuspenseQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useMemo } from 'react';
import { m } from '../../../paraglide/messages';
import api from '../../../shared/api/api';
import {
  LicenseFeature,
  LocationServiceMode,
  type NetworkLocation,
} from '../../../shared/api/types';
import { GatewaysStatusBadge } from '../../../shared/components/GatewaysStatusBadge/GatewaysStatusBadge';
import { TableValuesListCell } from '../../../shared/components/TableValuesListCell/TableValuesListCell';
import { useTableLayout } from '../../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../../shared/components/table/tableIds';
import { matchesSearch } from '../../../shared/components/table/utils/matchesSearch';
import { Badge } from '../../../shared/defguard-ui/components/Badge/Badge';
import type { ButtonProps } from '../../../shared/defguard-ui/components/Button/types';
import { Helper } from '../../../shared/defguard-ui/components/Helper/Helper';
import { Icon } from '../../../shared/defguard-ui/components/Icon';
import { tableEditColumnSize } from '../../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../../shared/defguard-ui/providers/snackbar/snackbar';
import { ThemeVariable } from '../../../shared/defguard-ui/types';
import { isPresent } from '../../../shared/defguard-ui/utils/isPresent';
import { openModal } from '../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../shared/hooks/modalControls/modalTypes';
import {
  getLicenseInfoQueryOptions,
  getLocationsQueryOptions,
} from '../../../shared/query';
import {
  canUseBusinessFeature,
  canUseEnterpriseFeature,
  type LicenseCheckResult,
  licenseActionCheck,
  tierLicenseCheck,
} from '../../../shared/utils/license';
import { useGatewayWizardStore } from '../../GatewaySetupPage/useGatewayWizardStore';

type RowData = NetworkLocation;

const columnHelper = createDgColumnHelper<RowData>();

const searchLocation = (location: RowData, query: string) =>
  matchesSearch(query, location.name);

export const LocationsTable = () => {
  const { data: locations } = useSuspenseQuery(getLocationsQueryOptions);
  const { data: license } = useSuspenseQuery(getLicenseInfoQueryOptions);
  const navigate = useNavigate();
  const tableState = useTableState({
    id: TableId.Locations,
    initialSorting: [{ id: 'name', desc: false }],
  });

  const addButtonProps = useMemo(
    (): ButtonProps => ({
      text: m.location_add(),
      iconLeft: 'add-location',
      testId: 'add-location',
      onClick: () => {
        if (
          license?.limits &&
          license.limits.locations.current >= license.limits.locations.limit
        ) {
          openModal(ModalName.LimitReached);
        } else {
          openModal(ModalName.AddLocation, {
            license,
          });
        }
      },
    }),
    [license],
  );

  const columns = useMemo(() => {
    // Apply the same license gate as the server before opening the editor.
    const editLock = (
      location: NetworkLocation,
    ): { check: LicenseCheckResult; message: string } | undefined => {
      const serviceCheck = canUseEnterpriseFeature(
        license,
        LicenseFeature.ServiceLocations,
      );
      if (
        location.service_location_mode !== LocationServiceMode.Disabled &&
        !serviceCheck.result
      ) {
        return {
          check: serviceCheck,
          message: m.location_service_location_missing_license(),
        };
      }
      const mfaCheck = tierLicenseCheck(license, location.mfa_required_tier);
      if (isPresent(mfaCheck) && !mfaCheck.result) {
        return { check: mfaCheck, message: m.location_mfa_missing_license() };
      }
      return undefined;
    };

    const navigateToEdit = (location: NetworkLocation) => {
      navigate({
        to: '/locations/$locationId/edit',
        params: {
          locationId: location.id.toString(),
        },
      });
    };

    return columnHelper.columns([
      columnHelper.accessor('name', {
        header: m.form_label_name(),
        enableSorting: true,
        sortFn: 'text',
        size: 200,
        meta: {
          flex: true,
        },
        cell: (info) => {
          const lock = editLock(info.row.original);
          return (
            <TableCell>
              {isPresent(lock) && (
                <Helper icon="lock-closed" color={null}>
                  <p>{lock.message}</p>
                </Helper>
              )}
              <span>{info.getValue()}</span>
            </TableCell>
          );
        },
      }),
      columnHelper.accessor('gateways', {
        header: m.location_col_gateway_status(),
        size: 175,
        minSize: 175,
        cell: (info) => (
          <TableCell>
            <GatewaysStatusBadge data={info.getValue() ?? []} />
          </TableCell>
        ),
      }),
      columnHelper.accessor('endpoint', {
        header: m.location_col_gateway_ip(),
        size: 200,
        cell: (info) => {
          return (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          );
        },
      }),
      columnHelper.accessor('acl_enabled', {
        header: m.cmp_nav_group_firewall(),
        cell: (info) => (
          <TableCell className="cell-with-check-icons">
            {info.getValue() && canUseBusinessFeature(license).result ? (
              <Icon icon="check-filled" staticColor={ThemeVariable.FgSuccess} />
            ) : (
              <Icon icon="disabled" />
            )}
          </TableCell>
        ),
      }),
      columnHelper.accessor('address', {
        header: m.location_col_vpn_network(),
        size: 250,
        cell: (info) => <TableValuesListCell values={info.getValue()} />,
      }),
      columnHelper.accessor('mfa_enabled', {
        header: m.location_col_mfa(),
        cell: (info) => (
          <TableCell className="cell-with-check-icons">
            {info.getValue() ? (
              <Icon icon="check-filled" staticColor={ThemeVariable.FgSuccess} />
            ) : (
              <Icon icon="disabled" />
            )}
          </TableCell>
        ),
      }),
      columnHelper.accessor('service_location_mode', {
        header: m.location_col_type(),
        enableSorting: true,
        sortFn: 'text',
        cell: (info) => {
          switch (info.getValue()) {
            case 'disabled':
              return (
                <TableCell>
                  <span>{m.location_type_regular()}</span>
                </TableCell>
              );
            case 'prelogon':
              return (
                <TableCell>
                  <span>{m.location_type_prelogon()}</span>
                </TableCell>
              );
            case 'alwayson':
              return (
                <TableCell>
                  <span>{m.location_type_always()}</span>
                </TableCell>
              );
          }
        },
      }),
      columnHelper.accessor('fwmark', {
        header: m.location_col_fwmark(),
        cell: (info) => (
          <TableCell>
            <span>0x{info.getValue().toString(16)}</span>
          </TableCell>
        ),
      }),
      columnHelper.accessor('mtu', {
        header: m.location_col_mtu(),
        cell: (info) => (
          <TableCell>
            <span>{info.getValue()}</span>
          </TableCell>
        ),
      }),
      columnHelper.accessor('allowed_groups', {
        header: m.location_col_allowed_groups(),
        size: 400,
        minSize: 200,
        cell: (info) => {
          const value = info.getValue();
          const len = value?.length ?? 0;
          const allowAllGroups = info.row.original.allow_all_groups;
          return (
            <TableCell>
              {allowAllGroups && (
                <Badge
                  showIcon
                  icon="status-available"
                  variant="success"
                  text={m.location_allowed_groups_all()}
                />
              )}
              {!allowAllGroups && len > 0 && <span>{info.getValue()?.join(', ')}</span>}
            </TableCell>
          );
        },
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
          const row = info.row.original;
          return (
            <TableEditCell
              menuItems={[
                {
                  items: [
                    {
                      icon: 'edit',
                      text: m.controls_edit(),
                      onClick: () => {
                        const lock = editLock(row);
                        if (lock === undefined) {
                          navigateToEdit(row);
                          return;
                        }

                        if (license?.expired) {
                          openModal(ModalName.LicenseExpired, {
                            licenseTier: license.tier,
                          });
                          return;
                        }

                        licenseActionCheck(lock.check, () => navigateToEdit(row));
                      },
                    },
                    {
                      icon: 'network-settings',
                      text: m.location_action_gateway_setup(),
                      onClick: async () => {
                        // more than 1 gateway per location requires the enterprise HA feature
                        const action = () => {
                          useGatewayWizardStore.getState().start({ network_id: row.id });
                          navigate({
                            to: '/setup-gateway',
                          });
                        };
                        if (row.gateways.length >= 1) {
                          licenseActionCheck(
                            canUseEnterpriseFeature(license, LicenseFeature.ComponentHa),
                            action,
                          );
                        } else {
                          action();
                        }
                      },
                    },
                  ],
                },
                {
                  items: [
                    {
                      icon: 'delete',
                      text: m.controls_delete(),
                      variant: 'danger',
                      onClick: () => {
                        openModal(ModalName.ConfirmAction, {
                          title: m.modal_delete_location_title(),
                          contentMd: m.modal_delete_location_body({ name: row.name }),
                          actionPromise: () => api.location.deleteLocation(row.id),
                          invalidateKeys: [
                            ['network'],
                            ['gateway'],
                            ['enterprise_info'],
                            ['mfa-flow'],
                          ],
                          submitProps: { text: m.controls_delete(), variant: 'critical' },
                          onSuccess: () => Snackbar.default(m.location_delete_success()),
                          onError: () => Snackbar.error(m.location_delete_failed()),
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
    ]);
  }, [navigate, license]);

  const layout = useTableLayout({
    data: locations,
    columns,
    state: tableState,
    search: true,
    searchFn: searchLocation,
  });

  return (
    <TableLayout
      layout={layout}
      title={m.locations_management_title()}
      primaryAction={addButtonProps}
      testId="locations-table"
    />
  );
};
