import { describe, expect, it } from 'vitest';
import { normalizeColumnOrder } from '../src/shared/components/table/utils/normalizeColumnOrder';

const columns = [
  { accessorKey: 'name' },
  { accessorKey: 'device.ip' },
  { id: 'status' },
  { id: 'edit', meta: { lockPosition: 'end' as const } },
];

describe('normalizeColumnOrder', () => {
  it('returns definition order when nothing is ordered yet', () => {
    expect(normalizeColumnOrder([], columns)).toEqual([
      'name',
      'device_ip',
      'status',
      'edit',
    ]);
  });

  it('keeps locked columns last even when the order moves them', () => {
    expect(normalizeColumnOrder(['edit', 'status', 'name'], columns)).toEqual([
      'status',
      'name',
      'device_ip',
      'edit',
    ]);
  });

  it('drops unknown and duplicate ids from a stale order', () => {
    expect(normalizeColumnOrder(['removed', 'status', 'status'], columns)).toEqual([
      'status',
      'name',
      'device_ip',
      'edit',
    ]);
  });

  it('resolves leaf ids inside column groups', () => {
    const grouped = [{ id: 'group', columns: [{ accessorKey: 'a' }, { header: 'B' }] }];
    expect(normalizeColumnOrder(['B'], grouped)).toEqual(['B', 'a']);
  });
});
