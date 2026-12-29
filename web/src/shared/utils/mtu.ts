import { m } from '../../paraglide/messages';
import type { GroupClientMtu } from '../api/types';
import { MAX_MTU, MIN_MTU_IPV4, MIN_MTU_IPV6 } from '../constants';

/** IPv6 minimum applies if any address is IPv6. */
export const getMinMtu = (addresses: string): number =>
  addresses.includes(':') ? MIN_MTU_IPV6 : MIN_MTU_IPV4;

export const validateMtu = (value: number | null, minMtu: number): string | undefined => {
  if (value === null) return m.form_error_required();
  if (value < minMtu) return m.form_error_min({ value: minMtu });
  if (value > MAX_MTU) return m.form_error_invalid();
};

export const hasTooSmallMtu = (overrides: GroupClientMtu[], minMtu: number): boolean =>
  overrides.some((override) => override.client_mtu < minMtu);
