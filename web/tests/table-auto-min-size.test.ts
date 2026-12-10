import { describe, expect, it } from 'vitest';
import type { TableHeaderMetrics } from '../src/shared/defguard-ui/components/table/types';
import { applyAutoMinSize } from '../src/shared/defguard-ui/components/table/utils/applyAutoMinSize';
import { measureHeaderMinSize } from '../src/shared/defguard-ui/components/table/utils/measureHeaderMinSize';

const metrics: TableHeaderMetrics = { font: '600 12px Geist', spacing: 8 };
const measure = (text: string) => text.length * 10;
const noCanvas = () => undefined;

const paddingAndBorder = 8 * 2 + 2;
const iconSlot = 8 + 20;

describe('measureHeaderMinSize', () => {
  it('adds padding and border to the title width', () => {
    expect(
      measureHeaderMinSize(
        'Name',
        { sortable: false, filterable: false },
        metrics,
        measure,
      ),
    ).toBe(40 + paddingAndBorder);
  });

  it('reserves a slot for the sort icon and the filter button', () => {
    expect(
      measureHeaderMinSize(
        'Name',
        { sortable: true, filterable: true },
        metrics,
        measure,
      ),
    ).toBe(40 + paddingAndBorder + iconSlot * 2);
  });

  it('rounds fractional text widths up', () => {
    expect(
      measureHeaderMinSize(
        'x',
        { sortable: false, filterable: false },
        metrics,
        () => 10.2,
      ),
    ).toBe(11 + paddingAndBorder);
  });

  it('returns undefined when text cannot be measured', () => {
    expect(
      measureHeaderMinSize(
        'Name',
        { sortable: false, filterable: false },
        metrics,
        noCanvas,
      ),
    ).toBeUndefined();
  });
});

describe('applyAutoMinSize', () => {
  it('sets minSize from the header title', () => {
    const [column] = applyAutoMinSize([{ header: 'Name' }], false, metrics, measure);
    expect(column.minSize).toBe(40 + paddingAndBorder);
  });

  it('counts the sort icon only when the column enables sorting', () => {
    const [sortable, plain] = applyAutoMinSize(
      [{ header: 'Name', enableSorting: true }, { header: 'Name' }],
      false,
      metrics,
      measure,
    );
    expect(sortable.minSize).toBe(40 + paddingAndBorder + iconSlot);
    expect(plain.minSize).toBe(40 + paddingAndBorder);
  });

  it('counts the filter button only when options and table messages exist', () => {
    const filterColumn = {
      header: 'Name',
      enableColumnFilter: true,
      meta: { filterOptions: [] },
    };
    const [withMessages] = applyAutoMinSize([filterColumn], true, metrics, measure);
    const [withoutMessages] = applyAutoMinSize([filterColumn], false, metrics, measure);
    expect(withMessages.minSize).toBe(40 + paddingAndBorder + iconSlot);
    expect(withoutMessages.minSize).toBe(40 + paddingAndBorder);
  });

  it('treats an explicit minSize as a floor', () => {
    const [raised, ignored] = applyAutoMinSize(
      [
        { header: 'Name', minSize: 300 },
        { header: 'Name', minSize: 10 },
      ],
      false,
      metrics,
      measure,
    );
    expect(raised.minSize).toBe(300);
    expect(ignored.minSize).toBe(40 + paddingAndBorder);
  });

  it('leaves empty, non-string and unmeasurable headers untouched', () => {
    const empty = { header: '', minSize: 60 };
    const rendered = { header: () => 'Name' };
    const [emptyResult, renderedResult] = applyAutoMinSize(
      [empty, rendered],
      false,
      metrics,
      measure,
    );
    expect(emptyResult).toBe(empty);
    expect(renderedResult).toBe(rendered);

    const plain = { header: 'Name' };
    expect(applyAutoMinSize([plain], false, metrics, noCanvas)[0]).toBe(plain);
  });

  it('measures leaf columns inside groups', () => {
    const [group] = applyAutoMinSize(
      [{ header: 'Group', columns: [{ header: 'Name' }] }],
      false,
      metrics,
      measure,
    );
    expect(group.columns?.[0].minSize).toBe(40 + paddingAndBorder);
  });
});
