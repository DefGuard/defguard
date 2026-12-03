import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { ChipToggleGroup } from '../src/shared/components/ChipToggleGroup/ChipToggleGroup';

const options = [
  { id: 'allowed', label: 'Allowed' },
  { id: 'blocked', label: 'Blocked' },
];

const renderGroup = (value: string[]) => {
  const onChange = vi.fn();
  render(
    <ChipToggleGroup
      options={options}
      value={value}
      allLabel="All"
      onChange={onChange}
    />,
  );
  return onChange;
};

describe('ChipToggleGroup', () => {
  it('marks All active when nothing is selected', () => {
    renderGroup([]);
    expect(screen.getByRole('button', { name: 'All' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    expect(screen.getByRole('button', { name: 'Blocked' })).toHaveAttribute(
      'aria-pressed',
      'false',
    );
  });

  it('adds a value to the selection', () => {
    const onChange = renderGroup([]);
    fireEvent.click(screen.getByRole('button', { name: 'Blocked' }));
    expect(onChange).toHaveBeenCalledWith(['blocked']);
  });

  it('collapses to All once every value is selected', () => {
    const onChange = renderGroup(['allowed']);
    fireEvent.click(screen.getByRole('button', { name: 'Blocked' }));
    expect(onChange).toHaveBeenCalledWith([]);
  });

  it('clears the selection from the All chip', () => {
    const onChange = renderGroup(['blocked']);
    fireEvent.click(screen.getByRole('button', { name: 'All' }));
    expect(onChange).toHaveBeenCalledWith([]);
  });
});
