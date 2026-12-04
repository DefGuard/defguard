import { describe, expect, it } from 'vitest';
import {
  isValidAddressList,
  isValidPortList,
  normalizeTextFilters,
} from '../src/pages/ConnectionMonitoringPage/modals/ConnectionFiltersModal/helpers';

describe('connection text filters', () => {
  it('accepts addresses, networks and ranges in ACL syntax', () => {
    expect(isValidAddressList('10.0.0.1')).toBe(true);
    expect(isValidAddressList('10.0.0.0/24, 10.1.1.1-10.1.1.20')).toBe(true);
    expect(isValidAddressList('2001:db8::/32')).toBe(true);
    expect(isValidAddressList('nonsense')).toBe(false);
    expect(isValidAddressList('10.0.0.9-10.0.0.1')).toBe(false);
    expect(isValidAddressList('fe80::1%eth0')).toBe(false);
    expect(isValidAddressList('fe80::1%eth0-fe80::9')).toBe(false);
  });

  it('accepts ports and port ranges in ACL syntax', () => {
    expect(isValidPortList('443')).toBe(true);
    expect(isValidPortList('22, 443, 8000-9000')).toBe(true);
    expect(isValidPortList('99999')).toBe(false);
    expect(isValidPortList('9000-8000')).toBe(false);
  });

  it('trims text filters and drops empty ones', () => {
    expect(
      normalizeTextFilters(
        { status: ['blocked'], source: ['  10.0.0.0/8 '], port: ['   '] },
        ['source', 'port', 'destination'],
      ),
    ).toEqual({ status: ['blocked'], source: ['10.0.0.0/8'] });
  });
});
