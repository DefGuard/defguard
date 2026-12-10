import './style.scss';
import clsx from 'clsx';
import { useMemo, useState } from 'react';
import { m } from '../../paraglide/messages';
import {
  ConnectionDirection,
  type ConnectionEvent,
  type ConnectionEventFilterOptions,
  ConnectionStatus,
} from '../../shared/api/types';
import { TransferText } from '../../shared/components/TransferText/TransferText';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import type { TableLayoutState } from '../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { Badge } from '../../shared/defguard-ui/components/Badge/Badge';
import { Button } from '../../shared/defguard-ui/components/Button/Button';
import { Icon } from '../../shared/defguard-ui/components/Icon';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { displayDate } from '../../shared/utils/displayDate';
import { formatIpForDisplay } from '../../shared/utils/formatIpForDisplay';
import {
  directionFilterOptions,
  directionLabel,
  protocolFilterOptions,
  protocolNames,
  statusFilterOptions,
  statusLabel,
  toSelectionOptions,
} from './filterOptions';
import { ConnectionFiltersModal } from './modals/ConnectionFiltersModal/ConnectionFiltersModal';

type RowData = ConnectionEvent;

const columnHelper = createDgColumnHelper<RowData>();
const timestampFormat = 'YYYY-MM-DD HH:mm:ss';

const displayProtocol = (protocol: number) =>
  protocolNames[protocol] ?? protocol.toString();

const TextCell = ({
  value,
  fallback = '—',
}: {
  value: string | null | undefined;
  fallback?: string;
}) => {
  const text = value ?? fallback;
  return (
    <TableCell>
      <span className={clsx({ 'connection-muted': !isPresent(value) })} title={text}>
        {text}
      </span>
    </TableCell>
  );
};

const TransferCell = ({
  bytes,
  variant,
}: {
  bytes: number;
  variant: 'upload' | 'download';
}) => (
  <TableCell>
    <TransferText data={bytes} variant={variant} icon />
  </TableCell>
);

interface Props {
  data: RowData[];
  loading: boolean;
  hasNextPage: boolean;
  loadingNextPage: boolean;
  onNextPage: () => void;
  tableState: TableLayoutState;
  filterOptions: ConnectionEventFilterOptions | undefined;
}

/** Column IDs of filterable columns match the API filter parameter names. */
export const ConnectionLogTable = ({
  data,
  loading,
  loadingNextPage,
  hasNextPage,
  onNextPage,
  tableState,
  filterOptions,
}: Props) => {
  const [filtersOpen, setFiltersOpen] = useState(false);

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('timestamp', {
          header: m.connections_col_timestamp(),
          enableSorting: true,
          size: 170,
          cell: (info) => (
            <TextCell value={displayDate(info.getValue(), timestampFormat)} />
          ),
        }),
        columnHelper.accessor('status', {
          id: 'status',
          header: m.connections_col_status(),
          enableColumnFilter: true,
          minSize: 120,
          meta: { filterOptions: statusFilterOptions },
          cell: (info) => {
            const status = info.getValue();
            const blocked = status === ConnectionStatus.Blocked;
            return (
              <TableCell>
                <Badge
                  text={statusLabel(status)}
                  variant={blocked ? 'critical' : 'neutral'}
                  showIcon={blocked}
                  icon="lock-closed"
                />
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('source_ip', {
          header: m.connections_col_source(),
          cell: (info) => <TextCell value={formatIpForDisplay(info.getValue())} />,
        }),
        columnHelper.accessor('device_name', {
          id: 'device',
          header: m.connections_col_device(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.devices) },
          cell: (info) => (
            <TextCell value={info.getValue()} fallback={m.connections_unknown_device()} />
          ),
        }),
        columnHelper.accessor('direction', {
          id: 'direction',
          header: m.connections_col_direction(),
          enableColumnFilter: true,
          meta: { filterOptions: directionFilterOptions },
          cell: (info) => {
            const direction = info.getValue();
            return (
              <TableCell>
                <div className="connection-direction">
                  <Icon
                    icon="arrow-big"
                    size={16}
                    rotationDirection={
                      direction === ConnectionDirection.Inbound ? 'right' : 'left'
                    }
                  />
                  <span>{directionLabel(direction)}</span>
                </div>
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('gateway_name', {
          id: 'gateway',
          header: m.connections_col_gateway(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.gateways) },
          cell: (info) => (
            <TextCell
              value={info.getValue()}
              fallback={m.connections_deleted_gateway({
                id: info.row.original.gateway_id,
              })}
            />
          ),
        }),
        columnHelper.accessor('protocol', {
          id: 'protocol',
          header: m.connections_col_protocol(),
          enableColumnFilter: true,
          meta: { filterOptions: protocolFilterOptions },
          cell: (info) => <TextCell value={displayProtocol(info.getValue())} />,
        }),
        columnHelper.accessor('destination_port', {
          header: m.connections_col_port(),
          cell: (info) => <TextCell value={info.getValue()?.toString()} />,
        }),
        columnHelper.accessor('destination_ip', {
          header: m.connections_col_destination(),
          cell: (info) => <TextCell value={formatIpForDisplay(info.getValue())} />,
        }),
        columnHelper.accessor('rule_name', {
          id: 'rule',
          header: m.connections_col_rule(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.rules) },
          cell: (info) => {
            const ruleId = info.row.original.rule_id;
            return (
              <TextCell
                value={info.getValue()}
                fallback={
                  isPresent(ruleId)
                    ? m.connections_deleted_rule({ id: ruleId })
                    : m.connections_no_rule()
                }
              />
            );
          },
        }),
        columnHelper.accessor('location_name', {
          id: 'location',
          header: m.connections_col_location(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.locations) },
          cell: (info) => <TextCell value={info.getValue()} />,
        }),
        columnHelper.accessor('download_bytes', {
          header: m.connections_col_incoming(),
          enableSorting: true,
          cell: (info) => <TransferCell bytes={info.getValue()} variant="download" />,
        }),
        columnHelper.accessor('upload_bytes', {
          header: m.connections_col_outgoing(),
          enableSorting: true,
          cell: (info) => <TransferCell bytes={info.getValue()} variant="upload" />,
        }),
        columnHelper.accessor('count', {
          header: m.connections_col_count(),
          enableSorting: true,
          cell: (info) => <TextCell value={info.getValue().toLocaleString()} />,
        }),
        columnHelper.display({
          id: 'fill',
          header: '',
          size: 40,
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
            filler: true,
          },
          cell: () => (
            <TableCell flex>
              <span></span>
            </TableCell>
          ),
        }),
      ]),
    [filterOptions],
  );

  const layout = useTableLayout({
    data,
    columns,
    state: tableState,
    serverSide: true,
    search: true,
    dateRange: true,
    keepHiddenColumnFilters: true,
  });

  return (
    <>
      <TableLayout
        layout={layout}
        title={m.connections_table_title()}
        loading={loading}
        testId="connections-table"
        bodyProps={{ hasNextPage, loadingNextPage, onNextPage }}
        trailingActions={
          <Button
            variant="primary"
            iconLeft="settings"
            text={m.connections_filters_title()}
            testId="connections-filters-open"
            onClick={() => {
              setFiltersOpen(true);
            }}
          />
        }
      />
      <ConnectionFiltersModal
        isOpen={filtersOpen}
        value={tableState.filterParams}
        filterOptions={filterOptions}
        onApply={tableState.setFilterParams}
        onClose={() => {
          setFiltersOpen(false);
        }}
      />
    </>
  );
};
