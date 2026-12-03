import './style.scss';
import { useMemo } from 'react';
import { Chip } from '../../defguard-ui/components/Chip/Chip';
import type { SelectionKey, SelectionOption } from '../SelectionSection/type';

type Props<T extends SelectionKey> = {
  options: SelectionOption<T>[];
  value: T[];
  onChange: (value: T[]) => void;
  allLabel: string;
  testId?: string;
};

export const ChipToggleGroup = <T extends SelectionKey>({
  options,
  value,
  onChange,
  allLabel,
  testId,
}: Props<T>) => {
  const selected = useMemo(() => new Set(value), [value]);
  const allActive = useMemo(
    () => options.every(({ id }) => !selected.has(id)),
    [options, selected],
  );

  const toggle = (id: T) => {
    const next = selected.has(id) ? value.filter((v) => v !== id) : [...value, id];
    onChange(options.every((option) => next.includes(option.id)) ? [] : next);
  };

  return (
    <div className="chip-toggle-group" data-testid={testId}>
      <Chip
        variant="action"
        size="lg"
        text={allLabel}
        active={allActive}
        onClick={() => {
          onChange([]);
        }}
      />
      {options.map((option) => (
        <Chip
          key={option.id}
          variant="action"
          size="lg"
          text={option.label}
          active={selected.has(option.id)}
          onClick={() => {
            toggle(option.id);
          }}
        />
      ))}
    </div>
  );
};
