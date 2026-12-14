import { omit } from 'lodash-es';
import { Subject } from 'rxjs';
import { create } from 'zustand';
import { createJSONStorage, persist } from 'zustand/middleware';
import type { LoginMfaResponse, LoginResponse, User } from '../api/types';
import { useTableSessionStore } from '../components/table/store/useTableSessionStore';

type Store = Values & Methods;

type Values = {
  isAdmin: boolean;
  isAuthenticated: boolean;
  user?: User;
  mfaLogin?: LoginMfaResponse;
  consentData?: unknown;
  redirectAfterLogin?: '/add-location';
  forwardAuthRedirect?: string;
  authSubject: Subject<LoginResponse>;
};

type Methods = {
  setUser: (values?: User) => void;
  reset: () => void;
};

const defaults: Values = {
  isAdmin: false,
  isAuthenticated: false,
  user: undefined,
  mfaLogin: undefined,
  authSubject: new Subject(),
  consentData: undefined,
  redirectAfterLogin: undefined,
  forwardAuthRedirect: undefined,
};

export const useAuth = create<Store>()(
  persist(
    (set, get) => ({
      ...defaults,
      setUser: (user) => {
        // table filters and searches belong to the signed in user
        if (get().user?.username !== user?.username) {
          useTableSessionStore.getState().clear();
        }
        if (user) {
          set({
            isAdmin: user.is_admin,
            isAuthenticated: true,
            user: user,
            mfaLogin: undefined,
          });
        } else {
          set(defaults);
        }
      },
      reset: () => {
        useTableSessionStore.getState().clear();
        set(defaults);
      },
    }),
    {
      name: 'auth-store',
      version: 1,
      storage: createJSONStorage(() => sessionStorage),
      partialize: (state) => omit(state, ['setUser', 'reset', 'authSubject']),
    },
  ),
);
