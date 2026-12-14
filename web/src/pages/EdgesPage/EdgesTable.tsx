import { useMutation, useSuspenseQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import dayjs from 'dayjs';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import { type EdgeInfo, LicenseFeature } from '../../shared/api/types';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../shared/components/table/tableIds';
import { matchesSearch } from '../../shared/components/table/utils/matchesSearch';
import { Badge } from '../../shared/defguard-ui/components/Badge/Badge';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import type { MenuItemsGroup } from '../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../shared/defguard-ui/providers/snackbar/snackbar';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { openModal } from '../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../shared/hooks/modalControls/modalTypes';
import { getEdgesQueryOptions, getLicenseInfoQueryOptions } from '../../shared/query';
import { displayDate } from '../../shared/utils/displayDate';
import { canUseEnterpriseFeature, licenseActionCheck } from '../../shared/utils/license';

type RowData = EdgeInfo;

const searchEdge = (edge: RowData, query: string) =>
  matchesSearch(query, edge.name, edge.modified_by);

const columnHelper = createDgColumnHelper<RowData>();

const isConnected = (edge: EdgeInfo) => {
  if (!isPresent(edge.connected_at)) return false;

  if (!isPresent(edge.disconnected_at)) return true;

  const connected = dayjs.utc(edge.connected_at);
  const disconnected = dayjs.utc(edge.disconnected_at);

  return connected > disconnected;
};

const getStatusBadge = (edge: EdgeInfo) => {
  if (!edge.enabled) {
    return (
      <Badge icon="disabled" showIcon variant="critical" text={m.state_disabled()} />
    );
  }

  if (isConnected(edge)) {
    return (
      <Badge icon="check-filled" showIcon variant="success" text={m.edge_connected()} />
    );
  }

  return (
    <Badge
      icon="status-important"
      showIcon
      variant="critical"
      text={m.edge_disconnected()}
    />
  );
};

export const EdgesTable = () => {
  const { data: edges } = useSuspenseQuery(getEdgesQueryOptions);
  const { data: licenseInfo } = useSuspenseQuery(getLicenseInfoQueryOptions);

  const navigate = useNavigate();

  const { mutate: toggleEdge } = useMutation({
    mutationFn: api.edge.editEdge,
    meta: {
      invalidate: ['edge'],
    },
  });

  const addButtonProps = useMemo(
    (): ButtonProps => ({
      variant: 'primary',
      text: m.edge_add(),
      iconLeft: 'globe',
      testId: 'add-edge',
      onClick: () => {
        if (edges.length >= 1) {
          licenseActionCheck(
            canUseEnterpriseFeature(licenseInfo, LicenseFeature.ComponentHa),
            () => {
              navigate({ to: '/setup-edge' });
            },
          );
        } else {
          navigate({ to: '/setup-edge' });
        }
      },
    }),
    [navigate, edges.length, licenseInfo],
  );

  const tableState = useTableState({
    id: TableId.Edges,
    initialSorting: [{ id: 'name', desc: false }],
  });

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: m.edges_col_name(),
          enableSorting: true,
          sortFn: 'text',
          size: 300,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('address', {
          header: m.edges_col_address(),
          size: 250,
          meta: {
            flex: true,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('port', {
          header: m.edges_col_port(),
          sortFn: 'text',
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('version', {
          header: m.edges_col_version(),
          enableSorting: true,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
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
          size: 200,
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
          size: 175,
          minSize: 175,
          header: m.edges_col_status(),
          enableSorting: false,
          cell: (info) => <TableCell>{getStatusBadge(info.row.original)}</TableCell>,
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

            const menuItems: MenuItemsGroup[] = [
              {
                items: [
                  {
                    text: m.edges_row_menu_edit(),
                    icon: 'edit',
                    onClick: () => {
                      navigate({
                        to: `/edge/$edgeId/edit`,
                        params: { edgeId: rowData.id.toString() },
                      });
                    },
                  },
                  {
                    text: rowData.enabled ? m.controls_disable() : m.controls_enable(),
                    icon: rowData.enabled ? 'disabled' : 'check-circle',
                    onClick: () => {
                      toggleEdge({
                        ...rowData,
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
                      const disconnected = !isConnected(rowData);
                      openModal(ModalName.ConfirmAction, {
                        title: m.modal_delete_edge_title(),
                        contentMd: disconnected
                          ? m.modal_delete_edge_disconnected_body({ name: rowData.name })
                          : m.modal_delete_edge_body({ name: rowData.name }),
                        actionPromise: () => api.edge.deleteEdge(rowData.id),
                        invalidateKeys: [['edge']],
                        submitProps: { text: m.controls_delete(), variant: 'critical' },
                        onSuccess: () => Snackbar.default(m.modal_delete_edge_success()),
                        onError: () => Snackbar.error(m.modal_delete_edge_error()),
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
    [navigate, toggleEdge],
  );

  const layout = useTableLayout({
    data: edges,
    columns,
    state: tableState,
    search: { placeholder: m.edges_search_placeholder() },
    searchFn: searchEdge,
  });

  return (
    <TableLayout
      layout={layout}
      title={m.edges_header_title()}
      primaryAction={addButtonProps}
      testId="edges-table"
    />
  );
};
