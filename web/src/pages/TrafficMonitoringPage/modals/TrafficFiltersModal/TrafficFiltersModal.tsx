import './style.scss';
import { useMemo, useState } from 'react';
import { m } from '../../../../paraglide/messages';
import type { ConnectionEventFilterOptions } from '../../../../shared/api/types';
import { ChipToggleGroup } from '../../../../shared/components/ChipToggleGroup/ChipToggleGroup';
import { Controls } from '../../../../shared/components/Controls/Controls';
import type { SelectionOption } from '../../../../shared/components/SelectionSection/type';
import { Button } from '../../../../shared/defguard-ui/components/Button/Button';
import { Modal } from '../../../../shared/defguard-ui/components/Modal/Modal';
import { MultiSelect } from '../../../../shared/defguard-ui/components/MultiSelect/MultiSelect';
import type { SelectOption } from '../../../../shared/defguard-ui/components/Select/types';
import { TooltipContent } from '../../../../shared/defguard-ui/providers/tooltip/TooltipContent';
import { TooltipProvider } from '../../../../shared/defguard-ui/providers/tooltip/TooltipContext';
import { TooltipTrigger } from '../../../../shared/defguard-ui/providers/tooltip/TooltipTrigger';
import type { ColumnFilterParams } from '../../../../shared/utils/columnFilters';
import {
  directionFilterOptions,
  protocolFilterOptions,
  statusFilterOptions,
  toSelectionOptions,
} from '../../filterOptions';

type FilterValue = string | number;

type FilterField = {
  id: string;
  label: string;
  kind: 'chips' | 'select';
  options: SelectionOption<FilterValue>[];
};

type Props = {
  isOpen: boolean;
  value: ColumnFilterParams;
  filterOptions: ConnectionEventFilterOptions | undefined;
  onApply: (value: ColumnFilterParams) => void;
  onClose: () => void;
};

const toSelectOptions = (
  options: SelectionOption<FilterValue>[],
): SelectOption<FilterValue>[] =>
  options.map(({ id, label }) => ({ key: id, label, value: id }));

export const TrafficFiltersModal = ({ isOpen, onClose, ...contentProps }: Props) => {
  return (
    <Modal
      id="traffic-filters-modal"
      contentClassName="traffic-filters-modal"
      size="primary"
      title={m.traffic_filters_title()}
      isOpen={isOpen}
      onClose={onClose}
    >
      <ModalContent onClose={onClose} {...contentProps} />
    </Modal>
  );
};

type FilterSelectProps = {
  options: SelectionOption<FilterValue>[];
  value: FilterValue[];
  testId: string;
  onChange: (value: FilterValue[]) => void;
};

const FilterSelect = ({ options, value, testId, onChange }: FilterSelectProps) => {
  const select = (
    <MultiSelect
      options={toSelectOptions(options)}
      value={value}
      placeholder={m.traffic_filters_all()}
      noResultsText={m.search_empty_common_title()}
      allSelectedText={m.cmp_multi_select_all_selected()}
      disabled={options.length === 0}
      testId={testId}
      onChange={onChange}
    />
  );

  if (options.length > 0) return select;

  return (
    <TooltipProvider>
      <TooltipTrigger>
        <div>{select}</div>
      </TooltipTrigger>
      <TooltipContent>
        <p>{m.cmp_selection_section_no_options_subtitle()}</p>
      </TooltipContent>
    </TooltipProvider>
  );
};

const ModalContent = ({
  value,
  filterOptions,
  onApply,
  onClose,
}: Omit<Props, 'isOpen'>) => {
  const [draft, setDraft] = useState<ColumnFilterParams>(() => value);

  const fields = useMemo(
    (): FilterField[] => [
      {
        id: 'status',
        label: m.traffic_col_status(),
        kind: 'chips',
        options: statusFilterOptions,
      },
      {
        id: 'device',
        label: m.traffic_col_device(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.devices),
      },
      {
        id: 'direction',
        label: m.traffic_col_direction(),
        kind: 'chips',
        options: directionFilterOptions,
      },
      {
        id: 'gateway',
        label: m.traffic_col_gateway(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.gateways),
      },
      {
        id: 'protocol',
        label: m.traffic_col_protocol(),
        kind: 'select',
        options: protocolFilterOptions,
      },
      {
        id: 'location',
        label: m.traffic_col_location(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.locations),
      },
      {
        id: 'rule',
        label: m.traffic_col_rule(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.rules),
      },
    ],
    [filterOptions],
  );

  const setField = (id: string, values: FilterValue[]) => {
    setDraft((current) => ({ ...current, [id]: values }));
  };

  return (
    <>
      <div className="filters">
        {fields.map((field) => {
          const fieldValue = draft[field.id] ?? [];
          const testId = `traffic-filter-${field.id}`;
          return (
            <div className="filter-row" key={field.id}>
              <p className="label">{field.label}</p>
              {field.kind === 'chips' && (
                <ChipToggleGroup
                  options={field.options}
                  value={fieldValue}
                  allLabel={m.traffic_filters_all()}
                  testId={testId}
                  onChange={(values) => {
                    setField(field.id, values);
                  }}
                />
              )}
              {field.kind === 'select' && (
                <FilterSelect
                  options={field.options}
                  value={fieldValue}
                  testId={testId}
                  onChange={(values) => {
                    setField(field.id, values);
                  }}
                />
              )}
            </div>
          );
        })}
      </div>
      <Controls>
        <div className="right">
          <Button
            variant="secondary"
            text={m.controls_cancel()}
            testId="traffic-filters-cancel"
            onClick={onClose}
          />
          <Button
            variant="primary"
            text={m.traffic_filters_apply()}
            testId="traffic-filters-apply"
            onClick={() => {
              onApply(draft);
              onClose();
            }}
          />
        </div>
      </Controls>
    </>
  );
};
