import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, render } from '@testing-library/react';
import { type ComponentType, createElement } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Route } from '../src/routes/auth';
import api from '../src/shared/api/api';
import type { User } from '../src/shared/api/types';
import { useAuth } from '../src/shared/hooks/useAuth';
import { getLicenseInfoQueryOptions } from '../src/shared/query';

const navigate = vi.hoisted(() => vi.fn());

vi.mock('@tanstack/react-router', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@tanstack/react-router')>()),
  useNavigate: () => navigate,
  Outlet: () => null,
}));

afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  vi.restoreAllMocks();
  useAuth.getState().reset();
});

describe('switching users', () => {
  it('discards the previous user license error when login succeeds', async () => {
    vi.useFakeTimers();
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const forbidden = new Error('Request failed with status code 403');
    vi.spyOn(api, 'getSessionInfo').mockResolvedValue({
      data: {
        authorized: true,
        is_admin: true,
        active_wizard: null,
        username: 'admin',
        cookie_domain: 'example.com',
      },
    } as Awaited<ReturnType<typeof api.getSessionInfo>>);

    await expect(
      queryClient.fetchQuery({
        ...getLicenseInfoQueryOptions,
        queryFn: async () => {
          throw forbidden;
        },
      }),
    ).rejects.toThrow(forbidden);
    expect(queryClient.getQueryState(getLicenseInfoQueryOptions.queryKey)?.status).toBe(
      'error',
    );

    render(
      <QueryClientProvider client={queryClient}>
        {createElement(Route.options.component as ComponentType)}
      </QueryClientProvider>,
    );

    await act(async () => {
      useAuth.getState().authSubject.next({
        user: { username: 'admin', is_admin: true } as User,
      });
    });

    expect(
      queryClient.getQueryState(getLicenseInfoQueryOptions.queryKey),
    ).toBeUndefined();
    queryClient.clear();
  });

  it.each([
    ['login', { user: { username: 'admin', is_admin: true } as User }],
    [
      'the MFA step',
      { user: { username: 'admin', is_admin: true } as User, url: undefined },
    ],
  ])('redirects to the forward auth url after %s', async (_name, response) => {
    const replace = vi.fn();
    vi.stubGlobal('location', { ...window.location, replace });
    vi.spyOn(api, 'getSessionInfo').mockResolvedValue({
      data: {
        authorized: true,
        is_admin: true,
        active_wizard: null,
        username: 'admin',
        cookie_domain: 'example.com',
      },
    } as Awaited<ReturnType<typeof api.getSessionInfo>>);
    const queryClient = new QueryClient();
    useAuth.setState({ forwardAuthRedirect: 'https://whoami.example.com/path' });

    render(
      <QueryClientProvider client={queryClient}>
        {createElement(Route.options.component as ComponentType)}
      </QueryClientProvider>,
    );

    await act(async () => {
      useAuth.getState().authSubject.next(response);
    });

    expect(replace).toHaveBeenCalledWith('https://whoami.example.com/path');
    expect(useAuth.getState().forwardAuthRedirect).toBeUndefined();
    vi.unstubAllGlobals();
    queryClient.clear();
  });

  it('waits for the user response before redirecting after the MFA step', async () => {
    const replace = vi.fn();
    vi.stubGlobal('location', { ...window.location, replace });
    vi.spyOn(api, 'getSessionInfo').mockResolvedValue({
      data: {
        authorized: true,
        is_admin: true,
        active_wizard: null,
        username: 'admin',
        cookie_domain: 'example.com',
      },
    } as Awaited<ReturnType<typeof api.getSessionInfo>>);
    const queryClient = new QueryClient();
    useAuth.setState({ forwardAuthRedirect: 'https://whoami.example.com/path' });

    render(
      <QueryClientProvider client={queryClient}>
        {createElement(Route.options.component as ComponentType)}
      </QueryClientProvider>,
    );

    await act(async () => {
      useAuth.getState().authSubject.next({
        mfa_method: 'OneTimePassword',
        totp_available: true,
        webauthn_available: false,
        email_available: false,
      });
    });
    expect(replace).not.toHaveBeenCalled();
    expect(navigate).toHaveBeenCalledWith({ to: '/auth/mfa/totp', replace: true });

    await act(async () => {
      useAuth.getState().authSubject.next({
        user: { username: 'admin', is_admin: true } as User,
      });
    });

    expect(replace).toHaveBeenCalledWith('https://whoami.example.com/path');
    expect(useAuth.getState().forwardAuthRedirect).toBeUndefined();
    queryClient.clear();
  });

  it('clears an unsafe forward auth url and uses normal post-login navigation', async () => {
    vi.useFakeTimers();
    const replace = vi.fn();
    vi.stubGlobal('location', { ...window.location, replace });
    vi.spyOn(api, 'getSessionInfo').mockResolvedValue({
      data: {
        authorized: true,
        is_admin: true,
        active_wizard: null,
        username: 'admin',
        cookie_domain: 'example.com',
      },
    } as Awaited<ReturnType<typeof api.getSessionInfo>>);
    const queryClient = new QueryClient();
    useAuth.setState({ forwardAuthRedirect: 'https://evil.example.net/path' });

    render(
      <QueryClientProvider client={queryClient}>
        {createElement(Route.options.component as ComponentType)}
      </QueryClientProvider>,
    );

    await act(async () => {
      useAuth.getState().authSubject.next({
        user: { username: 'admin', is_admin: true } as User,
      });
    });
    expect(replace).not.toHaveBeenCalled();
    expect(useAuth.getState().forwardAuthRedirect).toBeUndefined();

    await act(async () => {
      await vi.runAllTimersAsync();
    });
    expect(navigate).toHaveBeenCalledWith({ to: '/vpn-overview' });
    queryClient.clear();
  });
});
