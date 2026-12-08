import { useNavigate } from '@tanstack/react-router';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import type { MfaFlowListItemResponse } from '../../shared/api/types';
import type { SelectionOption } from '../../shared/components/SelectionSection/type';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../shared/components/table/tableIds';
import { matchesSearch } from '../../shared/components/table/utils/matchesSearch';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import { IconKind } from '../../shared/defguard-ui/components/Icon';
import { Icon } from '../../shared/defguard-ui/components/Icon/Icon';
import type { MenuItemsGroup } from '../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import {
  createDgColumnHelper,
  type DgFilterFn,
} from '../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../shared/defguard-ui/providers/snackbar/snackbar';
import { TooltipContent } from '../../shared/defguard-ui/providers/tooltip/TooltipContent';
import { TooltipProvider } from '../../shared/defguard-ui/providers/tooltip/TooltipContext';
import { TooltipTrigger } from '../../shared/defguard-ui/providers/tooltip/TooltipTrigger';
import { ThemeVariable } from '../../shared/defguard-ui/types';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { closeModal, openModal } from '../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../shared/hooks/modalControls/modalTypes';
import {
  getDeleteMfaFlowModalData,
  getMfaFlowDeleteBlockingLocations,
  getMfaFlowDeleteConflictLocations,
  openMfaFlowDeleteBlockedModal,
} from './mfaFlows';

type Props = {
  flows: MfaFlowListItemResponse[];
  addButtonProps: ButtonProps;
};

const columnHelper = createDgColumnHelper<MfaFlowListItemResponse>();

const filterByStepCount: DgFilterFn<MfaFlowListItemResponse> = (
  row,
  columnId,
  selectedCounts: number[],
) => selectedCounts.includes(row.getValue<number>(columnId));
filterByStepCount.autoRemove = (value) => !Array.isArray(value) || value.length === 0;

const searchFlow = (flow: MfaFlowListItemResponse, query: string) =>
  matchesSearch(query, flow.title);

export const MfaFlowsTable = ({ flows, addButtonProps }: Props) => {
  const navigate = useNavigate();
  const stepCountOptions = useMemo(
    (): SelectionOption<number>[] =>
      [...new Set(flows.map((flow) => flow.step_count))]
        .sort((left, right) => left - right)
        .map((count) => ({ id: count, label: String(count) })),
    [flows],
  );
  const locationOptions = useMemo(
    (): SelectionOption<number>[] =>
      [
        ...new Map(
          flows.flatMap((flow) => flow.locations).map((loc) => [loc.id, loc.name]),
        ),
      ]
        .sort(([, left], [, right]) => left.localeCompare(right))
        .map(([id, label]) => ({ id, label })),
    [flows],
  );
  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('title', {
          header: m.mfa_flows_table_title(),
          size: 350,
          cell: (info) => (
            <TableCell data-testid={`mfa-flow-row-${info.row.original.id}`}>
              <span>{info.getValue()}</span>
              {isPresent(info.row.original.unavailable_reason) && (
                <TooltipProvider>
                  <TooltipTrigger>
                    <Icon
                      icon={IconKind.WarningFilled}
                      staticColor={ThemeVariable.FgAttention}
                    />
                  </TooltipTrigger>
                  <TooltipContent>
                    <p>{m.mfa_flow_unavailable_warning()}</p>
                  </TooltipContent>
                </TooltipProvider>
              )}
            </TableCell>
          ),
        }),
        columnHelper.accessor('step_count', {
          header: m.mfa_flows_table_steps(),
          size: 140,
          enableColumnFilter: true,
          filterFn: filterByStepCount,
          meta: { filterOptions: stepCountOptions },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor((flow) => flow.locations.map((location) => location.id), {
          id: 'locations',
          header: m.mfa_flows_table_locations(),
          size: 350,
          enableColumnFilter: true,
          filterFn: 'arrIncludesSome',
          meta: { flex: true, filterOptions: locationOptions },
          cell: (info) => {
            const { locations } = info.row.original;
            return (
              <TableCell>
                <span>
                  {locations.length > 0
                    ? locations.map((location) => location.name).join(', ')
                    : '-'}
                </span>
              </TableCell>
            );
          },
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
            const flow = info.row.original;
            const menuItems: MenuItemsGroup[] = [
              {
                items: [
                  {
                    text: m.controls_edit(),
                    testId: `edit-mfa-flow-${flow.id}`,
                    icon: 'edit',
                    onClick: () => {
                      void navigate({
                        to: '/mfa-flow/$id/edit',
                        params: { id: String(flow.id) },
                      });
                    },
                  },
                ],
              },
              {
                items: [
                  {
                    text: m.controls_delete(),
                    testId: `delete-mfa-flow-${flow.id}`,
                    icon: 'delete',
                    variant: 'danger',
                    onClick: () => {
                      const blockingLocations = getMfaFlowDeleteBlockingLocations(flow);
                      if (blockingLocations.length > 0) {
                        openMfaFlowDeleteBlockedModal(blockingLocations);
                        return;
                      }
                      openModal(ModalName.ConfirmAction, {
                        ...getDeleteMfaFlowModalData(flow),
                        onSuccess: () => Snackbar.default(m.mfa_flow_deleted()),
                        onError: (_message, _code, error) => {
                          // The list can be stale, so the server refusal opens the same modal.
                          const conflictLocations =
                            getMfaFlowDeleteConflictLocations(error);
                          if (isPresent(conflictLocations)) {
                            closeModal(ModalName.ConfirmAction);
                            openMfaFlowDeleteBlockedModal(conflictLocations);
                            return;
                          }
                          Snackbar.error(m.mfa_flow_delete_failed());
                        },
                      });
                    },
                  },
                ],
              },
            ];

            return (
              <TableEditCell
                menuItems={menuItems}
                testId={`mfa-flow-actions-${flow.id}`}
              />
            );
          },
        }),
      ]),
    [navigate, stepCountOptions, locationOptions],
  );
  const layout = useTableLayout({
    id: TableId.MfaFlows,
    data: flows,
    columns,
    search: true,
    searchFn: searchFlow,
  });

  return (
    <TableLayout
      layout={layout}
      title={m.mfa_flows_table_heading()}
      primaryAction={addButtonProps}
      testId="mfa-flows-table"
    />
  );
};
