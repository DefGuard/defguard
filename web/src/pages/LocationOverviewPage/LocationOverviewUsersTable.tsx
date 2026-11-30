import { useInfiniteQuery, useQuery } from '@tanstack/react-query';
import { useParams, useSearch } from '@tanstack/react-router';
import type { SortingState } from '@tanstack/react-table';
import clsx from 'clsx';
import { useCallback, useMemo, useState } from 'react';
import Skeleton from 'react-loading-skeleton';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import type { LocationConnectedUser } from '../../shared/api/types';
import { TableSkeleton } from '../../shared/components/skeleton/TableSkeleton/TableSkeleton';
import { TableValuesListCell } from '../../shared/components/TableValuesListCell/TableValuesListCell';
import { Avatar } from '../../shared/defguard-ui/components/Avatar/Avatar';
import { EmptyStateFlexible } from '../../shared/defguard-ui/components/EmptyStateFlexible/EmptyStateFlexible';
import { Icon } from '../../shared/defguard-ui/components/Icon';
import { useDgTable } from '../../shared/defguard-ui/components/table/hooks/useDgTable';
import { TableBody } from '../../shared/defguard-ui/components/table/TableBody/TableBody';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableFlexCell } from '../../shared/defguard-ui/components/table/TableFlexCell/TableFlexCell';
import { TableRowContainer } from '../../shared/defguard-ui/components/table/TableRowContainer/TableRowContainer';
import {
  createDgColumnHelper,
  type DgRow,
} from '../../shared/defguard-ui/components/table/tableFeatures';
import { ThemeVariable } from '../../shared/defguard-ui/types';
import { ConnectionDurationCell } from './components/ConnectionDurationCell';
import { DeviceTrafficChartCell } from './components/DeviceTrafficChartCell/DeviceTrafficChartCell';

const columnHelper = createDgColumnHelper<LocationConnectedUser>();

type ExpandedUserDevicesRowProps = {
  userId: number;
  locationId: number;
  period: number | undefined;
  isLast: boolean;
};

const ExpandedUserDevicesRow = ({
  userId,
  locationId,
  period,
  isLast,
}: ExpandedUserDevicesRowProps) => {
  const { data: devices, isLoading } = useQuery({
    queryKey: [
      'network',
      locationId,
      'stats',
      'connected_users',
      userId,
      'devices',
      period,
    ],
    queryFn: () =>
      api.location.getLocationConnectedUserDevices({
        locationId,
        userId,
        from: period,
      }),
  });

  if (isLoading) {
    return (
      <TableRowContainer className={clsx({ last: isLast })} assignColumnSizing>
        <TableCell empty />
        <TableCell>
          <Skeleton width={200} />
        </TableCell>
        <TableCell>
          <Skeleton width={120} />
        </TableCell>
        <TableCell>
          <Skeleton width={120} />
        </TableCell>
        <TableCell>
          <Skeleton width={80} />
        </TableCell>
        <TableCell empty />
        <TableCell>
          <Skeleton width={300} />
        </TableCell>
        <TableFlexCell />
      </TableRowContainer>
    );
  }

  if (!devices || devices.length === 0) {
    return null;
  }

  return (
    <>
      {devices.map((device, index) => (
        <TableRowContainer
          className={clsx({ last: isLast && index === devices.length - 1 })}
          key={device.device_id}
          assignColumnSizing
        >
          <TableCell alignContent="center" noPadding>
            <Icon icon="enter" />
          </TableCell>
          <TableCell>
            <Icon icon="devices" staticColor={ThemeVariable.FgNeutral} />
            <span>{device.device_name}</span>
          </TableCell>
          <TableCell>
            <span>{device.public_ip}</span>
          </TableCell>
          <TableValuesListCell values={device.vpn_ips} />
          <ConnectionDurationCell connectedAt={device.connected_at} />
          <TableCell empty />
          <DeviceTrafficChartCell
            stats={device.stats}
            upload={device.total_upload}
            download={device.total_download}
          />
          <TableFlexCell />
        </TableRowContainer>
      ))}
    </>
  );
};

