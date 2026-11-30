import { keepPreviousData, useInfiniteQuery, useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { m } from '../../paraglide/messages';
import type {
  ActivityLogEventTypeValue,
  ActivityLogModuleValue,
} from '../../shared/api/activity-log-types';
import api from '../../shared/api/api';
import type { ActivityLogEvent, ActivityLogSortKey } from '../../shared/api/types';
import { Page } from '../../shared/components/Page/Page';
import { useTableState } from '../../shared/components/table/hooks/useTableState';
import { SizedBox } from '../../shared/defguard-ui/components/SizedBox/SizedBox';
import { ThemeSpacing } from '../../shared/defguard-ui/types';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { TablePageLayout } from '../../shared/layout/TablePageLayout/TablePageLayout';
import { getLocationsQueryOptions } from '../../shared/query';
import { ActivityLogTable } from './ActivityLogTable';
import { LogDetailsDrawer } from './LogDetailsDrawer/LogDetailsDrawer';

export const ActivityLogPage = () => {
  const tableState = useTableState({ initialSorting: [{ id: 'timestamp', desc: true }] });
  const { search, dateRange, sorting, columnFilters, filterParams } = tableState;
  const [selectedRow, setSelectedRow] = useState<ActivityLogEvent | null>(null);

  const { data: locations } = useQuery(getLocationsQueryOptions);
  const locationFilterOptions = useMemo(
    () =>
      locations?.map((loc) => ({
        id: loc.name,
        label: loc.name,
        searchFields: [loc.name],
      })) ?? [],
    [locations],
  );

  const eventFilter = filterParams.event as ActivityLogEventTypeValue[] | undefined;
  const moduleFilter = filterParams.module as ActivityLogModuleValue[] | undefined;
  const locationFilter = filterParams.location as string[] | undefined;

  const activeSorting = sorting[0];

  const { data, fetchNextPage, isFetchingNextPage } = useInfiniteQuery({
    queryKey: ['activity-log', { search, dateRange, sorting, columnFilters }],
    initialPageParam: 1,
    queryFn: ({ pageParam }) =>
      api.getActivityLog({
        page: pageParam,
        search: search.length > 0 ? search : undefined,
        from: dateRange?.start.toISOString(),
        until: dateRange?.end.toISOString(),
        sort_by: activeSorting?.id as ActivityLogSortKey,
        sort_order: activeSorting ? (activeSorting.desc ? 'desc' : 'asc') : undefined,
        event: eventFilter,
        module: moduleFilter,
        location: locationFilter,
      }),
    placeholderData: keepPreviousData,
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
    () => flatQueryData?.flatMap((page) => page.data) ?? null,
    [flatQueryData],
  );

  const lastItem = flatQueryData ? flatQueryData[flatQueryData?.length - 1] : null;
  const pagination = lastItem ? lastItem.pagination : null;

  return (
    <Page id="activity-log-page" title={m.cmp_nav_item_activity_log()}>
      <SizedBox height={ThemeSpacing.Xl3} />
      <TablePageLayout>
        <ActivityLogTable
          data={flatData ?? []}
          loading={!isPresent(flatData)}
          loadingNextPage={isFetchingNextPage}
          onNextPage={() => {
            fetchNextPage();
          }}
          hasNextPage={isPresent(pagination) && pagination.next_page !== null}
          tableState={tableState}
          locationFilterOptions={locationFilterOptions}
          onRowClick={setSelectedRow}
        />
      </TablePageLayout>
      <LogDetailsDrawer
        selectedRow={selectedRow}
        onClose={() => {
          setSelectedRow(null);
        }}
      />
    </Page>
  );
};
