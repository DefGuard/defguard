import { describe, expect, it } from 'vitest';
import { filterBySearch } from '../src/shared/components/table/utils/filterBySearch';
import { matchesSearch } from '../src/shared/components/table/utils/matchesSearch';

type Row = { name: string; owner: string | null };

const rows: Row[] = [
  { name: 'Alpha', owner: 'admin' },
  { name: 'Beta', owner: null },
  { name: 'Gamma', owner: 'Alpha Team' },
];

const searchRow = (row: Row, query: string) => matchesSearch(query, row.name, row.owner);

describe('matchesSearch', () => {
  it('matches any field case-insensitively', () => {
    expect(matchesSearch('alp', 'ALPHA')).toBe(true);
    expect(matchesSearch('team', 'Gamma', 'Alpha Team')).toBe(true);
  });

  it('skips missing fields', () => {
    expect(matchesSearch('beta', null, undefined)).toBe(false);
    expect(matchesSearch('beta', null, 'Beta')).toBe(true);
  });
});

describe('filterBySearch', () => {
  it('returns the same array for an empty or blank query', () => {
    expect(filterBySearch(rows, '', searchRow)).toBe(rows);
    expect(filterBySearch(rows, '   ', searchRow)).toBe(rows);
  });

  it('passes a trimmed, lowercased query to the search function', () => {
    const queries: string[] = [];
    filterBySearch(rows, '  ALPHA ', (_, query) => {
      queries.push(query);
      return true;
    });
    expect(new Set(queries)).toEqual(new Set(['alpha']));
  });

  it('keeps only matching rows', () => {
    expect(filterBySearch(rows, 'alpha', searchRow).map(({ name }) => name)).toEqual([
      'Alpha',
      'Gamma',
    ]);
    expect(filterBySearch(rows, 'nothing', searchRow)).toEqual([]);
  });
});
