// The toggles in Settings → Client are shown as "allowed" when on, while the API
// stores the inverse (restriction) flags. These helpers convert between the two.

type PermissionApiFields = {
  admin_device_management: boolean;
  only_client_activation: boolean;
  disable_tunnels: boolean;
};

type PermissionFormFields = {
  users_can_manage_devices: boolean;
  users_can_view_wireguard_config: boolean;
  client_tunnels_enabled: boolean;
};

export const permissionsFromApi = (
  settings: PermissionApiFields,
): PermissionFormFields => ({
  users_can_manage_devices: !settings.admin_device_management,
  users_can_view_wireguard_config: !settings.only_client_activation,
  client_tunnels_enabled: !settings.disable_tunnels,
});

export const permissionsToApi = (form: PermissionFormFields): PermissionApiFields => ({
  admin_device_management: !form.users_can_manage_devices,
  only_client_activation: !form.users_can_view_wireguard_config,
  disable_tunnels: !form.client_tunnels_enabled,
});
