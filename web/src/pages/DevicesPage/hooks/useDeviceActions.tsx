import { useMutation } from '@tanstack/react-query';
import { useCallback } from 'react';
import { m } from '../../../paraglide/messages';
import api from '../../../shared/api/api';
import {
  type DeviceOverview,
  DeviceState,
  DeviceVerification,
} from '../../../shared/api/types';
import type {
  MenuItemProps,
  MenuItemsGroup,
} from '../../../shared/defguard-ui/components/Menu/types';
import { Snackbar } from '../../../shared/defguard-ui/providers/snackbar/snackbar';
import { openModal } from '../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../shared/hooks/modalControls/modalTypes';
import { useDeviceStateActions } from '../../../shared/hooks/useDeviceStateActions';
import {
  type UserDeviceContext,
  userDeviceActions,
} from '../../../shared/utils/userDeviceActions';
import { useEnterpriseTier } from './useEnterpriseTier';

type DeviceActionsTarget = {
  devices: DeviceOverview[];
  testIdPrefix: string;
  onSuccess?: () => void;
};

export const useDeviceActions = () => {
  const isEnterprise = useEnterpriseTier();
  const { getStateMenuItems } = useDeviceStateActions();

  const { mutate: verifyDevices } = useMutation({
    mutationFn: api.device.bulkVerifyDevices,
    meta: { invalidate: ['device'] },
    onError: () => Snackbar.error(m.devices_verify_error()),
  });

  const { mutate: revokeVerification } = useMutation({
    mutationFn: api.device.bulkRevokeDeviceVerification,
    meta: { invalidate: ['device'] },
    onError: () => Snackbar.error(m.devices_revoke_verification_error()),
  });

  const getMenuItems = useCallback(
    ({ devices, testIdPrefix, onSuccess }: DeviceActionsTarget): MenuItemsGroup[] => {
      const verifyIds = devices
        .filter((device) => device.verification !== DeviceVerification.Verified)
        .map(({ id }) => id);
      const revokeIds = devices
        .filter((device) => device.verification === DeviceVerification.Verified)
        .map(({ id }) => id);
      const showRevoke = revokeIds.length > 0 && verifyIds.length === 0;
      const deleteIds = devices.map(({ id }) => id);

      const withSuccess = (message: string) => ({
        onSuccess: () => {
          onSuccess?.();
          Snackbar.default(message);
        },
      });

      const handleVerify = () => {
        verifyDevices(verifyIds, withSuccess(m.devices_verify_success()));
      };

      const handleRevoke = () => {
        revokeVerification(
          revokeIds,
          withSuccess(m.devices_revoke_verification_success()),
        );
      };

      const handleDelete = () => {
        const single = devices.length === 1;
        openModal(ModalName.ConfirmAction, {
          title: single
            ? m.devices_modal_delete_single_title()
            : m.devices_modal_delete_title(),
          contentMd: single
            ? m.devices_modal_delete_single_content({ name: devices[0].name })
            : m.devices_modal_delete_content({ count: deleteIds.length }),
          actionPromise: () => api.device.bulkDeleteDevices(deleteIds),
          invalidateKeys: [['device']],
          submitProps: { text: m.controls_delete(), variant: 'critical' },
          onSuccess: () => {
            onSuccess?.();
            Snackbar.default(m.devices_delete_success());
          },
          onError: () => Snackbar.error(m.devices_delete_error()),
        });
      };

      const verificationItems: MenuItemProps[] = [];
      if (isEnterprise && showRevoke) {
        verificationItems.push({
          text: m.devices_action_revoke_verification(),
          icon: 'close',
          testId: `${testIdPrefix}-revoke-verification`,
          onClick: handleRevoke,
        });
      } else if (isEnterprise && verifyIds.length > 0) {
        const [single] = devices;
        if (devices.length === 1 && single.state !== DeviceState.Blocked) {
          verificationItems.push({
            text: m.devices_action_verification(),
            icon: 'device-attestation',
            testId: `${testIdPrefix}-verification`,
            onClick: () => openModal(ModalName.DeviceVerification, { device: single }),
          });
        }
        verificationItems.push({
          text: m.devices_action_verify(),
          icon: 'device-attestation',
          testId: `${testIdPrefix}-verify`,
          onClick: handleVerify,
        });
      }

      const stateItems = getStateMenuItems({ devices, testIdPrefix, onSuccess });

      const deleteItems: MenuItemProps[] =
        deleteIds.length > 0
          ? [
              {
                text: m.controls_delete(),
                icon: 'delete',
                variant: 'danger',
                testId: `${testIdPrefix}-delete`,
                onClick: handleDelete,
              },
            ]
          : [];

      const groups: MenuItemsGroup[] = [
        { items: [...verificationItems, ...stateItems] },
        { items: deleteItems },
      ];
      return groups.filter((group) => group.items.length > 0);
    },
    [verifyDevices, revokeVerification, getStateMenuItems, isEnterprise],
  );

  const getRowMenuItems = useCallback(
    (device: DeviceOverview): MenuItemsGroup[] => {
      const actionGroups = getMenuItems({ devices: [device], testIdPrefix: 'device' });
      const { username } = device;

      const withContext = (action: (context: UserDeviceContext) => void) => async () => {
        const context = await userDeviceActions.fetchContext(username, device.id);
        if (context) action(context);
      };

      const items: MenuItemProps[] = [
        {
          text: m.controls_edit(),
          icon: 'edit',
          testId: 'device-edit-device',
          onClick: withContext((context) =>
            userDeviceActions.openEdit(username, context),
          ),
        },
        {
          text: m.profile_devices_menu_ip_settings(),
          icon: 'gateway',
          testId: 'assign-device-ip',
          onClick: withContext(({ device }) =>
            userDeviceActions.openIpSettings(username, device),
          ),
        },
      ];
      if (device.config_available) {
        items.push({
          text: m.profile_devices_menu_show_config(),
          icon: 'config',
          testId: 'device-show-config',
          onClick: withContext(({ device }) => userDeviceActions.openConfig(device)),
        });
      }

      return [{ items }, ...actionGroups];
    },
    [getMenuItems],
  );

  return { getMenuItems, getRowMenuItems };
};
