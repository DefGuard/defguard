import './style.scss';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import {
  ActivityLogEventType,
  type ActivityLogEventTypeValue,
  ActivityLogModule,
  type ActivityLogModuleValue,
  activityLogEventDisplay,
  getActivityLogEventLabel,
} from '../../shared/api/activity-log-types';
import type { ActivityLogEvent } from '../../shared/api/types';
import type { SelectionOption } from '../../shared/components/SelectionSection/type';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import type { TableLayoutState } from '../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { displayDate } from '../../shared/utils/displayDate';
import { formatIpForDisplay } from '../../shared/utils/formatIpForDisplay';
import { hasLogDetails, missingValuePlaceholder } from './logDetails';

type RowData = ActivityLogEvent;

const columnHelper = createDgColumnHelper<RowData>();
const activityLogTimestampFormat = 'DD/MM/YYYY | HH:mm:ss';

const eventFilterOptions: SelectionOption<ActivityLogEventTypeValue>[] = Object.values(
  ActivityLogEventType,
).map((event) => ({
  id: event,
  label: activityLogEventDisplay[event],
  searchFields: [activityLogEventDisplay[event]],
}));

const moduleFilterOptions: SelectionOption<ActivityLogModuleValue>[] = Object.values(
  ActivityLogModule,
).map((module) => ({
  id: module,
  label: module,
  searchFields: [module],
}));

const renderOptionalTableValue = (
  value: string | null | undefined,
  missingValueLabel: string,
) => {
  if (!isPresent(value)) {
    return <span aria-label={missingValueLabel}>{missingValuePlaceholder}</span>;
  }

  return <span>{value}</span>;
};

interface Props {
  data: RowData[];
  loading: boolean;
  hasNextPage: boolean;
  loadingNextPage: boolean;
  onNextPage: () => void;
  tableState: TableLayoutState;
  locationFilterOptions: SelectionOption<string>[];
  onRowClick: (row: RowData) => void;
}

export const ActivityLogTable = ({
  data,
  loading,
  loadingNextPage,
  hasNextPage,
  onNextPage,
  tableState,
  locationFilterOptions,
  onRowClick,
}: Props) => {
  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('event', {
          header: m.activity_log_col_event(),
          enableSorting: true,
          enableColumnFilter: true,
          size: 190,
          meta: {
            filterOptions: eventFilterOptions,
          },
          cell: (info) => {
            const event = info.getValue();
            const label = getActivityLogEventLabel(event);
            const withDetails = hasLogDetails(event);
            return (
              <TableCell>
                {withDetails && (
                  <button
                    type="button"
                    className="activity-log-details-link"
                    onClick={() => {
                      onRowClick(info.row.original);
                    }}
                  >
                    {label}
                  </button>
                )}
                {!withDetails && <span>{label}</span>}
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('timestamp', {
          header: m.activity_log_col_date(),
          enableSorting: true,
          size: 180,
          cell: (info) => {
            const data = info.getValue();
            const formatted = displayDate(data, activityLogTimestampFormat);
            return (
              <TableCell>
                <span>{formatted}</span>
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('username', {
          header: m.activity_log_col_user(),
          enableSorting: true,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('ip', {
          header: m.activity_log_col_ip(),
          enableSorting: true,
          cell: (info) => {
            const value = info.getValue();
            const displayValue = isPresent(value) ? formatIpForDisplay(value) : value;
            return (
              <TableCell>
                {renderOptionalTableValue(displayValue, m.activity_log_missing_ip())}
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('location', {
          header: m.activity_log_col_location(),
          enableSorting: true,
          enableColumnFilter: true,
          meta: {
            filterOptions: locationFilterOptions,
          },
          cell: (info) => {
            const value = info.getValue();
            return (
              <TableCell>
                {renderOptionalTableValue(value, m.activity_log_missing_location())}
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('module', {
          header: m.activity_log_col_module(),
          enableSorting: true,
          enableColumnFilter: true,
          meta: {
            filterOptions: moduleFilterOptions,
          },
          cell: (info) => {
            const value = info.getValue();
            return (
              <TableCell>
                <span>{value}</span>
              </TableCell>
            );
          },
        }),
        columnHelper.accessor('description', {
          header: m.activity_log_col_description(),
          size: 300,
          enableResizing: true,
          meta: {
            flex: true,
          },
          cell: (info) => {
            const value = info.getValue();
            return (
              <TableCell>
                <span>{value}</span>
              </TableCell>
            );
          },
        }),
        columnHelper.display({
          id: 'fill',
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
    [locationFilterOptions, onRowClick],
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
      title={m.activity_log_table_title()}
      testId="activity-log-table"
      loading={loading}
      bodyProps={{ hasNextPage, onNextPage, loadingNextPage }}
    />
  );
};
