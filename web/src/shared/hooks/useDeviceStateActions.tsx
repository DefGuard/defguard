import { useMutation } from '@tanstack/react-query';
import { useCallback } from 'react';
import { m } from '../../paraglide/messages';
import api from '../api/api';
import { type DeviceOverview, DeviceState } from '../api/types';
import type { MenuItemProps } from '../defguard-ui/components/Menu/types';
import { Snackbar } from '../defguard-ui/providers/snackbar/snackbar';
import { openModal } from './modalControls/modalsSubjects';
import { ModalName } from './modalControls/modalTypes';

type DeviceStateActionsTarget = {
  devices: Pick<DeviceOverview, 'id' | 'name' | 'state'>[];
  testIdPrefix: string;
  onSuccess?: () => void;
};

const invalidateKeys = [['device'], ['user']];

export const useDeviceStateActions = () => {
  const { mutate: enableDevices } = useMutation({
    mutationFn: api.device.bulkEnableDevices,
    meta: { invalidate: invalidateKeys },
    onError: () => Snackbar.error(m.devices_enable_error()),
  });

  const getStateMenuItems = useCallback(
    ({ devices, testIdPrefix, onSuccess }: DeviceStateActionsTarget): MenuItemProps[] => {
      const toBlock = devices.filter((device) => device.state !== DeviceState.Blocked);
      const toEnable = devices.filter((device) => device.state === DeviceState.Blocked);

      const handleEnable = () => {
        enableDevices(
          toEnable.map(({ id }) => id),
          {
            onSuccess: () => {
              onSuccess?.();
              Snackbar.default(m.devices_enable_success());
            },
          },
        );
      };

      const handleBlock = () => {
        const single = toBlock.length === 1;
        openModal(ModalName.ConfirmAction, {
          title: single
            ? m.devices_modal_block_single_title()
            : m.devices_modal_block_title(),
          contentMd: single
            ? m.devices_modal_block_single_content({ name: toBlock[0].name })
            : m.devices_modal_block_content({ count: toBlock.length }),
          actionPromise: () => api.device.bulkBlockDevices(toBlock.map(({ id }) => id)),
          invalidateKeys,
          submitProps: { text: m.devices_action_block(), variant: 'critical' },
          onSuccess: () => {
            onSuccess?.();
            Snackbar.default(m.devices_block_success());
          },
          onError: () => Snackbar.error(m.devices_block_error()),
        });
      };

      const items: MenuItemProps[] = [];
      if (toEnable.length > 0) {
        items.push({
          text: m.devices_action_enable(),
          icon: 'check',
          testId: `${testIdPrefix}-enable`,
          onClick: handleEnable,
        });
      }
      if (toBlock.length > 0) {
        items.push({
          text: m.devices_action_block(),
          icon: 'cancel',
          testId: `${testIdPrefix}-block`,
          onClick: handleBlock,
        });
      }
      return items;
    },
    [enableDevices],
  );

  return { getStateMenuItems };
};
