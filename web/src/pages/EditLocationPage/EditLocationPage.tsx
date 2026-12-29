import './style.scss';

import { useMutation, useQuery, useSuspenseQuery } from '@tanstack/react-query';
import { Link, useNavigate, useParams } from '@tanstack/react-router';
import type { AxiosError } from 'axios';
import { cloneDeep, isEqual, omit } from 'lodash-es';
import { useMemo, useState } from 'react';
import z from 'zod';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import {
  type ApiError,
  type EditNetworkLocation,
  type GroupClientMtu,
  LicenseFeature,
  type LocationMfaFlowResponse,
  LocationServiceMode,
  type MfaFlowAssignment,
  type NetworkLocation,
} from '../../shared/api/types';
import { EditPage } from '../../shared/components/EditPage/EditPage';
import { EditPageControls } from '../../shared/components/EditPageControls/EditPageControls';
import { EditPageFormSection } from '../../shared/components/EditPageFormSection/EditPageFormSection';
import {
  ClientMtuFields,
  clientMtuFieldNames,
  refineClientMtu,
} from '../../shared/components/LocationMtuSettings/ClientMtuFields';
import { LocationGroupMtuSection } from '../../shared/components/LocationMtuSettings/LocationGroupMtuSection';
import { useSelectionModal } from '../../shared/components/modals/SelectionModal/useSelectionModal';
import { renderPostureCheckSelectionItem } from '../../shared/components/PostureCheckSelectionItem/PostureCheckSelectionItem';
import type {
  SelectionOption,
  SelectionSectionCustomRender,
} from '../../shared/components/SelectionSection/type';
import { SelectMultiple } from '../../shared/components/SelectMultiple/SelectMultiple';
import { externalLink } from '../../shared/constants';
import { Button } from '../../shared/defguard-ui/components/Button/Button';
import { FieldError } from '../../shared/defguard-ui/components/FieldError/FieldError';
import { Helper } from '../../shared/defguard-ui/components/Helper/Helper';
import { IconKind } from '../../shared/defguard-ui/components/Icon';
import { InfoBanner } from '../../shared/defguard-ui/components/InfoBanner/InfoBanner';
import { SizedBox } from '../../shared/defguard-ui/components/SizedBox/SizedBox';
import { Toggle } from '../../shared/defguard-ui/components/Toggle/Toggle';
import { Snackbar } from '../../shared/defguard-ui/providers/snackbar/snackbar';
import { ThemeSpacing } from '../../shared/defguard-ui/types';
import { isPresent } from '../../shared/defguard-ui/utils/isPresent';
import { useAppForm } from '../../shared/form';
import { formChangeLogic } from '../../shared/formLogic';
import { openModal } from '../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../shared/hooks/modalControls/modalTypes';
import {
  getGroupsInfoQueryOptions,
  getLicenseInfoQueryOptions,
  getLocationMfaFlowsQueryOptions,
  getLocationQueryOptions,
  getMfaFlowsQueryOptions,
} from '../../shared/query';
import {
  canUseBusinessFeature,
  canUseEnterpriseFeature,
} from '../../shared/utils/license';
import { getMinMtu, hasTooSmallMtu, validateMtu } from '../../shared/utils/mtu';
import { confirmLocationPostureChange } from '../../shared/utils/postureWarning';
import { Validate } from '../../shared/validate';
import postureCheckShield from './assets/posture_check_shield.png';
import { ConnectionLogDescription } from './components/ConnectionLogDescription/ConnectionLogDescription';
import { knownFlowAssignments } from './components/LocationMfaSection/assignments';
import { LocationMfaSection } from './components/LocationMfaSection/LocationMfaSection';
import { getPostureChecksSectionState } from './postureChecksSection';

export const EditLocationPage = () => {
  const { locationId: paramsId } = useParams({
    from: '/_authorized/_default/locations/$locationId/edit',
  });
  const { data: location } = useSuspenseQuery(getLocationQueryOptions(Number(paramsId)));
  const { data: mfaFlows } = useSuspenseQuery(
    getLocationMfaFlowsQueryOptions(location.id),
  );

  return (
    <EditPage
      id="edit-location-page"
      pageTitle={m.cmp_nav_item_locations()}
      headerProps={{
        title: m.location_edit_title({ name: location.name }),
      }}
    >
      <EditLocationForm location={location} mfaFlows={mfaFlows} />
    </EditPage>
  );
};

const LocationFirewall = {
  Disabled: 'disabled',
  Allow: 'allow',
  Deny: 'deny',
} as const;

type LocationFirewallValue = 'disabled' | 'allow' | 'deny';

const getSelectedGroupsCounterText = (count: number) => {
  if (count === 1) {
    return m.location_access_selected_group_count_one({ count });
  }

  return m.location_access_selected_group_count_other({ count });
};

