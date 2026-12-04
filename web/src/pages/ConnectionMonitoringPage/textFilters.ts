import type { ColumnFilterParams } from '../../shared/utils/columnFilters';
import { aclDestinationValidator, aclPortsValidator } from '../../shared/validators';

export const isValidAddressList = (value: string) =>
  aclDestinationValidator.safeParse([value]).success;

export const isValidPortList = (value: string) =>
  aclPortsValidator.safeParse(value).success;

export const textFieldValue = (params: ColumnFilterParams, id: string): string =>
  String(params[id]?.[0] ?? '');

/** Trims text filters and drops empty ones, so they don't reach the API. */
export const normalizeTextFilters = (
  params: ColumnFilterParams,
  textFieldIds: string[],
): ColumnFilterParams => {
  const result = { ...params };
  for (const id of textFieldIds) {
    const value = textFieldValue(params, id).trim();
    if (value.length > 0) {
      result[id] = [value];
    } else {
      delete result[id];
    }
  }
  return result;
};
