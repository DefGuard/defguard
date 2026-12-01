import { useMutation, useSuspenseQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import type { TableLayoutState } from '../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../shared/defguard-ui/providers/snackbar/snackbar';
import { getLocationsQueryOptions } from '../../shared/query';
import { buildPostureCheckMenuItems } from './postureCheckMenu';
import {
  buildFilteredLocationOptions,
  type PostureCheckColumnFilterOptions,
  type PostureCheckRow,
} from './postureChecks';
import './style.scss';

type Props = {
  addButtonProps: ButtonProps;
  columnFilterOptions: PostureCheckColumnFilterOptions;
  hasNextPage: boolean;
  loadingNextPage: boolean;
  onNextPage: () => void;
  onRowClick: (row: PostureCheckRow) => void;
  postureChecks: PostureCheckRow[];
  tableState: TableLayoutState;
};

const columnHelper = createDgColumnHelper<PostureCheckRow>();

export const PostureChecksTable = ({
  addButtonProps,
  columnFilterOptions,
  hasNextPage,
  loadingNextPage,
  onNextPage,
  onRowClick,
  postureChecks,
  tableState,
}: Props) => {
  const navigate = useNavigate();
  const { data: locations } = useSuspenseQuery(getLocationsQueryOptions);
  const locationOptions = useMemo(
    () => buildFilteredLocationOptions(locations),
    [locations],
  );
  const { mutateAsync: assignLocationsAsync } = useMutation({
    mutationFn: ({
      postureCheckId,
      locations,
    }: {
      postureCheckId: number;
      locations: number[];
    }) => api.devicePosture.setLocationsForDevicePosture(postureCheckId, locations),
    meta: {
      invalidate: [['device-posture'], ['network'], ['activity-log']],
    },
    onSuccess: () => {
      Snackbar.default(m.modal_assign_posture_check_locations_success());
    },
    onError: () => {
      Snackbar.error(m.modal_assign_posture_check_locations_error());
    },
  });

  const { mutate: duplicatePosture } = useMutation({
    mutationFn: api.devicePosture.duplicateDevicePosture,
    meta: {
      invalidate: [['device-posture'], ['network'], ['activity-log']],
    },
    onSuccess: (response) => {
      const posture = response.data;
      Snackbar.default(m.posture_checks_duplication_success());
      navigate({
        to: '/acl/posture-checks/$postureCheckId/edit',
        params: {
          postureCheckId: String(posture.id),
        },
      });
    },
    onError: () => {
      Snackbar.error(m.posture_checks_duplication_failed());
    },
  });
  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('name', {
          header: 'Title',
          size: 306,
          cell: (info) => (
            <TableCell>
              <button
                className="posture-check-link"
                onClick={() => onRowClick(info.row.original)}
              >
                {info.getValue()}
              </button>
            </TableCell>
          ),
        }),
        columnHelper.accessor('windowsFilters', {
          id: 'windows',
          header: 'Windows',
          size: 180,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: {
            filterOptions: columnFilterOptions.windows,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.row.original.windows}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('macosFilters', {
          id: 'macos',
          header: 'macOS',
          size: 180,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: {
            filterOptions: columnFilterOptions.macos,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.row.original.macos}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('linuxFilters', {
          id: 'linux',
          header: 'Linux',
          size: 180,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: {
            filterOptions: columnFilterOptions.linux,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.row.original.linux}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('iosFilters', {
          id: 'ios',
          header: 'iOS',
          size: 180,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: {
            filterOptions: columnFilterOptions.ios,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.row.original.ios}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('androidFilters', {
          id: 'android',
          header: 'Android',
          size: 180,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: {
            filterOptions: columnFilterOptions.android,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.row.original.android}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('defguardDesktopFilters', {
          id: 'defguard_desktop',
          header: 'Desktop client',
          size: 180,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: {
            filterOptions: columnFilterOptions.defguard_desktop,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.row.original.defguardDesktop}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('defguardMobileFilters', {
          id: 'defguard_mobile',
          header: 'Mobile app',
          size: 180,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: {
            filterOptions: columnFilterOptions.defguard_mobile,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.row.original.defguardMobile}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'edit',
          header: '',
          size: tableEditColumnSize,
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
          cell: (info) => {
            const row = info.row.original;
            const menuItems = buildPostureCheckMenuItems({
              row,
              locationOptions,
              navigate,
              assignLocations: (locations) =>
                assignLocationsAsync({ postureCheckId: row.id, locations }),
              duplicatePosture: () => duplicatePosture(row.id),
            });

            return <TableEditCell menuItems={menuItems} />;
          },
        }),
      ]),
    [
      columnFilterOptions,
      locationOptions,
      navigate,
      onRowClick,
      duplicatePosture,
      assignLocationsAsync,
    ],
  );

  const layout = useTableLayout({ data: postureChecks, columns, state: tableState });

  return (
    <TableLayout
      layout={layout}
      title={m.posture_checks_table_title()}
      primaryAction={addButtonProps}
      testId="posture-checks-table"
      bodyProps={{ hasNextPage, loadingNextPage, onNextPage }}
    />
  );
};
