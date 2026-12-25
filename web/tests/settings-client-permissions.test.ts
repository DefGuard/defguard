import { describe, expect, it } from 'vitest';
import {
  permissionsFromApi,
  permissionsToApi,
} from '../src/pages/settings/SettingsClientPage/permissions';

describe('settings client permissions mapping', () => {
  it('shows restrictions off as toggles on (allowed)', () => {
    expect(
      permissionsFromApi({
        admin_device_management: false,
        only_client_activation: false,
        disable_tunnels: false,
      }),
    ).toEqual({
      users_can_manage_devices: true,
      users_can_view_wireguard_config: true,
      client_tunnels_enabled: true,
    });
  });

  it('shows restrictions on as toggles off', () => {
    expect(
      permissionsFromApi({
        admin_device_management: true,
        only_client_activation: true,
        disable_tunnels: true,
      }),
    ).toEqual({
      users_can_manage_devices: false,
      users_can_view_wireguard_config: false,
      client_tunnels_enabled: false,
    });
  });

  it('maps each toggle to its own API field', () => {
    expect(
      permissionsToApi({
        users_can_manage_devices: false,
        users_can_view_wireguard_config: true,
        client_tunnels_enabled: true,
      }),
    ).toEqual({
      admin_device_management: true,
      only_client_activation: false,
      disable_tunnels: false,
    });
  });

  it('round-trips', () => {
    const api = {
      admin_device_management: true,
      only_client_activation: false,
      disable_tunnels: true,
    };
    expect(permissionsToApi(permissionsFromApi(api))).toEqual(api);
  });
});
