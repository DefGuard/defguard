import './style.scss';
import { useMemo } from 'react';
import { m } from '../../../../paraglide/messages';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import { TableEmptyIconFilters } from './assets/TableEmptyIconFilters';
import { TableEmptyIconNoData } from './assets/TableEmptyIconNoData';
import { TableEmptyIconSearch } from './assets/TableEmptyIconSearch';
import type { TableEmptyStateProps } from './types';

export const TableEmptyState = ({
  variant,
  onResetSearch,
  onResetFilters,
}: TableEmptyStateProps) => {
  const content = useMemo(() => {
    switch (variant) {
      case 'no-data':
        return {
          Icon: TableEmptyIconNoData,
          title: m.cmp_table_empty_no_data_title(),
          subtitle: m.cmp_table_empty_no_data_subtitle(),
          showResetSearch: false,
          showResetFilters: false,
        };
      case 'search':
        return {
          Icon: TableEmptyIconSearch,
          title: m.cmp_table_empty_search_title(),
          subtitle: m.cmp_table_empty_search_subtitle(),
          showResetSearch: true,
          showResetFilters: false,
        };
      case 'filters':
        return {
          Icon: TableEmptyIconFilters,
          title: m.cmp_table_empty_filters_title(),
          subtitle: m.cmp_table_empty_filters_subtitle(),
          showResetSearch: false,
          showResetFilters: true,
        };
      case 'search-filters':
        return {
          Icon: TableEmptyIconFilters,
          title: m.cmp_table_empty_filters_title(),
          subtitle: m.cmp_table_empty_search_filters_subtitle(),
          showResetSearch: true,
          showResetFilters: true,
        };
    }
  }, [variant]);

  const { Icon } = content;
  const hasResetSearch = content.showResetSearch && isPresent(onResetSearch);
  const hasResetFilters = content.showResetFilters && isPresent(onResetFilters);

  return (
    <div
      className="table-empty-state"
      data-testid="table-empty-state"
      data-variant={variant}
    >
      <Icon />
      <p className="title">{content.title}</p>
      <p className="subtitle">{content.subtitle}</p>
      {(hasResetSearch || hasResetFilters) && (
        <div className="actions">
          {hasResetSearch && (
            <button
              type="button"
              className="action"
              data-testid="table-empty-state-reset-search"
              onClick={onResetSearch}
            >
              {m.cmp_table_empty_reset_search()}
            </button>
          )}
          {hasResetFilters && (
            <button
              type="button"
              className="action"
              data-testid="table-empty-state-reset-filters"
              onClick={onResetFilters}
            >
              {m.cmp_table_empty_reset_filters()}
            </button>
          )}
        </div>
      )}
    </div>
  );
};
