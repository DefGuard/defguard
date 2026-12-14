import './style.scss';
import { useMemo, useState } from 'react';
import { m } from '../../../../paraglide/messages';
import type { ConnectionEventFilterOptions } from '../../../../shared/api/types';
import { ChipToggleGroup } from '../../../../shared/components/ChipToggleGroup/ChipToggleGroup';
import { Controls } from '../../../../shared/components/Controls/Controls';
import type { SelectionOption } from '../../../../shared/components/SelectionSection/type';
import { Button } from '../../../../shared/defguard-ui/components/Button/Button';
import { Input } from '../../../../shared/defguard-ui/components/Input/Input';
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
import {
  isValidAddressList,
  isValidPortList,
  normalizeTextFilters,
  textFieldValue,
} from './helpers';

type FilterValue = string | number;

type OptionsFilterField = {
  id: string;
  label: string;
  kind: 'chips' | 'select';
  options: SelectionOption<FilterValue>[];
};

type TextFilterField = {
  id: string;
  label: string;
  kind: 'text';
  isValid: (value: string) => boolean;
};

type FilterField = OptionsFilterField | TextFilterField;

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

export const ConnectionFiltersModal = ({ isOpen, onClose, ...contentProps }: Props) => {
  return (
    <Modal
      id="connection-filters-modal"
      contentClassName="connection-filters-modal"
      size="primary"
      title={m.connections_filters_title()}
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
      placeholder={m.connections_filters_all()}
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
  const [invalidFields, setInvalidFields] = useState(() => new Set<string>());
  const hasDraftFilters = Object.values(draft).some((values) =>
    values.some((item) => String(item).trim().length > 0),
  );

  const fields = useMemo(
    (): FilterField[] => [
      {
        id: 'status',
        label: m.connections_col_status(),
        kind: 'chips',
        options: statusFilterOptions,
      },
      {
        id: 'user',
        label: m.connections_filters_users(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.users),
      },
      {
        id: 'device',
        label: m.connections_filters_devices(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.devices),
      },
      {
        id: 'source',
        label: m.connections_col_source(),
        kind: 'text',
        isValid: isValidAddressList,
      },
      {
        id: 'direction',
        label: m.connections_col_direction(),
        kind: 'chips',
        options: directionFilterOptions,
      },
      {
        id: 'gateway',
        label: m.connections_col_gateway(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.gateways),
      },
      {
        id: 'protocol',
        label: m.connections_col_protocol(),
        kind: 'select',
        options: protocolFilterOptions,
      },
      {
        id: 'port',
        label: m.connections_col_port(),
        kind: 'text',
        isValid: isValidPortList,
      },
      {
        id: 'destination',
        label: m.connections_col_destination(),
        kind: 'text',
        isValid: isValidAddressList,
      },
      {
        id: 'location',
        label: m.connections_col_location(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.locations),
      },
      {
        id: 'rule',
        label: m.connections_col_rule(),
        kind: 'select',
        options: toSelectionOptions(filterOptions?.rules),
      },
    ],
    [filterOptions],
  );

  const setField = (id: string, values: FilterValue[]) => {
    setDraft((current) => ({ ...current, [id]: values }));
  };

  const handleTextChange = (id: string, inputValue: string | number | null) => {
    setField(id, [String(inputValue ?? '')]);
    setInvalidFields((current) => {
      if (!current.has(id)) return current;
      const clone = new Set(current);
      clone.delete(id);
      return clone;
    });
  };

  const handleApply = () => {
    const textFields = fields.filter(
      (field): field is TextFilterField => field.kind === 'text',
    );
    const normalized = normalizeTextFilters(
      draft,
      textFields.map(({ id }) => id),
    );
    const invalid = new Set(
      textFields
        .filter((field) => {
          const fieldValue = textFieldValue(normalized, field.id);
          return fieldValue.length > 0 && !field.isValid(fieldValue);
        })
        .map(({ id }) => id),
    );
    setInvalidFields(invalid);
    if (invalid.size > 0) return;
    onApply(normalized);
    onClose();
  };

  return (
    <>
      <div className="filters">
        {fields.map((field) => {
          const fieldValue = draft[field.id] ?? [];
          const testId = `connections-filter-${field.id}`;
          return (
            <div className="filter-row" key={field.id}>
              <p className="label">{field.label}</p>
              {field.kind === 'chips' && (
                <ChipToggleGroup
                  options={field.options}
                  value={fieldValue}
                  allLabel={m.connections_filters_all()}
                  testId={testId}
                  onChange={(values) => {
                    setField(field.id, values);
                  }}
                />
              )}
              {field.kind === 'text' && (
                <Input
                  value={textFieldValue(draft, field.id)}
                  error={invalidFields.has(field.id) ? m.form_error_invalid() : null}
                  testId={testId}
                  onChange={(inputValue) => {
                    handleTextChange(field.id, inputValue);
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
        {hasDraftFilters && (
          <Button
            variant="outlined"
            text={m.connections_filters_reset_all()}
            testId="connections-filters-reset"
            onClick={() => {
              setDraft({});
              setInvalidFields(new Set());
            }}
          />
        )}
        <div className="right">
          <Button
            variant="secondary"
            text={m.controls_cancel()}
            testId="connections-filters-cancel"
            onClick={onClose}
          />
          <Button
            variant="primary"
            text={m.connections_filters_apply()}
            testId="connections-filters-apply"
            onClick={handleApply}
          />
        </div>
      </Controls>
    </>
  );
};
