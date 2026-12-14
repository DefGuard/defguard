import { useMutation, useSuspenseQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useMemo } from 'react';
import { m } from '../../../paraglide/messages';
import api from '../../../shared/api/api';
import type { GatewayInfo } from '../../../shared/api/types';
import { useTableLayout } from '../../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../../shared/components/table/tableIds';
import { matchesSearch } from '../../../shared/components/table/utils/matchesSearch';
import { Badge } from '../../../shared/defguard-ui/components/Badge/Badge';
import type { MenuItemsGroup } from '../../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../../shared/defguard-ui/providers/snackbar/snackbar';
import { openModal } from '../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../shared/hooks/modalControls/modalTypes';
import { getGatewaysQueryOptions } from '../../../shared/query';
import { displayDate } from '../../../shared/utils/displayDate';

type RowData = GatewayInfo;

const columnHelper = createDgColumnHelper<RowData>();

const searchGateway = (gateway: RowData, query: string) =>
  matchesSearch(query, gateway.name, gateway.location_name, gateway.modified_by);

const getStatusBadge = (gateway: GatewayInfo) => {
  if (!gateway.enabled) {
    return (
      <Badge icon="disabled" showIcon variant="critical" text={m.state_disabled()} />
    );
  }
  if (gateway.connected) {
    return (
      <Badge
        icon="check-filled"
        showIcon
        variant="success"
        text={m.gateway_status_connected()}
      />
    );
  }

  if (!gateway.connected_at) {
    return (
      <Badge
        icon="status-attention"
        showIcon
        variant="warning"
        text={m.gateway_status_not_connected()}
      />
    );
  }

  return (
    <Badge
      icon="status-important"
      showIcon
      variant="critical"
      text={m.gateway_status_disconnected()}
    />
  );
};

export const GatewaysTable = () => {
  const { data: gateways } = useSuspenseQuery(getGatewaysQueryOptions);
  const navigate = useNavigate();
  const { mutate: toggleGateway } = useMutation({
    mutationFn: api.gateway.editGateway,
    meta: {
      invalidate: [['gateway'], ['network']],
    },
  });

  const tableState = useTableState({
    id: TableId.Gateways,
    initialSorting: [{ id: 'name', desc: false }],
  });

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.edges_col_name(),
          enableSorting: true,
          sortFn: 'text',
          size: 250,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'status',
          size: 175,
          minSize: 175,
          header: m.edges_col_status(),
          enableSorting: false,
          cell: (info) => <TableCell>{getStatusBadge(info.row.original)}</TableCell>,
        }),
        columnHelper.accessor('address', {
          header: m.edges_col_address(),
          size: 175,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue() ?? ''}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('port', {
          header: m.edges_col_port(),
          size: 170,
          sortFn: 'text',
          cell: (info) => (
            <TableCell>
              <span>{info.getValue() ?? ''}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('version', {
          size: 175,
          header: m.edges_col_version(),
          enableSorting: true,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue() ?? ''}</span>
            </TableCell>
          ),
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
        columnHelper.accessor('location_name', {
          header: m.gateway_col_used_in_location(),
          size: 220,
          sortFn: 'text',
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
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
          enableSorting: false,
          enableResizing: false,
          cell: (info) => {
            const rowData = info.row.original;

            const getDeleteModalContent = () => {
              if (!rowData.enabled) {
                return m.modal_delete_gateway_disabled_body({ name: rowData.name });
              }
              if (!rowData.connected) {
                return m.modal_delete_gateway_disconnected_body({ name: rowData.name });
              }
              return m.modal_delete_gateway_body({
                name: rowData.name,
                locationName: rowData.location_name,
              });
            };

            const menuItems: MenuItemsGroup[] = [
              {
                items: [
                  {
                    text: m.controls_edit(),
                    icon: 'edit',
                    onClick: () => {
                      navigate({
                        to: '/gateway/$gatewayId/edit',
                        params: {
                          gatewayId: rowData.id.toString(),
                        },
                      });
                    },
                  },
                  {
                    text: rowData.enabled ? m.controls_disable() : m.controls_enable(),
                    icon: rowData.enabled ? 'disabled' : 'check-circle',
                    onClick: () => {
                      toggleGateway({
                        id: rowData.id,
                        name: rowData.name,
                        enabled: !rowData.enabled,
                      });
                    },
                  },
                ],
              },
              {
                items: [
                  {
                    text: m.controls_delete(),
                    icon: 'delete',
                    variant: 'danger',
                    onClick: () => {
                      openModal(ModalName.ConfirmAction, {
                        title: m.modal_delete_gateway_title(),
                        contentMd: getDeleteModalContent(),
                        actionPromise: () => api.gateway.deleteGateway(rowData.id),
                        invalidateKeys: [['gateway'], ['network']],
                        submitProps: { text: m.controls_delete(), variant: 'critical' },
                        onSuccess: () => Snackbar.default(m.gateway_delete_success()),
                        onError: () => Snackbar.error(m.gateway_delete_failed()),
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
    [navigate, toggleGateway],
  );

  const layout = useTableLayout({
    data: gateways,
    columns,
    state: tableState,
    search: true,
    searchFn: searchGateway,
  });

  return (
    <TableLayout layout={layout} title={m.gateway_title()} testId="gateways-table" />
  );
};
