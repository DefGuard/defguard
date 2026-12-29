import { describe, expect, it } from 'vitest';
import { z } from 'zod';
import { m } from '../src/paraglide/messages';
import { refineClientMtu } from '../src/shared/components/LocationMtuSettings/ClientMtuFields';
import { MAX_MTU } from '../src/shared/constants';
import { getMinMtu, validateMtu } from '../src/shared/utils/mtu';

describe('getMinMtu', () => {
  it.each([
    ['10.0.0.1/24', 576],
    ['10.0.0.1/24, 10.1.0.1/24', 576],
    ['fc00::1/112', 1280],
    ['10.0.0.1/24,fc00::1/112', 1280],
  ])('%s -> %i', (addresses, expected) => {
    expect(getMinMtu(addresses)).toBe(expected);
  });
});

describe('validateMtu', () => {
  it.each([576, 1280])('should enforce the minimum of %i', (min) => {
    expect(validateMtu(min - 1, min)).toBe(m.form_error_min({ value: min }));
    expect(validateMtu(min, min)).toBeUndefined();
  });

  it('should reject missing and too large values', () => {
    expect(validateMtu(null, 576)).toBe(m.form_error_required());
    expect(validateMtu(MAX_MTU + 1, 576)).toBe(m.form_error_invalid());
  });
});

describe('refineClientMtu', () => {
  const accepts = (client_mtu_enabled: boolean, client_mtu: number | null) =>
    z
      .object({ client_mtu_enabled: z.boolean(), client_mtu: z.number().nullable() })
      .superRefine((value, context) => refineClientMtu(value, 1280, context))
      .safeParse({ client_mtu_enabled, client_mtu }).success;

  it('should check only a custom client MTU', () => {
    expect(accepts(true, 1279)).toBe(false);
    expect(accepts(false, 1279)).toBe(true);
  });
});
