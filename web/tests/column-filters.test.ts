import { describe, expect, it } from 'vitest';
import { mapColumnFiltersToApiParams } from '../src/shared/utils/columnFilters';
import { mapApiParamsToColumnFilters } from '../src/shared/utils/mapApiParamsToColumnFilters';

describe('mapApiParamsToColumnFilters', () => {
  it('maps params to column filters and drops empty selections', () => {
    expect(
      mapApiParamsToColumnFilters({ status: ['blocked'], protocol: [6, 17], rule: [] }),
    ).toEqual([
      { id: 'status', value: ['blocked'] },
      { id: 'protocol', value: [6, 17] },
    ]);
  });

  it('round-trips with mapColumnFiltersToApiParams', () => {
    const params = { device: [1, 2], direction: ['inbound'] };
    expect(mapColumnFiltersToApiParams(mapApiParamsToColumnFilters(params))).toEqual(
      params,
    );
  });
});