const locationToFirewall = (location: NetworkLocation): LocationFirewallValue => {
  if (!location.acl_enabled) return 'disabled';
  if (location.acl_default_allow) return 'allow';
  return 'deny';
};

const formSchema = z
  .object({
    name: z.string(m.form_error_required()).min(1, m.form_error_required()),
    address: z
      .string(m.form_error_required())
      .trim()
      .min(1, m.form_error_required())
      .superRefine((val, ctx) => {
        if (!Validate.any(val, [Validate.CIDRv4, Validate.CIDRv6], true)) {
          ctx.addIssue({ code: 'custom', message: m.form_error_invalid() });
          return;
        }
        const addresses = val.split(',').map((a) => a.trim());
        if (addresses.some((a) => Validate.isNetworkAddress(a))) {
          ctx.addIssue({ code: 'custom', message: m.form_error_network_address() });
        } else if (addresses.some((a) => Validate.isBroadcastAddress(a))) {
          ctx.addIssue({ code: 'custom', message: m.form_error_broadcast_address() });
        }
      }),
    endpoint: z
      .string(m.form_error_required())
      .trim()
      .min(1, m.form_error_required())
      .refine((val) =>
        Validate.any(val, [
          Validate.IPv4,
          Validate.IPv6,
          Validate.Domain,
          Validate.Hostname,
        ]),
      ),
    port: z.number(m.form_error_required()).max(65535, m.form_error_port_max()),
    allowed_ips: z.array(z.string()).refine((val) => {
      return Validate.any(
        val.join(','),
        [
          Validate.IPv4,
          Validate.IPv6,
          (v) => Validate.CIDRv4(v, true),
          (v) => Validate.CIDRv6(v, true),
        ],
        true,
      );
    }, m.form_error_invalid()),
    dns: z
      .string()
      .trim()
      .nullable()
      .refine((val) => {
        if (!val) return true;
        return Validate.any(
          val,
          [Validate.IPv4, Validate.IPv6, Validate.Domain, Validate.Hostname],
          true,
        );
      }),
    peer_disconnect_threshold: z
      .number(m.form_error_required())
      .min(120, m.form_error_min({ value: 120 })),
    keepalive_interval: z
      .number(m.form_error_required())
      // Keepalive is mandatory to prevent idle service locations from disconnecting
      .min(1, m.form_error_keepalive_min())
      .max(65535, m.form_error_port_max()),
    mtu: z.number(m.form_error_required()),
    client_mtu_enabled: z.boolean(),
    client_mtu: z.number().nullable(),
    fwmark: z.number(m.form_error_required()).min(0).max(0xffffffff),
    allow_all_groups: z.boolean(),
    allowed_groups: z.array(
      z.string(m.form_error_required()).trim().min(1, m.form_error_required()),
    ),
    mfa_enabled: z.boolean(),
    service_location_mode: z.enum(LocationServiceMode),
    firewall: z.enum(LocationFirewall),
    allowed_ips_from_acl: z.boolean(),
    connection_monitoring: z.boolean(),
  })
  .superRefine((value, context) => {
    const minMtu = getMinMtu(value.address);
    const mtuError = validateMtu(value.mtu, minMtu);
    if (mtuError !== undefined) {
      context.addIssue({ code: 'custom', path: ['mtu'], message: mtuError });
    }
    refineClientMtu(value, minMtu, context);

    if (!value.allow_all_groups && value.allowed_groups.length === 0) {
      context.addIssue({
        code: 'custom',
        path: ['allowed_groups'],
        message: m.location_access_required_groups(),
      });
    }
  });

type FormFields = z.infer<typeof formSchema>;

type DisconnectRelevantField =
  | 'address'
  | 'port'
  | 'mtu'
  | 'fwmark'
  | 'mfa_enabled'
  | 'service_location_mode'
  | 'allow_all_groups'
  | 'allowed_groups';

type DisconnectRelevantLocationData = Pick<
  EditNetworkLocation,
  | 'address'
  | 'port'
  | 'mtu'
  | 'fwmark'
  | 'mfa_enabled'
  | 'service_location_mode'
  | 'allow_all_groups'
  | 'allowed_groups'
>;

// Normalizes comma-separated values so formatting-only edits do not trigger warnings.
const normalizeCommaSeparatedValues = (value: string) =>
  value
    .split(',')
    .map((item) => item.trim())
    .filter(Boolean)
    .sort();

// Normalizes group selections before comparing disconnect-related access changes.
const normalizeSelectedGroups = (groups: string[]) =>
  [...new Set(groups.map((group) => group.trim()).filter(Boolean))].sort();

const areEqualStringArrays = (left: string[], right: string[]) =>
  left.length === right.length && left.every((value, index) => value === right[index]);

