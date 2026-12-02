import { isPresent } from '../../../defguard-ui/utils/isPresent';

export const matchesSearch = (
  query: string,
  ...fields: Array<string | null | undefined>
): boolean =>
  fields.some((field) => isPresent(field) && field.toLowerCase().includes(query));
