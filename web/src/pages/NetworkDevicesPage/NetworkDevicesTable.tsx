import { useMutation } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useTable } from '@tanstack/react-table';
import type { AxiosError } from 'axios';
import { orderBy } from 'lodash-es';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import { getApiErrorMessage } from '../../shared/api/apiErrorMessages';
import type { ApiError, NetworkDevice } from '../../shared/api/types';
import { Badge } from '../../shared/defguard-ui/components/Badge/Badge';
import { Button } from '../../shared/defguard-ui/components/Button/Button';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import { EmptyStateFlexible } from '../../shared/defguard-ui/components/EmptyStateFlexible/EmptyStateFlexible';
import type {
  MenuItemProps,
  MenuItemsGroup,
} from '../../shared/defguard-ui/components/Menu/types';
import { SizedBox } from '../../shared/defguard-ui/components/SizedBox/SizedBox';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableBody } from '../../shared/defguard-ui/components/table/TableBody/TableBody';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { TableTop } from '../../shared/defguard-ui/components/table/TableTop/TableTop';
import {
  createDgColumnHelper,
  defguardTableFeatures,
} from '../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../shared/defguard-ui/providers/snackbar/snackbar';
import { ThemeSize } from '../../shared/defguard-ui/types';
import { openModal } from '../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../shared/hooks/modalControls/modalTypes';
import { displayDate } from '../../shared/utils/displayDate';

type Props = {
  networkDevices: NetworkDevice[];
};

type RowData = NetworkDevice;

const columnHelper = createDgColumnHelper<RowData>();

export const NetworkDevicesTable = ({ networkDevices }: Props) => {
  const navigate = useNavigate();
  const reservedNames = useMemo(
    () => networkDevices.map((n) => n.name),
    [networkDevices],
  );

  const { mutate: openAdd, isPending: addPending } = useMutation({
    mutationFn: async () => {
      const { data: locations } = await api.location.getLocations();
      const availableLocations = orderBy(
        locations.filter(
          (location) =>
            !location.mfa_enabled && (location.posture_checks?.length ?? 0) === 0,
        ),
        ['name'],
        ['asc'],
      );
      if (!availableLocations.length) {
        openModal(ModalName.ConfirmAction, {
          title: m.modal_no_available_locations_title(),
          contentMd: m.modal_no_available_locations_body(),
          actionPromise: async () => navigate({ to: '/locations' }),
          submitProps: { text: m.modal_no_available_locations_go_to_locations() },
        });
        return;
      }
      const { data: availableIps } = await api.network_device.getAvailableIp(
        availableLocations[0].id,
      );
      openModal(ModalName.AddNetworkDevice, {
        availableIps,
        locations: availableLocations,
        reservedNames,
      });
    },
    onError: (e) => {
      console.error(e);
      const code = (e as AxiosError<ApiError>).response?.data?.code;
      if (code) {
        Snackbar.error(getApiErrorMessage(code));
      } else {
        Snackbar.error(m.network_device_add_error());
      }
    },
  });

  const addButtonProps = useMemo(
    (): ButtonProps => ({
      text: m.modal_add_network_device_title(),
      iconLeft: 'add-device',
      loading: addPending,
      testId: 'add-device',
      onClick: () => {
        openAdd();
      },
    }),
    [addPending, openAdd],
  );

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.form_label_device_name(),
          enableSorting: true,
          sortFn: 'text',
          minSize: 250,
          meta: {
            flex: true,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('location.name', {
          header: m.form_label_location(),
          size: 225,
          minSize: 175,
          sortFn: 'text',
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('assigned_ips', {
          header: m.network_devices_col_assigned_ips(),
          size: 250,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue().join(', ')}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('description', {
          header: m.form_label_description(),
          size: 300,
          minSize: 250,
          sortFn: 'text',
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('added_by', {
          header: m.network_devices_col_added_by(),
          size: 140,
          minSize: 100,
          sortFn: 'text',
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('added_date', {
          header: m.network_devices_col_added_date(),
          size: 170,
          minSize: 170,
          cell: (info) => (
            <TableCell>
              <span>{displayDate(info.getValue())}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('configured', {
          header: m.network_devices_col_configured(),
          size: 150,
          minSize: 125,
          cell: (info) => (
            <TableCell>
              <span>
                {info.getValue() ? (
                  <Badge text={m.network_devices_status_ready()} />
                ) : (
                  <Badge
                    icon="pending"
                    variant="warning"
                    text={m.network_devices_status_awaiting_setup()}
                  />
                )}
              </span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'edit',
          header: '',
          size: tableEditColumnSize,
          enableResizing: false,
          cell: (info) => {
            const row = info.row.original;
            const mainItems: MenuItemProps[] = [
              {
                text: m.controls_edit(),
                icon: 'edit',
                onClick: () => {
                  openModal(ModalName.EditNetworkDevice, {
                    device: row,
                    reservedNames: reservedNames,
                  });
                },
              },
              {
                text: m.network_devices_action_generate_auth_token(),
                icon: 'token',
                testId: 'generate-auth-token',
                onClick: async () => {
                  const { data: enrollment } = await api.network_device.startCliForDevice(
                    row.id,
                  );
                  openModal(ModalName.NetworkDeviceToken, {
                    device: row,
                    enrollment,
                  });
                },
              },
            ];
            if (row.configured) {
              mainItems.splice(1, 0, {
                text: m.network_devices_action_view_config(),
                icon: 'config',
                onClick: async () => {
                  const { data: configs } = await api.network_device.getDeviceConfig(
                    row.id,
                  );
                  openModal(ModalName.NetworkDeviceConfig, {
                    config: configs[0].config,
                    device: row,
                  });
                },
              });
            }
            const menuItems: MenuItemsGroup[] = [
              {
                items: mainItems,
              },
              {
                items: [
                  {
                    text: m.controls_delete(),
                    icon: 'delete',
                    onClick: () => {
                      openModal(ModalName.ConfirmAction, {
                        title: m.modal_delete_network_device_title(),
                        contentMd: m.modal_delete_network_device_body(),
                        actionPromise: () => api.network_device.deleteDevice(row.id),
                        invalidateKeys: [
                          ['device', 'network'],
                          ['network'],
                          ['enterprise_info'],
                        ],
                        submitProps: { text: m.controls_delete(), variant: 'critical' },
                        onSuccess: () =>
                          Snackbar.default(m.network_device_delete_success()),
                        onError: () => Snackbar.error(m.network_device_delete_failed()),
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
    [reservedNames],
  );

  const table = useTable({
    features: defguardTableFeatures,
    initialState: {
      sorting: [{ id: 'name', desc: false }],
    },
    data: networkDevices,
    columns,
    columnResizeMode: 'onChange',
    enableSorting: true,
    enableRowSelection: false,
  });

  return (
    <>
      {networkDevices.length === 0 && (
        <EmptyStateFlexible
          icon="devices"
          title={m.network_devices_empty_title()}
          subtitle={m.network_devices_empty_subtitle()}
          primaryAction={addButtonProps}
        />
      )}
      {networkDevices.length !== 0 && (
        <>
          <SizedBox height={ThemeSize.Xl3} />
          <TableTop text={m.network_devices_table_title()}>
            <Button {...addButtonProps} />
          </TableTop>
          <TableBody table={table} />
        </>
      )}
    </>
  );
};
