import { keepPreviousData, useInfiniteQuery, useQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import { type ConnectionEventSortKey, SortDirection } from '../../shared/api/types';
import { Page } from '../../shared/components/Page/Page';
import { TableSkeleton } from '../../shared/components/skeleton/TableSkeleton/TableSkeleton';
import { useTableState } from '../../shared/components/table/hooks/useTableState';
import { TableId } from '../../shared/components/table/tableIds';
import { EmptyStateFlexible } from '../../shared/defguard-ui/components/EmptyStateFlexible/EmptyStateFlexible';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { TablePageLayout } from '../../shared/layout/TablePageLayout/TablePageLayout';
import {
  getConnectionEventFilterOptionsQueryOptions,
  getLicenseInfoQueryOptions,
} from '../../shared/query';
import { canUseEnterpriseFeature, licenseActionCheck } from '../../shared/utils/license';
import { ConnectionLogTable } from './ConnectionLogTable';

const ConnectionLog = () => {
  const tableState = useTableState({
    id: TableId.ConnectionLog,
    initialSorting: [{ id: 'timestamp', desc: true }],
  });
  const { search, dateRange, sorting, columnFilters, filterParams } = tableState;

  const { data: filterOptions } = useQuery(getConnectionEventFilterOptionsQueryOptions);

  const activeSorting = sorting[0];

  const { data, fetchNextPage, hasNextPage, isFetchingNextPage } = useInfiniteQuery({
    queryKey: ['connection-event', { search, dateRange, sorting, columnFilters }],
    initialPageParam: 1,
    queryFn: ({ pageParam }) =>
      api.getConnectionEvents({
        page: pageParam,
        search: search || undefined,
        from: dateRange?.start.toISOString(),
        until: dateRange?.end.toISOString(),
        sort_by: activeSorting?.id as ConnectionEventSortKey,
        sort_order: activeSorting
          ? activeSorting.desc
            ? SortDirection.DESC
            : SortDirection.ASC
          : undefined,
        ...filterParams,
      }),
    placeholderData: keepPreviousData,
    getNextPageParam: (lastPage) => lastPage?.pagination.next_page,
    // Poll like Gateway status, so new connections show up without reloading.
    refetchInterval: 30_000,
    refetchOnReconnect: true,
  });

  const flatData = useMemo(
    () => data?.pages.flatMap((page) => page.data) ?? null,
    [data],
  );

  return (
    <ConnectionLogTable
      data={flatData ?? []}
      loading={!isPresent(flatData)}
      loadingNextPage={isFetchingNextPage}
      onNextPage={() => {
        fetchNextPage();
      }}
      hasNextPage={hasNextPage}
      tableState={tableState}
      filterOptions={filterOptions}
    />
  );
};

export const ConnectionMonitoringPage = () => {
  const { data: licenseInfo } = useQuery(getLicenseInfoQueryOptions);
  const licenseCheck = useMemo(
    () => (licenseInfo === undefined ? null : canUseEnterpriseFeature(licenseInfo)),
    [licenseInfo],
  );

  return (
    <Page id="connection-monitoring-page" title={m.connections_page_title()}>
      <TablePageLayout>
        {licenseCheck === null && <TableSkeleton />}
        {licenseCheck?.result === true && <ConnectionLog />}
        {licenseCheck?.result === false && (
          <EmptyStateFlexible
            icon="log"
            title={m.connections_unavailable_title()}
            subtitle={m.connections_unavailable_subtitle()}
            primaryAction={{
              text: m.connections_unavailable_action(),
              onClick: () => {
                licenseActionCheck(licenseCheck, () => {});
              },
            }}
          />
        )}
      </TablePageLayout>
    </Page>
  );
};
