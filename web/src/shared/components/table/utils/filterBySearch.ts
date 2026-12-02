export type TableSearchFn<TData> = (row: TData, query: string) => boolean;

export const filterBySearch = <TData>(
  data: TData[],
  search: string,
  searchFn: TableSearchFn<TData>,
): TData[] => {
  const query = search.trim().toLowerCase();
  if (query.length === 0) return data;
  return data.filter((row) => searchFn(row, query));
};
