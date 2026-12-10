import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { TableColumnFiltersState, TableSortingState } from '../types';

export type StoredDateRange = {
  start: string;
  end: string;
};

export type TableSessionState = {
  search: string;
  sorting: TableSortingState;
  columnFilters: TableColumnFiltersState;
  dateRange: StoredDateRange | null;
};

type StoreValues = {
  tables: Record<string, TableSessionState>;
};

type StoreMethods = {
  save: (key: string, value: TableSessionState) => void;
  clear: () => void;
};

const defaults: StoreValues = {
  tables: {},
};

export const useTableSessionStore = create<StoreValues & StoreMethods>()(
  persist(
    (set) => ({
      ...defaults,
      save: (key, value) => {
        set((state) => ({ tables: { ...state.tables, [key]: value } }));
      },
      clear: () => {
        set(defaults);
      },
    }),
    {
      name: 'table-session',
      version: 1,
      storage: createJSONStorage(() => sessionStorage),
      partialize: (state) => ({ tables: state.tables }),
      migrate: () => defaults,
    },
  ),
);

export const getTableSessionKey = (id: string, scope?: string) =>
  scope === undefined ? id : `${id}:${scope}`;
