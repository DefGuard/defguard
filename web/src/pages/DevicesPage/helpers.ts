import { m } from '../../paraglide/messages';
import type { DeviceOverview } from '../../shared/api/types';
import type { PolicyOsVariant } from '../../shared/components/SystemSelector/types';
import type { IconKindValue } from '../../shared/defguard-ui/components/Icon';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { policyOsVariantToText } from '../../shared/utils/policyPostures';
import { mobileOsTypes } from './consts';

export const isMobileOs = (osType: PolicyOsVariant) => mobileOsTypes.includes(osType);

export const platformIcon = (osType: PolicyOsVariant): IconKindValue =>
  isMobileOs(osType) ? 'mobile' : 'system-theme';

export const platformText = (osType: PolicyOsVariant) =>
  isMobileOs(osType) ? m.devices_platform_mobile() : m.devices_platform_desktop();

export const systemText = (
  osType: PolicyOsVariant,
  {
    os_version: osVersion,
    os_edition: osEdition,
  }: Pick<DeviceOverview, 'os_version' | 'os_edition'>,
) => {
  if (isPresent(osEdition)) {
    return osVersion ? `${osEdition} (${osVersion})` : osEdition;
  }
  return [policyOsVariantToText(osType), osVersion].filter(Boolean).join(' ');
};
