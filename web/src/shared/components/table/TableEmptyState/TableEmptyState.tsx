import './style.scss';
import { useMemo } from 'react';
import { m } from '../../../../paraglide/messages';
import { Button } from '../../../defguard-ui/components/Button/Button';
import { IconKind } from '../../../defguard-ui/components/Icon/icon-types';
import { SizedBox } from '../../../defguard-ui/components/SizedBox/SizedBox';
import { ThemeSpacing } from '../../../defguard-ui/types';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import { TableEmptyIconFilters } from './icons/TableEmptyIconFilters';
import { TableEmptyIconNoData } from './icons/TableEmptyIconNoData';
import { TableEmptyIconSearch } from './icons/TableEmptyIconSearch';
import type { TableEmptyStateVariantValue } from './types';

type Props = {
  variant: TableEmptyStateVariantValue;
  onResetSearch?: () => void;
  onResetFilters?: () => void;
};

export const TableEmptyState = ({ variant, onResetSearch, onResetFilters }: Props) => {
  const content = useMemo(() => {
    switch (variant) {
      case 'no-data':
        return {
          Icon: TableEmptyIconNoData,
          title: m.cmp_table_empty_no_data_title(),
          subtitle: m.cmp_table_empty_no_data_subtitle(),
          showResetSearch: false,
          showResetFilters: false,
          outlinedActions: false,
        };
      case 'search':
        return {
          Icon: TableEmptyIconSearch,
          title: m.cmp_table_empty_search_title(),
          subtitle: m.cmp_table_empty_search_subtitle(),
          showResetSearch: true,
          showResetFilters: false,
          outlinedActions: false,
        };
      case 'filters':
        return {
          Icon: TableEmptyIconFilters,
          title: m.cmp_table_empty_filters_title(),
          subtitle: m.cmp_table_empty_filters_subtitle(),
          showResetSearch: false,
          showResetFilters: true,
          outlinedActions: false,
        };
      case 'search-filters':
        return {
          Icon: TableEmptyIconFilters,
          title: m.cmp_table_empty_filters_title(),
          subtitle: m.cmp_table_empty_search_filters_subtitle(),
          showResetSearch: true,
          showResetFilters: true,
          outlinedActions: true,
        };
    }
  }, [variant]);

  const { Icon } = content;
  const hasResetSearch = content.showResetSearch && isPresent(onResetSearch);
  const hasResetFilters = content.showResetFilters && isPresent(onResetFilters);
  const hasActions = hasResetSearch || hasResetFilters;

  return (
    <div
      className="table-empty-state"
      data-testid="table-empty-state"
      data-variant={variant}
    >
      <Icon />
      <SizedBox height={ThemeSpacing.Lg} />
      <p className="title">{content.title}</p>
      <SizedBox height={ThemeSpacing.Xs} />
      <p className="subtitle">{content.subtitle}</p>
      {hasActions && content.outlinedActions && (
        <>
          <SizedBox height={ThemeSpacing.Lg} />
          <div className="actions outlined">
            {hasResetSearch && (
              <Button
                variant="outlined"
                iconLeft={IconKind.Search}
                text={m.cmp_table_empty_reset_search()}
                testId="table-empty-state-reset-search"
                onClick={onResetSearch}
              />
            )}
            {hasResetFilters && (
              <Button
                variant="outlined"
                iconLeft={IconKind.Filtration}
                text={m.cmp_table_empty_reset_filters()}
                testId="table-empty-state-reset-filters"
                onClick={onResetFilters}
              />
            )}
          </div>
        </>
      )}
      {hasActions && !content.outlinedActions && (
        <>
          <SizedBox height={ThemeSpacing.Xl} />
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
        </>
      )}
    </div>
  );
};