// Sort group IDs because the server normalizes their order when comparing assignments.
const toMfaFlowAssignments = (flows: LocationMfaFlowResponse[]): MfaFlowAssignment[] =>
  flows.map((flow) => ({
    flow_id: flow.id,
    is_default: flow.is_default,
    group_ids: flow.groups.map((group) => group.id).sort((left, right) => left - right),
  }));

// Builds the submitted location payload used for both save and warning comparisons.
const buildLocationSubmissionData = (
  value: FormFields,
  location: NetworkLocation,
  postureChecks: number[],
  mfaFlows: MfaFlowAssignment[],
  groupClientMtus: GroupClientMtu[],
): EditNetworkLocation => {
  const normalizedValue = cloneDeep(value);

  if (normalizedValue.mfa_enabled) {
    normalizedValue.service_location_mode = LocationServiceMode.Disabled;
  }

  return {
    ...omit(normalizedValue, ['firewall', 'client_mtu_enabled']),
    client_mtu: normalizedValue.client_mtu_enabled ? normalizedValue.client_mtu : null,
    allowed_ips: normalizedValue.allowed_ips.join(','),
    acl_default_allow: normalizedValue.firewall === LocationFirewall.Allow,
    acl_enabled: normalizedValue.firewall !== LocationFirewall.Disabled,
    peer_disconnect_threshold:
      normalizedValue.peer_disconnect_threshold ??
      location.peer_disconnect_threshold ??
      300,
    posture_checks: postureChecks,
    mfa_flows: mfaFlows,
    // Hidden overrides are cleared on save.
    group_client_mtus: normalizedValue.client_mtu_enabled ? groupClientMtus : [],
  };
};

// Extracts only the location fields that can affect connected peers.
const getDisconnectRelevantLocationData = (
  value: EditNetworkLocation,
): DisconnectRelevantLocationData => ({
  address: value.address,
  port: value.port,
  mtu: value.mtu,
  fwmark: value.fwmark,
  mfa_enabled: value.mfa_enabled,
  service_location_mode: value.service_location_mode,
  allow_all_groups: value.allow_all_groups,
  allowed_groups: value.allow_all_groups ? [] : value.allowed_groups,
});

// Maps disconnect-relevant fields to the labels shown in the warning modal.
const getDisconnectRelevantFieldLabel = (field: DisconnectRelevantField): string => {
  switch (field) {
    case 'address':
      return m.add_location_internal_vpn_label_address();
    case 'port':
      return m.add_location_start_label_port();
    case 'mtu':
      return m.location_network_label_mtu();
    case 'fwmark':
      return m.location_network_label_fwmark();
    case 'mfa_enabled':
      return m.add_location_step_mfa_label();
    case 'service_location_mode':
      return m.location_edit_section_location_type();
    case 'allow_all_groups':
      return m.location_access_all_groups_have_access();
    case 'allowed_groups':
      return m.location_access_section_label();
  }
};

// Lists disconnect-relevant fields whose effective values changed on submit.
const getDisconnectRelevantChangedFields = (
  original: DisconnectRelevantLocationData,
  submitted: DisconnectRelevantLocationData,
): DisconnectRelevantField[] => {
  const changedFields: Set<DisconnectRelevantField> = new Set();

  if (
    !areEqualStringArrays(
      normalizeCommaSeparatedValues(original.address),
      normalizeCommaSeparatedValues(submitted.address),
    )
  ) {
    changedFields.add('address');
  }

  if (original.port !== submitted.port) {
    changedFields.add('port');
  }

  if (original.mtu !== submitted.mtu) {
    changedFields.add('mtu');
  }

  if (original.fwmark !== submitted.fwmark) {
    changedFields.add('fwmark');
  }

  if (original.mfa_enabled !== submitted.mfa_enabled) {
    changedFields.add('mfa_enabled');
  }

  if (original.service_location_mode !== submitted.service_location_mode) {
    changedFields.add('service_location_mode');
  }

  if (original.allow_all_groups !== submitted.allow_all_groups) {
    changedFields.add('allow_all_groups');
  }

  if (
    !submitted.allow_all_groups &&
    !areEqualStringArrays(
      normalizeSelectedGroups(original.allowed_groups),
      normalizeSelectedGroups(submitted.allowed_groups),
    )
  ) {
    changedFields.add('allowed_groups');
  }

  return Array.from(changedFields);
};

