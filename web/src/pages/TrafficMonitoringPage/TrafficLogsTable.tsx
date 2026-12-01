import './style.scss';
import clsx from 'clsx';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import {
  AclProtocolName,
  ConnectionDirection,
  type ConnectionDirectionValue,
  type ConnectionEvent,
  type ConnectionEventFilterOption,
  type ConnectionEventFilterOptions,
  ConnectionStatus,
  type ConnectionStatusValue,
} from '../../shared/api/types';
import type { SelectionOption } from '../../shared/components/SelectionSection/type';
import { TransferText } from '../../shared/components/TransferText/TransferText';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import type { TableLayoutState } from '../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { Badge } from '../../shared/defguard-ui/components/Badge/Badge';
import { Icon } from '../../shared/defguard-ui/components/Icon';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { displayDate } from '../../shared/utils/displayDate';
import { formatIpForDisplay } from '../../shared/utils/formatIpForDisplay';

type RowData = ConnectionEvent;

const columnHelper = createDgColumnHelper<RowData>();
const timestampFormat = 'YYYY-MM-DD HH:mm:ss';

// Protocols ACL rules can match, plus ICMPv6 which Gateways may report.
const protocolNames: Record<number, string> = { ...AclProtocolName, 58: 'ICMPv6' };

const displayProtocol = (protocol: number) =>
  protocolNames[protocol] ?? protocol.toString();

const statusLabel = (status: ConnectionStatusValue) =>
  status === ConnectionStatus.Blocked
    ? m.traffic_status_blocked()
    : m.traffic_status_allowed();

const directionLabel = (direction: ConnectionDirectionValue) =>
  direction === ConnectionDirection.Inbound
    ? m.traffic_direction_inbound()
    : m.traffic_direction_outbound();

const statusFilterOptions: SelectionOption<ConnectionStatusValue>[] = Object.values(
  ConnectionStatus,
).map((status) => ({
  id: status,
  label: statusLabel(status),
}));

const directionFilterOptions: SelectionOption<ConnectionDirectionValue>[] = Object.values(
  ConnectionDirection,
).map((direction) => ({
  id: direction,
  label: directionLabel(direction),
}));

const protocolFilterOptions: SelectionOption<number>[] = Object.entries(
  protocolNames,
).map(([id, label]) => ({ id: Number(id), label }));

const toSelectionOptions = (
  options: ConnectionEventFilterOption[] | undefined,
): SelectionOption<number>[] =>
  options?.map(({ id, name, context }) => ({
    id,
    label: isPresent(context) ? `${name} (${context})` : name,
    searchFields: isPresent(context) ? [name, context] : [name],
  })) ?? [];

/** Shows `value`, or the muted `fallback` when it is missing. */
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
      <span className={clsx({ 'traffic-muted': !isPresent(value) })} title={text}>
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
export const TrafficLogsTable = ({
  data,
  loading,
  loadingNextPage,
  hasNextPage,
  onNextPage,
  tableState,
  filterOptions,
}: Props) => {
  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('timestamp', {
          header: m.traffic_col_timestamp(),
          enableSorting: true,
          size: 170,
          cell: (info) => (
            <TextCell value={displayDate(info.getValue(), timestampFormat)} />
          ),
        }),
        columnHelper.accessor('status', {
          id: 'status',
          header: m.traffic_col_status(),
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
          header: m.traffic_col_source(),
          cell: (info) => <TextCell value={formatIpForDisplay(info.getValue())} />,
        }),
        columnHelper.accessor('device_name', {
          id: 'device',
          header: m.traffic_col_device(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.devices) },
          cell: (info) => (
            <TextCell value={info.getValue()} fallback={m.traffic_unknown_device()} />
          ),
        }),
        columnHelper.accessor('direction', {
          id: 'direction',
          header: m.traffic_col_direction(),
          enableColumnFilter: true,
          meta: { filterOptions: directionFilterOptions },
          cell: (info) => {
            const direction = info.getValue();
            return (
              <TableCell>
                <div className="traffic-direction">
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
          header: m.traffic_col_gateway(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.gateways) },
          cell: (info) => (
            <TextCell
              value={info.getValue()}
              fallback={m.traffic_deleted_gateway({ id: info.row.original.gateway_id })}
            />
          ),
        }),
        columnHelper.accessor('protocol', {
          id: 'protocol',
          header: m.traffic_col_protocol(),
          enableColumnFilter: true,
          meta: { filterOptions: protocolFilterOptions },
          cell: (info) => <TextCell value={displayProtocol(info.getValue())} />,
        }),
        columnHelper.accessor('destination_port', {
          header: m.traffic_col_port(),
          cell: (info) => <TextCell value={info.getValue()?.toString()} />,
        }),
        columnHelper.accessor('destination_ip', {
          header: m.traffic_col_destination(),
          cell: (info) => <TextCell value={formatIpForDisplay(info.getValue())} />,
        }),
        columnHelper.accessor('rule_name', {
          id: 'rule',
          header: m.traffic_col_rule(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.rules) },
          cell: (info) => {
            const ruleId = info.row.original.rule_id;
            return (
              <TextCell
                value={info.getValue()}
                fallback={
                  isPresent(ruleId)
                    ? m.traffic_deleted_rule({ id: ruleId })
                    : m.traffic_no_rule()
                }
              />
            );
          },
        }),
        columnHelper.accessor('location_name', {
          id: 'location',
          header: m.traffic_col_location(),
          enableColumnFilter: true,
          meta: { filterOptions: toSelectionOptions(filterOptions?.locations) },
          cell: (info) => <TextCell value={info.getValue()} />,
        }),
        columnHelper.accessor('download_bytes', {
          header: m.traffic_col_incoming(),
          enableSorting: true,
          cell: (info) => <TransferCell bytes={info.getValue()} variant="download" />,
        }),
        columnHelper.accessor('upload_bytes', {
          header: m.traffic_col_outgoing(),
          enableSorting: true,
          cell: (info) => <TransferCell bytes={info.getValue()} variant="upload" />,
        }),
        columnHelper.accessor('count', {
          header: m.traffic_col_count(),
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
  });

  return (
    <TableLayout
      layout={layout}
      title={m.traffic_table_title()}
      loading={loading}
      testId="traffic-table"
      bodyProps={{ hasNextPage, loadingNextPage, onNextPage }}
    />
  );
};