export const LocationOverviewUsersTable = () => {
  const search = useSearch({ from: '/_authorized/_default/vpn-overview/$locationId' });
  const { locationId } = useParams({
    from: '/_authorized/_default/vpn-overview/$locationId',
  });

  const { data, fetchNextPage, isFetchingNextPage, isLoading } = useInfiniteQuery({
    queryKey: ['network', Number(locationId), 'stats', 'connected_users', search.period],
    initialPageParam: 1,
    queryFn: ({ pageParam }) =>
      api.location.getLocationConnectedUsers({
        id: Number(locationId),
        from: search.period,
        page: pageParam,
      }),
    getNextPageParam: (lastPage) => lastPage?.pagination.next_page,
    getPreviousPageParam: (page) => {
      if (page.pagination.current_page !== 1) {
        return page.pagination.current_page - 1;
      }
      return null;
    },
  });

  const flatQueryData = useMemo(() => data?.pages.flat() ?? null, [data?.pages]);
  const flatData = useMemo(
    () => flatQueryData?.flatMap((page) => page.data) ?? [],
    [flatQueryData],
  );

  const lastItem = flatQueryData ? flatQueryData[flatQueryData?.length - 1] : null;
  const pagination = lastItem ? lastItem.pagination : null;

  const [sortState, setSortState] = useState<SortingState>([
    {
      id: 'name',
      desc: false,
    },
  ]);

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('full_name', {
          header: m.users_col_name(),
          meta: {
            flex: true,
          },
          enableSorting: true,
          cell: (info) => (
            <TableCell>
              <Avatar
                variant="initials"
                firstName={info.row.original.first_name}
                lastName={info.row.original.last_name}
              />
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('public_ip', {
          header: m.profile_devices_col_pub_ip(),
          size: 200,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('vpn_ips', {
          header: m.location_overview_col_vpn_ip(),
          size: 250,
          cell: (info) => <TableValuesListCell values={info.getValue()} />,
        }),
        columnHelper.accessor('connected_at', {
          size: 125,
          header: m.location_overview_col_connected(),
          cell: (info) => <ConnectionDurationCell connectedAt={info.getValue()} />,
        }),
        columnHelper.display({
          size: 125,
          id: 'devices_count',
          header: m.location_overview_col_device(),
          cell: (info) => (
            <TableCell className="devices-count-cell">
              <Icon icon="connected-devices" />
              <span>{info.row.original.connected_devices_count}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'stats',
          size: 500,
          header: m.location_overview_col_traffic(),
          cell: (info) => {
            const row = info.row.original;
            const { stats, total_download, total_upload } = row;
            return (
              <DeviceTrafficChartCell
                stats={stats}
                download={total_download}
                upload={total_upload}
              />
            );
          },
        }),
      ]),
    [],
  );

  const expansionHeaders = useMemo(
    () => [
      m.form_label_device_name(),
      m.profile_devices_col_pub_ip(),
      m.location_overview_col_vpn_ip(),
      m.location_overview_col_connected(),
      '',
      m.location_overview_col_traffic(),
    ],
    [],
  );

  const renderExpansionRow = useCallback(
    (row: DgRow<LocationConnectedUser>, isLast = false) => (
      <ExpandedUserDevicesRow
        userId={row.original.user_id}
        locationId={Number(locationId)}
        period={search.period}
        isLast={isLast}
      />
    ),
    [locationId, search.period],
  );

  const table = useDgTable({
    state: {
      sorting: sortState,
    },
    columns,
    data: flatData,
    getRowCanExpand: (row) => row.original.connected_devices_count > 0,
    onSortingChange: setSortState,
    manualSorting: true,
    enableSorting: true,
    enableExpanding: true,
    enableRowSelection: false,
    columnResizeMode: 'onChange',
  });

  if (isLoading) return <TableSkeleton />;

  if (flatData.length === 0)
    return (
      <EmptyStateFlexible
        title={m.location_overview_connected_users_empty_title()}
        subtitle={m.location_overview_connected_users_empty_subtitle()}
      />
    );

  return (
    <TableBody
      table={table}
      expandedHeaders={expansionHeaders}
      renderExpandedRow={renderExpansionRow}
      loadingNextPage={isFetchingNextPage}
      onNextPage={() => {
        fetchNextPage();
      }}
      hasNextPage={pagination?.next_page !== null}
    />
  );
};
