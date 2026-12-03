import type { ColumnFiltersState } from '@tanstack/react-table';
import type { ColumnFilterParams } from './columnFilters';

export const mapApiParamsToColumnFilters = (
  params: ColumnFilterParams,
): ColumnFiltersState => {
  return Object.entries(params)
    .filter(([, values]) => values.length > 0)
    .map(([id, values]) => ({ id, value: values }));
};
