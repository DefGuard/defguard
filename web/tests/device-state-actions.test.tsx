import { QueryClientProvider } from '@tanstack/react-query';
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
} from '@testing-library/react';
import type { PropsWithChildren } from 'react';
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { queryClient } from '../src/app/query';
import {
  createUserProfileStore,
  UserProfileContext,
} from '../src/pages/user-profile/UserProfilePage/hooks/useUserProfilePage';
import { ProfileDevicesTable } from '../src/pages/user-profile/UserProfilePage/tabs/ProfileDevicesTab/components/ProfileDevicesTable/ProfileDevicesTable';
import api from '../src/shared/api/api';
import {
  DeviceState,
  type DeviceStateValue,
  type User,
  type UserDevice,
} from '../src/shared/api/types';
import { openModalSubject } from '../src/shared/hooks/modalControls/modalsSubjects';
import { useAuth } from '../src/shared/hooks/useAuth';
import { useDeviceStateActions } from '../src/shared/hooks/useDeviceStateActions';

// the drawer resolves its portal and scroll lock targets at import time
vi.hoisted(() => {
  for (const id of ['root', 'modals-root']) {
    const element = document.createElement('div');
    element.id = id;
    document.body.appendChild(element);
  }
});

class ObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}

const layoutSizes = { clientWidth: 1000, clientHeight: 800 };

beforeAll(() => {
  vi.stubGlobal('ResizeObserver', ObserverStub);
  vi.stubGlobal('IntersectionObserver', ObserverStub);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  for (const [key, value] of Object.entries(layoutSizes)) {
    vi.spyOn(Element.prototype, key as keyof typeof layoutSizes, 'get').mockReturnValue(
      value,
    );
  }
});

afterEach(() => {
  cleanup();
  queryClient.clear();
});

afterAll(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const QueryWrapper = ({ children }: PropsWithChildren) => {
  return <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>;
};

const makeDevice = (id: number, state: DeviceStateValue): UserDevice => ({
  id,
  state,
  user_id: 1,
  name: `device-${id}`,
  wireguard_pubkey: `pubkey-${id}`,
  created: '2026-01-01T00:00:00',
  networks: [],
  biometry_enabled: false,
});

const enabled = makeDevice(1, DeviceState.Enabled);
const blocked = makeDevice(2, DeviceState.Blocked);

const getItems = (devices: UserDevice[]) => {
  const { result } = renderHook(() => useDeviceStateActions(), { wrapper: QueryWrapper });
  return result.current.getStateMenuItems({ devices, testIdPrefix: 'device' });
};

describe('useDeviceStateActions', () => {
  it('offers only the action that changes the state', () => {
    expect(getItems([enabled]).map(({ testId }) => testId)).toEqual(['device-block']);
    expect(getItems([blocked]).map(({ testId }) => testId)).toEqual(['device-enable']);
  });

  it('targets only matching devices of a mixed selection', async () => {
    const block = vi.spyOn(api.device, 'bulkBlockDevices').mockResolvedValue({} as never);
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
    const enable = vi.fn().mockResolvedValue({});
    vi.spyOn(api.device, 'bulkEnableDevices').mockImplementation(enable);
    const onModal = vi.fn();
    const subscription = openModalSubject.subscribe(onModal);

    const [enableItem, blockItem] = getItems([enabled, blocked]);
    act(() => enableItem.onClick?.());
    await waitFor(() => expect(invalidate).toHaveBeenCalledTimes(2));
    expect(enable.mock.calls[0][0]).toEqual([blocked.id]);
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['device'] });
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['user'] });

    act(() => blockItem.onClick?.());
    expect(block).not.toHaveBeenCalled();
    await onModal.mock.calls[0][0].data.actionPromise();
    expect(block).toHaveBeenCalledWith([enabled.id]);
    subscription.unsubscribe();
  });
});

describe('profile devices table', () => {
  const openMenu = (isAdmin: boolean, device: UserDevice) => {
    useAuth.setState({ isAdmin });
    queryClient.setQueryData(['settings_enterprise'], {
      data: { admin_device_management: false, only_client_activation: false },
    });
    const store = createUserProfileStore({
      apiTokens: [],
      authKeys: [],
      profile: {
        user: { username: 'alice', is_active: true } as User,
        devices: [device],
        security_keys: [],
      },
    });
    const { container } = render(
      <QueryWrapper>
        <UserProfileContext value={store}>
          <ProfileDevicesTable />
        </UserProfileContext>
      </QueryWrapper>,
    );
    const button = container.querySelector('.edit-cell button, .edit-cell .icon-button');
    act(() => {
      fireEvent.click(button as Element);
    });
    expect(screen.getByText('Delete')).toBeInTheDocument();
  };

  it('shows the matching action to an admin', () => {
    openMenu(true, blocked);
    expect(screen.getByTestId('device-enable')).toBeInTheDocument();
    expect(screen.queryByTestId('device-block')).not.toBeInTheDocument();
  });

  it.each([enabled, blocked])(
    'hides both actions from a regular user ($state)',
    (device) => {
      openMenu(false, device);
      expect(screen.queryByTestId('device-enable')).not.toBeInTheDocument();
      expect(screen.queryByTestId('device-block')).not.toBeInTheDocument();
    },
  );
});
