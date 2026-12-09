import './style.scss';
import type { RowData } from '@tanstack/react-table';
import { type ComponentProps, type ReactNode, useMemo, useState } from 'react';
import { m } from '../../../../paraglide/messages';
import { Button } from '../../../defguard-ui/components/Button/Button';
import type { ButtonProps } from '../../../defguard-ui/components/Button/types';
import { DateInput } from '../../../defguard-ui/components/DateInput/DateInput';
import { Search } from '../../../defguard-ui/components/Search/Search';
import { TableBody } from '../../../defguard-ui/components/table/TableBody/TableBody';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import { TableSkeleton } from '../../skeleton/TableSkeleton/TableSkeleton';
import type { TableLayoutController } from '../hooks/useTableLayout';
import { TableEmptyState } from '../TableEmptyState/TableEmptyState';
import {
  TableEmptyStateVariant,
  type TableEmptyStateVariantValue,
} from '../TableEmptyState/types';
import { TableSettingsButton } from '../TableSettingsButton/TableSettingsButton';
import { isDefaultSettingsColumns } from '../TableSettingsModal/helpers';
import { TableSettingsModal } from '../TableSettingsModal/TableSettingsModal';
import type { TableColumnFiltersState } from '../types';
import { getTableSettingsColumns } from '../utils/getTableSettingsColumns';
import { normalizeColumnOrder } from '../utils/normalizeColumnOrder';
import { TableLayoutTop } from './components/TableLayoutTop/TableLayoutTop';

type Props<TData extends RowData> = {
  layout: TableLayoutController<TData>;
  title: string;
  actions?: ReactNode;
  primaryAction?: ButtonProps;
  trailingActions?: ReactNode;
  loading?: boolean;
  testId?: string;
  bodyProps?: Omit<ComponentProps<typeof TableBody<TData>>, 'table'>;
};

const hasActiveColumnFilters = (columnFilters: TableColumnFiltersState) =>
  columnFilters.some(({ value }) => {
    if (Array.isArray(value)) return value.length > 0;
    return isPresent(value) && value !== '';
  });

export const TableLayout = <TData extends RowData>({
  layout,
  title,
  actions,
  primaryAction,
  trailingActions,
  bodyProps,
  testId,
  loading = false,
}: Props<TData>) => {
  const { table, state } = layout;
  const rowsCount = table.getRowModel().rows.length;
  const [settingsOpen, setSettingsOpen] = useState(false);
  const settingsColumns = layout.settings ? getTableSettingsColumns(table) : [];
  const hasHiddenColumns = settingsColumns.some(({ visible }) => !visible);

  const dateInputLabels = useMemo(
    () => ({
      start: m.cmp_table_date_range_start(),
      end: m.cmp_table_date_range_end(),
      reset: m.controls_reset(),
      cancel: m.controls_cancel(),
      apply: m.controls_apply(),
      presets: {
        last24Hours: m.cmp_table_date_range_last_24_hours(),
        last7Days: m.cmp_table_date_range_last_7_days(),
        last30Days: m.cmp_table_date_range_last_30_days(),
        last3Months: m.cmp_table_date_range_last_3_months(),
      },
    }),
    [],
  );

  const filtersActive =
    hasActiveColumnFilters(state.columnFilters) || isPresent(state.dateRange);

  const emptyVariant = useMemo((): TableEmptyStateVariantValue => {
    const searchActive = isPresent(layout.search) && state.search.trim().length > 0;
    if (searchActive && filtersActive) return TableEmptyStateVariant.SearchFilters;
    if (searchActive) return TableEmptyStateVariant.Search;
    if (filtersActive) return TableEmptyStateVariant.Filters;
    return TableEmptyStateVariant.NoData;
  }, [layout.search, state.search, filtersActive]);

  const resetFilters = () => {
    state.setColumnFilters([]);
    state.setDateRange(null);
  };

  if (loading) return <TableSkeleton />;

  return (
    <div className="table-layout" data-testid={testId}>
      <TableLayoutTop title={title}>
        {actions}
        {filtersActive && (
          <Button
            className="reset-filters"
            variant="empty"
            text={m.cmp_table_empty_reset_filters()}
            testId="table-reset-filters"
            onClick={resetFilters}
          />
        )}
        {isPresent(layout.search) && (
          <Search
            placeholder={layout.search.placeholder}
            initialValue={state.search}
            value={state.search}
            onChange={state.setSearch}
          />
        )}
        {layout.dateRange && (
          <DateInput
            placeholder={m.cmp_table_date_range_placeholder()}
            testId="date-input"
            labels={dateInputLabels}
            value={state.dateRange}
            onChange={state.setDateRange}
          />
        )}
        {isPresent(primaryAction) && <Button {...primaryAction} />}
        {trailingActions}
        {layout.settings && (
          <TableSettingsButton
            testId="table-settings"
            active={settingsOpen}
            indicator={hasHiddenColumns}
            onClick={() => {
              setSettingsOpen(true);
            }}
          />
        )}
      </TableLayoutTop>
      <TableBody table={table} {...bodyProps} />
      {rowsCount === 0 && (
        <TableEmptyState
          variant={emptyVariant}
          onResetSearch={() => {
            state.setSearch('');
          }}
          onResetFilters={resetFilters}
        />
      )}
      {layout.settings && (
        <TableSettingsModal
          isOpen={settingsOpen}
          initialColumns={settingsColumns}
          isDefault={
            isDefaultSettingsColumns(
              settingsColumns,
              normalizeColumnOrder([], table.options.columns),
            ) && layout.preferences.isDefault
          }
          onChange={(columns) => {
            table.setColumnOrder(columns.map(({ id }) => id));
            table.setColumnVisibility((current) => ({
              ...current,
              ...Object.fromEntries(columns.map(({ id, visible }) => [id, visible])),
            }));
            if (layout.keepHiddenColumnFilters) return;
            // a filter on a hidden column has no header left to show or clear it
            const hiddenIds = new Set(
              columns.filter(({ visible }) => !visible).map(({ id }) => id),
            );
            if (state.columnFilters.some(({ id }) => hiddenIds.has(id))) {
              table.setColumnFilters((current) =>
                current.filter(({ id }) => !hiddenIds.has(id)),
              );
            }
          }}
          onReset={layout.preferences.reset}
          onClose={() => {
            setSettingsOpen(false);
          }}
        />
      )}
    </div>
  );
};
