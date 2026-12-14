import { keepPreviousData, useInfiniteQuery, useMutation } from '@tanstack/react-query';
import { useMemo } from 'react';
import { m } from '../../../../../paraglide/messages';
import api from '../../../../../shared/api/api';
import type {
  TpmCaCertificate,
  TpmCaCertificateSortKey,
} from '../../../../../shared/api/types';
import { useTableLayout } from '../../../../../shared/components/table/hooks/useTableLayout';
import { useTableState } from '../../../../../shared/components/table/hooks/useTableState';
import { TableLayout } from '../../../../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../../../../shared/components/table/tableIds';
import { IconButton } from '../../../../../shared/defguard-ui/components/IconButton/IconButton';
import { tableEditColumnSize } from '../../../../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../../../../shared/defguard-ui/components/table/TableCell/TableCell';
import { createDgColumnHelper } from '../../../../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../../../../shared/defguard-ui/providers/snackbar/snackbar';
import { isPresent } from '../../../../../shared/defguard-ui/utils/isPresent';
import { displayDate } from '../../../../../shared/utils/displayDate';
import { downloadFile } from '../../../../../shared/utils/download';
import { formatFileName } from '../../../../../shared/utils/formatFileName';

const columnHelper = createDgColumnHelper<TpmCaCertificate>();

const downloadCertificatePem = async (certificate: TpmCaCertificate) => {
  const { data } = await api.deviceAttestation.getCertificatePem(certificate.sha256);
  const blob = new Blob([data.pem], {
    type: 'application/x-pem-file;charset=utf-8',
  });
  downloadFile(blob, formatFileName(certificate.common_name), 'pem');
};

export const DeviceAttestationCertificates = () => {
  const tableState = useTableState({
    id: TableId.DeviceAttestationCertificates,
    initialSorting: [{ id: 'name', desc: false }],
  });
  const { search, sorting } = tableState;
  const activeSorting = sorting[0];

  const { data, fetchNextPage, isFetchingNextPage, isLoading } = useInfiniteQuery({
    queryKey: ['device-attestation', 'certificates', { search, sorting }],
    initialPageParam: 1,
    queryFn: ({ pageParam }) =>
      api.deviceAttestation.getCertificates({
        page: pageParam,
        search: search.length > 0 ? search : undefined,
        sort_by: activeSorting?.id as TpmCaCertificateSortKey | undefined,
        sort_order: activeSorting ? (activeSorting.desc ? 'desc' : 'asc') : undefined,
      }),
    placeholderData: keepPreviousData,
    getNextPageParam: (lastPage) => lastPage?.pagination.next_page,
  });

  const certificates = useMemo(
    () => data?.pages.flatMap((page) => page.data) ?? [],
    [data?.pages],
  );
  const lastPage = data?.pages[data.pages.length - 1];
  const hasNextPage = isPresent(lastPage) && lastPage.pagination.next_page !== null;

  const { mutate: downloadPem } = useMutation({
    mutationFn: downloadCertificatePem,
    onError: () => {
      Snackbar.error(m.settings_device_attestation_download_error());
    },
  });

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('common_name', {
          id: 'name',
          header: m.settings_device_attestation_col_ca(),
          enableSorting: true,
          size: 300,
          meta: {
            flex: true,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('not_after', {
          header: m.settings_device_attestation_col_valid_until(),
          enableSorting: true,
          size: 180,
          cell: (info) => (
            <TableCell>
              <span>{displayDate(info.getValue())}</span>
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'download',
          header: '',
          size: tableEditColumnSize,
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
          cell: (info) => (
            <TableCell>
              <IconButton
                icon="download"
                onClick={() => {
                  downloadPem(info.row.original);
                }}
              />
            </TableCell>
          ),
        }),
      ]),
    [downloadPem],
  );

  const layout = useTableLayout({
    data: certificates,
    columns,
    state: tableState,
    serverSide: true,
    search: true,
    disableSettings: true,
  });

  return (
    <TableLayout
      layout={layout}
      title={m.settings_device_attestation_table_title()}
      loading={isLoading}
      testId="device-attestation-certificates-table"
      bodyProps={{
        hasNextPage,
        loadingNextPage: isFetchingNextPage,
        onNextPage: () => {
          fetchNextPage();
        },
      }}
    />
  );
};
