export const TableEmptyStateVariant = {
  NoData: 'no-data',
  Search: 'search',
  Filters: 'filters',
  SearchFilters: 'search-filters',
} as const;

export type TableEmptyStateVariantValue =
  (typeof TableEmptyStateVariant)[keyof typeof TableEmptyStateVariant];

export type TableEmptyStateProps = {
  variant: TableEmptyStateVariantValue;
  onResetSearch?: () => void;
  onResetFilters?: () => void;
};
