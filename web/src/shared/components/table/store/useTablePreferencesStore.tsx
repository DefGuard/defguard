import { omit } from 'lodash-es';
import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import { isPresent } from '../../../defguard-ui/utils/isPresent';
import { type TableIdValue, tablePreferencesRevision } from '../tableIds';
import type { TableColumnOrderState, TableColumnVisibilityState } from '../types';
import type { TableColumnSizingPreferences } from '../utils/tablePreferences';

export type TablePreferences = {
  revision: number;
  order?: TableColumnOrderState;
  visibility?: TableColumnVisibilityState;
  sizing?: TableColumnSizingPreferences;
};

type TablePreferencesPatch = Partial<Omit<TablePreferences, 'revision'>>;

type StoreValues = {
  tables: Partial<Record<TableIdValue, TablePreferences>>;
};

type StoreMethods = {
  update: (id: TableIdValue, patch: TablePreferencesPatch) => void;
  reset: (id: TableIdValue) => void;
};

const defaults: StoreValues = {
  tables: {},
};

const isCurrent = (id: TableIdValue, entry: TablePreferences | undefined) =>
  isPresent(entry) && entry.revision === tablePreferencesRevision[id];

const hasPreferences = ({ order, visibility, sizing }: TablePreferences) =>
  isPresent(order) || isPresent(visibility) || isPresent(sizing);

export const useTablePreferencesStore = create<StoreValues & StoreMethods>()(
  persist(
    (set) => ({
      ...defaults,
      update: (id, patch) => {
        set((state) => {
          const current = state.tables[id];
          const base: TablePreferences = isCurrent(id, current)
            ? (current as TablePreferences)
            : { revision: tablePreferencesRevision[id] };
          const next: TablePreferences = { ...base, ...patch };
          for (const key of Object.keys(patch) as Array<keyof TablePreferencesPatch>) {
            if (!isPresent(next[key])) delete next[key];
          }
          if (!hasPreferences(next)) {
            return { tables: omit(state.tables, id) };
          }
          return { tables: { ...state.tables, [id]: next } };
        });
      },
      reset: (id) => {
        set((state) => ({ tables: omit(state.tables, id) }));
      },
    }),
    {
      name: 'table-preferences',
      // bumping drops every stored table layout
      version: 1,
      storage: createJSONStorage(() => localStorage),
      partialize: (state) => ({ tables: state.tables }),
      migrate: () => defaults,
    },
  ),
);

export const selectTablePreferences =
  (id: TableIdValue) =>
  (state: StoreValues): TablePreferences | undefined => {
    const entry = state.tables[id];
    return isCurrent(id, entry) ? entry : undefined;
  };