const EditLocationForm = ({
  location,
  mfaFlows,
}: {
  location: NetworkLocation;
  mfaFlows: LocationMfaFlowResponse[];
}) => {
  const navigate = useNavigate();

  const { data: licenseInfo } = useSuspenseQuery(getLicenseInfoQueryOptions);
  const canUseDevicePosture = canUseEnterpriseFeature(
    licenseInfo,
    LicenseFeature.DevicePosture,
  ).result;
  const canUseServiceLocations = canUseEnterpriseFeature(
    licenseInfo,
    LicenseFeature.ServiceLocations,
  ).result;
  const canUseAllowedIpsFromAcl = canUseEnterpriseFeature(
    licenseInfo,
    LicenseFeature.AclAllowedIps,
  ).result;
  const canUseGroupMtu = canUseEnterpriseFeature(
    licenseInfo,
    LicenseFeature.GroupMTUOverride,
  ).result;
  const canUseConnectionMonitoring = canUseEnterpriseFeature(licenseInfo).result;
  const canUseBusiness = canUseBusinessFeature(licenseInfo).result;
  // Group-scoped MFA assignments require an Enterprise license.
  const canUseMfaGroupOverrides = canUseEnterpriseFeature(licenseInfo).result;
  const { data: postureChecks = [] } = useQuery({
    queryKey: ['device-posture'],
    queryFn: api.devicePosture.getDevicePostures,
    enabled: canUseDevicePosture,
  });
  const serviceLocationLocked = !canUseServiceLocations;
  const [pendingPostureChecks, setPendingPostureChecks] = useState(
    location.posture_checks ?? [],
  );
  const postureChecksSectionState = useMemo(
    () =>
      getPostureChecksSectionState({
        assignedPostureChecksCount: pendingPostureChecks.length,
        canUseEnterprise: canUseDevicePosture,
        postureChecksCount: postureChecks.length,
      }),
    [canUseDevicePosture, pendingPostureChecks.length, postureChecks.length],
  );
  const firewallLocked = !canUseBusiness;
  const hasPendingPostureCheckChanges =
    pendingPostureChecks.length !== (location.posture_checks?.length ?? 0) ||
    pendingPostureChecks.some((id) => !location.posture_checks?.includes(id));

  const savedMfaFlows = useMemo(() => toMfaFlowAssignments(mfaFlows), [mfaFlows]);
  const [pendingMfaFlows, setPendingMfaFlows] =
    useState<MfaFlowAssignment[]>(savedMfaFlows);
  const [openMfaDefaultPicker, setOpenMfaDefaultPicker] = useState(false);
  const [mfaFlowError, setMfaFlowError] = useState<string>();
  const [pendingGroupMtus, setPendingGroupMtus] = useState<GroupClientMtu[]>(
    location.group_client_mtus,
  );
  const hasPendingGroupMtuChanges = !isEqual(
    pendingGroupMtus,
    location.group_client_mtus,
  );

  const postureCheckOptions = useMemo(
    () =>
      postureChecks.map(
        (postureCheck): SelectionOption<number> => ({
          id: postureCheck.id,
          label: postureCheck.name,
          meta: postureCheck,
        }),
      ),
    [postureChecks],
  );

  const serviceLocationLabelContent = useMemo(() => {
    if (!serviceLocationLocked) return undefined;
    return (
      <>
        <p>{m.license_enterprise_required()}</p>
        <a href={externalLink.defguard.pricing} target="_blank" rel="noreferrer">
          {m.license_upgrade_to_unlock()}
        </a>
      </>
    );
  }, [serviceLocationLocked]);

  const connectionMonitoringLabelContent = useMemo(() => {
    if (canUseConnectionMonitoring) return undefined;
    return (
      <>
        <p>{m.license_enterprise_required()}</p>
        <a href={externalLink.defguard.pricing} target="_blank" rel="noreferrer">
          {m.license_upgrade_to_unlock()}
        </a>
      </>
    );
  }, [canUseConnectionMonitoring]);

  const firewallLabelContent = useMemo(() => {
    if (!firewallLocked) return undefined;
    return (
      <>
        <p>{m.license_business_required()}</p>
        <a href={externalLink.defguard.pricing} target="_blank" rel="noreferrer">
          {m.license_upgrade_to_unlock()}
        </a>
      </>
    );
  }, [firewallLocked]);

  const postureChecksLabelContent = useMemo(() => {
    if (!postureChecksSectionState.locked) return undefined;
    return (
      <>
        <p>{m.license_enterprise_required()}</p>
        <a href={externalLink.defguard.pricing} target="_blank" rel="noreferrer">
          {m.license_upgrade_to_unlock()}
        </a>
      </>
    );
  }, [postureChecksSectionState.locked]);

  const { data: groupsOptions } = useQuery({
    queryFn: api.group.getGroups,
    queryKey: ['group'],
    select: (groups) =>
      groups.map(
        (group): SelectionOption<string> => ({
          id: group,
          label: group,
        }),
      ),
  });

  const { data: mfaFlowCatalog = [] } = useQuery(getMfaFlowsQueryOptions);
  const editedMfaFlows = useMemo(
    () => knownFlowAssignments(pendingMfaFlows, mfaFlowCatalog),
    [pendingMfaFlows, mfaFlowCatalog],
  );
  const hasPendingMfaFlowChanges = !isEqual(editedMfaFlows, savedMfaFlows);
  const { data: mfaGroupOptions = [] } = useQuery({
    ...getGroupsInfoQueryOptions,
    select: (response) =>
      response.data.map(
        (group): SelectionOption<number> => ({
          id: group.id,
          label: group.name,
        }),
      ),
  });

  const { mutateAsync: editLocation } = useMutation({
    mutationFn: api.location.editLocation,
    meta: {
      invalidate: [['network'], ['gateway'], ['location', location.id], ['mfa-flow']],
    },
    onSuccess: () => {
      navigate({
        to: '/locations',
        replace: true,
      });
    },
    onError: (error: AxiosError<ApiError>) => {
      const msg = error.response?.status === 400 ? error.response.data?.msg : undefined;
      Snackbar.error(msg ?? m.location_edit_failed());
    },
  });

  const handlePostureSelection = (values: (string | number)[]) => {
    setPendingPostureChecks(
      values.filter((value): value is number => typeof value === 'number'),
    );
  };

  const openPostureChecksSelection = () => {
    useSelectionModal.setState({
      isOpen: true,
      contentClassName: 'posture-check-assignment-modal',
      title: m.location_posture_checks_select(),
      enableDividers: true,
      itemGap: 12,
      options: postureCheckOptions,
      renderItem: renderPostureCheckSelectionItem as SelectionSectionCustomRender<
        string | number,
        unknown
      >,
      searchPlaceholder: m.controls_search(),
      selected: new Set(pendingPostureChecks),
      visibleItemsLimit: 4,
      onSubmit: handlePostureSelection,
    });
  };

  const defaultValues = useMemo(
    (): FormFields => ({
      name: location.name,
      address: location.address.join(','),
      allow_all_groups: location.allow_all_groups,
      allowed_groups: [...location.allowed_groups],
      allowed_ips: location.allowed_ips,
      dns: location.dns,
      endpoint: location.endpoint,
      keepalive_interval: location.keepalive_interval,
      mtu: location.mtu,
      client_mtu_enabled: isPresent(location.client_mtu),
      client_mtu: location.client_mtu,
      fwmark: location.fwmark,
      mfa_enabled: location.mfa_enabled,
      peer_disconnect_threshold: location.peer_disconnect_threshold ?? 300,
      port: location.port,
      service_location_mode: location.service_location_mode,
      firewall: locationToFirewall(location),
      allowed_ips_from_acl: location.allowed_ips_from_acl,
      connection_monitoring: location.connection_monitoring,
    }),
    [location],
  );

  // Reuses the same save request for direct submits and confirmed warning actions.
  const submitLocationChanges = async (value: FormFields) => {
    await editLocation({
      id: location.id,
      data: buildLocationSubmissionData(
        value,
        location,
        pendingPostureChecks,
        editedMfaFlows,
        pendingGroupMtus,
      ),
    });
  };

  const form = useAppForm({
    defaultValues,
    validationLogic: formChangeLogic,
    validators: {
      onSubmit: formSchema,
      onChange: formSchema,
    },
    onSubmit: async ({ value }) => {
      if (value.mfa_enabled && !editedMfaFlows.some((flow) => flow.is_default)) {
        setMfaFlowError(m.add_location_mfa_flow_required());
        return;
      }

      // Error is shown in the group MTU section.
      if (
        canUseGroupMtu &&
        value.client_mtu_enabled &&
        hasTooSmallMtu(pendingGroupMtus, getMinMtu(value.address))
      ) {
        return;
      }

      const changedFields = getDisconnectRelevantChangedFields(
        getDisconnectRelevantLocationData(
          buildLocationSubmissionData(
            defaultValues,
            location,
            location.posture_checks ?? [],
            savedMfaFlows,
            location.group_client_mtus,
          ),
        ),
        getDisconnectRelevantLocationData(
          buildLocationSubmissionData(
            value,
            location,
            pendingPostureChecks,
            editedMfaFlows,
            pendingGroupMtus,
          ),
        ),
      );

      if (changedFields.length > 0) {
        openModal(ModalName.ConfirmAction, {
          title: m.modal_edit_location_disconnect_warning_title(),
          contentMd: m.modal_edit_location_disconnect_warning_body({
            fields: changedFields
              .map((field) => `- ${getDisconnectRelevantFieldLabel(field)}`)
              .join('\n'),
          }),
          actionPromise: () => submitLocationChanges(value),
          submitProps: {
            text: m.controls_save_changes_anyway(),
            variant: 'critical',
          },
        });
        return;
      }

      if (
        confirmLocationPostureChange({
          current: location.posture_checks ?? [],
          next: pendingPostureChecks,
          options: postureCheckOptions,
          actionPromise: () => submitLocationChanges(value),
        })
      ) {
        return;
      }

      await submitLocationChanges(value);
    },
  });

  return (
    <form
      onSubmit={(e) => {
        e.stopPropagation();
        e.preventDefault();
        form.handleSubmit();
      }}
    >
      <form.AppForm>
        <EditPageFormSection label={m.add_location_step_public_facing_data_label()}>
          <form.AppField name="name">
            {(field) => (
              <field.FormInput
                required
                label={m.location_form_label_name()}
                helper={m.location_form_helper_name()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          <form.AppField name="port">
            {(field) => (
              <field.FormInput
                required
                label={m.add_location_start_label_port()}
                type="number"
                helper={m.add_location_start_helper_port()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          <form.AppField name="endpoint">
            {(field) => (
              <field.FormInput
                required
                label={m.add_location_start_label_endpoint()}
                helper={m.location_form_helper_endpoint()}
              />
            )}
          </form.AppField>
        </EditPageFormSection>
        <EditPageFormSection label={m.add_location_step_internal_vpn_label()}>
          {location.has_devices && (
            <>
              <InfoBanner
                icon="info-outlined"
                variant="warning"
                text={m.location_edit_addresses_rewrite_warning()}
              />
              <SizedBox height={ThemeSpacing.Lg} />
            </>
          )}
          <form.AppField name="address">
            {(field) => (
              <field.FormInput
                required
                label={m.add_location_internal_vpn_label_address()}
                helper={m.add_location_internal_vpn_helper_address()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          <form.AppField name="dns">
            {(field) => (
              <field.FormInput
                label={m.add_location_internal_vpn_label_dns()}
                helper={m.add_location_internal_vpn_helper_dns()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          <form.AppField name="allowed_ips">
            {(field) => (
              <field.FormChipInput
                label={m.add_location_internal_vpn_label_allowed_ips()}
                helper={m.add_location_internal_vpn_helper_allowed_ips()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          {!canUseAllowedIpsFromAcl && (
            <>
              <p className="acl-upsell-text">
                <a href={externalLink.defguard.pricing} target="_blank" rel="noreferrer">
                  {m.add_location_internal_vpn_allowed_ips_from_firewall_rules_upsell_link()}
                </a>
                <span>
                  {m.add_location_internal_vpn_allowed_ips_from_firewall_rules_upsell()}
                </span>
              </p>
              <SizedBox height={ThemeSpacing.Md} />
            </>
          )}
          <form.AppField name="allowed_ips_from_acl">
            {(field) => (
              <field.FormCheckbox
                text={m.add_location_internal_vpn_allowed_ips_from_firewall_rules()}
                disabled={!canUseAllowedIpsFromAcl}
                helperBlock={
                  <Helper>
                    <p>
                      {m.add_location_internal_vpn_allowed_ips_from_firewall_rules_tooltip()}
                    </p>
                  </Helper>
                }
              />
            )}
          </form.AppField>
        </EditPageFormSection>
        <EditPageFormSection label={m.location_edit_section_general_network_settings()}>
          <form.AppField name="keepalive_interval">
            {(field) => (
              <field.FormInput
                required
                label={m.location_network_label_keepalive_interval()}
                type="number"
                helper={m.location_network_helper_keepalive_interval()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          <form.AppField name="fwmark">
            {(field) => (
              <field.FormInput
                label={m.location_network_label_fwmark()}
                type="number"
                helper={m.location_network_helper_fwmark()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          <form.AppField name="peer_disconnect_threshold">
            {(field) => (
              <field.FormInput
                required
                label={m.location_mfa_label_client_disconnect_threshold()}
                type="number"
                helper={m.location_mfa_helper_client_disconnect_threshold()}
              />
            )}
          </form.AppField>
        </EditPageFormSection>
        <EditPageFormSection label={m.location_edit_section_mtu_settings()}>
          <form.AppField name="mtu">
            {(field) => (
              <field.FormInput
                required
                label={m.location_network_label_mtu()}
                type="number"
                helper={m.location_network_helper_mtu()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl2} />
          <ClientMtuFields form={form} fields={clientMtuFieldNames} />
          <form.Subscribe selector={(state) => state.values.client_mtu_enabled}>
            {(clientMtuEnabled) =>
              clientMtuEnabled && (
                <>
                  <SizedBox height={ThemeSpacing.Xl2} />
                  <form.Subscribe selector={(state) => getMinMtu(state.values.address)}>
                    {(minMtu) => (
                      <LocationGroupMtuSection
                        overrides={pendingGroupMtus}
                        onChange={setPendingGroupMtus}
                        minMtu={minMtu}
                      />
                    )}
                  </form.Subscribe>
                </>
              )
            }
          </form.Subscribe>
        </EditPageFormSection>
        <form.Subscribe selector={(state) => state.values.allow_all_groups}>
          {(allowAllGroups) => (
            <EditPageFormSection label={m.location_access_section_label()}>
              {isPresent(groupsOptions) && (
                <form.AppField name="allowed_groups">
                  {(field) => (
                    <field.FormSelectMultiple
                      options={groupsOptions}
                      counterText={getSelectedGroupsCounterText}
                      editText={m.location_access_edit_groups()}
                      modalTitle={m.location_access_select_allowed_groups()}
                      toggleText={m.location_access_all_groups_have_access()}
                      toggleValue={allowAllGroups}
                      onToggleChange={(value) => {
                        form.setFieldValue('allow_all_groups', value);
                      }}
                    />
                  )}
                </form.AppField>
              )}
            </EditPageFormSection>
          )}
        </form.Subscribe>
        <EditPageFormSection
          label={m.add_location_step_firewall_label()}
          labelContent={firewallLabelContent}
        >
          <form.AppField name="firewall">
            {(field) => (
              <field.FormRadio
                value={LocationFirewall.Disabled}
                text={m.location_firewall_option_disabled()}
                disabled={firewallLocked}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Md} />
          <form.AppField name="firewall">
            {(field) => (
              <field.FormRadio
                value={LocationFirewall.Allow}
                text={m.location_firewall_option_default_allow()}
                disabled={firewallLocked}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Md} />
          <form.AppField name="firewall">
            {(field) => (
              <field.FormRadio
                value={LocationFirewall.Deny}
                text={m.location_firewall_option_default_deny()}
                disabled={firewallLocked}
              />
            )}
          </form.AppField>
        </EditPageFormSection>
        <form.Subscribe selector={(s) => s.values.mfa_enabled}>
          {(mfaEnabled) => (
            <form.AppField
              name="service_location_mode"
              validators={{ onChangeListenTo: ['mfa_enabled'] }}
              listeners={{
                onChange: ({ value, fieldApi }) => {
                  const mfa = fieldApi.form.getFieldValue('mfa_enabled');
                  if (value !== LocationServiceMode.Disabled && mfa) {
                    fieldApi.form.setFieldValue('mfa_enabled', false);
                  }
                },
              }}
            >
              {(field) => {
                return (
                  <>
                    {mfaEnabled && (
                      <InfoBanner
                        variant="warning"
                        icon="info-outlined"
                        text={m.location_service_mode_mfa_warning()}
                      />
                    )}
                    <EditPageFormSection
                      label={m.location_edit_section_location_type()}
                      labelContent={serviceLocationLabelContent}
                    >
                      <field.FormRadio
                        value={LocationServiceMode.Disabled}
                        text={m.location_service_mode_regular()}
                        disabled={mfaEnabled || serviceLocationLocked}
                      />
                      <SizedBox height={ThemeSpacing.Md} />
                      <field.FormRadio
                        value={LocationServiceMode.Prelogon}
                        text={m.location_service_mode_prelogon()}
                        disabled={mfaEnabled || serviceLocationLocked}
                      />
                      <SizedBox height={ThemeSpacing.Md} />
                      <field.FormRadio
                        value={LocationServiceMode.Alwayson}
                        text={m.location_service_mode_always_on()}
                        disabled={mfaEnabled || serviceLocationLocked}
                      />
                    </EditPageFormSection>
                  </>
                );
              }}
            </form.AppField>
          )}
        </form.Subscribe>
        <form.Subscribe
          selector={(s) =>
            s.values.service_location_mode !== LocationServiceMode.Disabled
          }
        >
          {(isServiceLocation) => (
            <>
              {isServiceLocation && (
                <InfoBanner
                  icon="info-outlined"
                  variant="warning"
                  text={m.location_mfa_service_location_warning()}
                />
              )}
              <EditPageFormSection label={m.add_location_step_mfa_label()}>
                <form.AppField
                  name="mfa_enabled"
                  validators={{
                    onChangeListenTo: ['service_location_mode'],
                  }}
                  listeners={{
                    onChange: ({ value, fieldApi }) => {
                      const service = fieldApi.form.getFieldValue(
                        'service_location_mode',
                      );
                      if (value && service !== LocationServiceMode.Disabled) {
                        fieldApi.form.setFieldValue(
                          'service_location_mode',
                          LocationServiceMode.Disabled,
                        );
                      }
                    },
                  }}
                >
                  {(field) => (
                    <Toggle
                      active={field.state.value}
                      testId="location-mfa-enabled-toggle"
                      onClick={() => {
                        setOpenMfaDefaultPicker(!field.state.value);
                        setMfaFlowError(undefined);
                        field.handleChange(!field.state.value);
                      }}
                      label={m.add_location_mfa_toggle_label()}
                      disabled={isServiceLocation}
                    />
                  )}
                </form.AppField>
                <form.Subscribe selector={(state) => state.values.mfa_enabled}>
                  {(mfaEnabled) =>
                    mfaEnabled ? (
                      <>
                        <SizedBox height={ThemeSpacing.Xl2} />
                        <LocationMfaSection
                          assignments={editedMfaFlows}
                          flows={mfaFlowCatalog}
                          groupOptions={mfaGroupOptions}
                          canUseEnterprise={canUseMfaGroupOverrides}
                          onChange={(assignments) => {
                            setPendingMfaFlows(assignments);
                            setMfaFlowError(undefined);
                          }}
                          openDefaultPicker={openMfaDefaultPicker}
                          onDefaultPickerDismissed={() =>
                            form.setFieldValue('mfa_enabled', false)
                          }
                        />
                        <FieldError error={mfaFlowError} />
                      </>
                    ) : null
                  }
                </form.Subscribe>
              </EditPageFormSection>
            </>
          )}
        </form.Subscribe>
        <EditPageFormSection
          label={m.location_edit_section_connection_monitoring()}
          labelContent={connectionMonitoringLabelContent}
        >
          <ConnectionLogDescription />
          <SizedBox height={ThemeSpacing.Xl} />
          <form.AppField name="connection_monitoring">
            {(field) => (
              <field.FormToggle
                label={m.location_connection_monitoring_toggle_label()}
                disabled={!canUseConnectionMonitoring}
              />
            )}
          </form.AppField>
        </EditPageFormSection>
        <EditPageFormSection
          label={m.cmp_nav_item_posture_checks()}
          labelContent={postureChecksLabelContent}
        >
          <InfoBanner
            icon={IconKind.InfoOutlined}
            text={m.location_posture_checks_info()}
            variant="info"
          />
          <SizedBox height={ThemeSpacing.Xl2} />
          {postureChecksSectionState.showEmptyState && (
            <div className="location-empty-state">
              <img src={postureCheckShield} alt="" className="shield" />
              <p>
                {m.location_posture_checks_empty_state_before_link()}{' '}
                <Link to="/acl/posture-checks">{m.cmp_nav_item_posture_checks()}</Link>{' '}
                {m.location_posture_checks_empty_state_after_link()}
              </p>
            </div>
          )}
          {postureChecksSectionState.showAssignedPostureChecks && (
            <div className="posture-checks-assigned-state">
              <SelectMultiple
                options={postureCheckOptions}
                selected={new Set(pendingPostureChecks)}
                modalTitle={m.location_posture_checks_select()}
                editText={m.location_posture_checks_edit()}
                editIcon={IconKind.Edit}
                toggleValue={false}
                onSelectionChange={handlePostureSelection}
                onToggleChange={() => {}}
                selectionCustomItemRender={renderPostureCheckSelectionItem}
                selectionModalProps={{
                  contentClassName: 'posture-check-assignment-modal',
                  enableDividers: true,
                  itemGap: 12,
                  searchPlaceholder: m.controls_search(),
                  visibleItemsLimit: 6,
                }}
              />
            </div>
          )}
          {postureChecksSectionState.showAssignButton && (
            <Button
              variant="outlined"
              iconLeft={IconKind.ConnectedDevices}
              text={m.posture_checks_wizard_title()}
              onClick={openPostureChecksSelection}
            />
          )}
          {postureChecksSectionState.showLockedButton && (
            <div className="posture-checks-locked-state">
              <Button
                variant="primary"
                disabled
                iconLeft={IconKind.ConnectedDevices}
                text={m.posture_checks_wizard_title()}
              />
            </div>
          )}
        </EditPageFormSection>
        <form.Subscribe
          selector={(form) => ({
            isSubmitting: form.isSubmitting,
            isDefault:
              (form.isPristine || form.isDefaultValue) &&
              !hasPendingPostureCheckChanges &&
              !hasPendingMfaFlowChanges &&
              !hasPendingGroupMtuChanges,
          })}
        >
          {({ isDefault, isSubmitting }) => (
            <EditPageControls
              deleteProps={{
                text: m.modal_delete_location_title(),
                onClick: () => {
                  openModal(ModalName.ConfirmAction, {
                    title: m.modal_delete_location_title(),
                    contentMd: m.modal_delete_location_body({ name: location.name }),
                    actionPromise: () => api.location.deleteLocation(location.id),
                    invalidateKeys: [
                      ['network'],
                      ['gateway'],
                      ['enterprise_info'],
                      ['mfa-flow'],
                    ],
                    submitProps: { text: m.controls_delete(), variant: 'critical' },
                    onSuccess: () => {
                      Snackbar.default(m.location_delete_success());
                      navigate({ to: '/locations', replace: true });
                    },
                    onError: () => Snackbar.error(m.location_delete_failed()),
                  });
                },
                disabled: isSubmitting,
              }}
              cancelProps={{
                onClick: () => {
                  window.history.back();
                },
              }}
              submitProps={{
                loading: isSubmitting,
                disabled: isDefault,
                testId: 'save-location',
                onClick: () => {
                  form.handleSubmit();
                },
              }}
            />
          )}
        </form.Subscribe>
      </form.AppForm>
    </form>
  );
};
