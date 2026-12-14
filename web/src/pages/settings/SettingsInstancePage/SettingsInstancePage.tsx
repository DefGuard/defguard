import { useMutation, useQuery } from '@tanstack/react-query';
import { Link } from '@tanstack/react-router';
import { useMemo } from 'react';
import z from 'zod';
import { m } from '../../../paraglide/messages';
import api from '../../../shared/api/api';
import type { Settings } from '../../../shared/api/types';
import { Breadcrumbs } from '../../../shared/components/Breadcrumbs/Breadcrumbs';
import {
  ContextualHelpKey,
  ContextualHelpSidebar,
} from '../../../shared/components/ContextualHelp';
import { Controls } from '../../../shared/components/Controls/Controls';
import { Page } from '../../../shared/components/Page/Page';
import { SettingsCard } from '../../../shared/components/SettingsCard/SettingsCard';
import { SettingsHeader } from '../../../shared/components/SettingsHeader/SettingsHeader';
import { SettingsLayout } from '../../../shared/components/SettingsLayout/SettingsLayout';
import { Button } from '../../../shared/defguard-ui/components/Button/Button';
import { Divider } from '../../../shared/defguard-ui/components/Divider/Divider';
import { Fold } from '../../../shared/defguard-ui/components/Fold/Fold';
import { MarkedSection } from '../../../shared/defguard-ui/components/MarkedSection/MarkedSection';
import { MarkedSectionHeader } from '../../../shared/defguard-ui/components/MarkedSectionHeader/MarkedSectionHeader';
import { SizedBox } from '../../../shared/defguard-ui/components/SizedBox/SizedBox';
import { Snackbar } from '../../../shared/defguard-ui/providers/snackbar/snackbar';
import { ThemeSpacing } from '../../../shared/defguard-ui/types';
import { isPresent } from '../../../shared/defguard-ui/utils/isPresent';
import { useAppForm } from '../../../shared/form';
import { formChangeLogic } from '../../../shared/formLogic';
import { getSettingsQueryOptions } from '../../../shared/query';
import { isValidDefguardUrl } from '../../../shared/utils/defguardUrl';
import { canonicalizeUrl } from '../../../shared/utils/defguardUrlValidation';
import {
  createNumericSelectOptions,
  withNumericFallbackOption,
} from '../../../shared/utils/numericSelectOptions';

const breadcrumbs = [
  <Link
    to="/settings"
    search={{
      tab: 'general',
    }}
    key={0}
  >
    {m.settings_breadcrumb_general()}
  </Link>,
  <Link to="/settings/instance" key={1}>
    {m.settings_breadcrumb_instance()}
  </Link>,
];

export const SettingsInstancePage = () => {
  const { data: settings } = useQuery(getSettingsQueryOptions);
  return (
    <Page title={m.settings_page_title()}>
      <Breadcrumbs links={breadcrumbs} />
      <SettingsLayout
        suggestion={
          <ContextualHelpSidebar pageKey={ContextualHelpKey.SettingsInstance} />
        }
      >
        <SettingsHeader
          icon="customize"
          title={m.settings_instance_title()}
          subtitle={m.settings_instance_subtitle()}
        />
        {isPresent(settings) && (
          <SettingsCard>
            <Content settings={settings} />
          </SettingsCard>
        )}
      </SettingsLayout>
    </Page>
  );
};

const purgeFrequencyHoursSchema = z
  .number(m.form_error_required())
  .int()
  .min(1)
  .max(8760, m.form_error_max({ value: 8760 }));

const purgeThresholdDaysSchema = z
  .number(m.form_error_required())
  .int()
  .min(1)
  .max(36500, m.form_error_max({ value: 36500 }));

export const formSchema = z
  .object({
    defguard_url: z
      .string({
        error: m.settings_instance_error_defguard_url_required(),
      })
      .min(1, m.settings_instance_error_defguard_url_required())
      .url(m.settings_instance_error_invalid_url())
      .refine(isValidDefguardUrl, m.settings_instance_error_invalid_host()),
    instance_name: z
      .string(m.form_error_required())
      .trim()
      .min(1, m.form_error_required())
      .min(
        3,
        m.form_error_min_len({
          length: 3,
        }),
      )
      .max(64, m.form_error_max_len({ length: 64 })),
    public_proxy_url: z
      .url(m.initial_setup_general_config_error_public_proxy_url_invalid())
      .min(1, m.initial_setup_general_config_error_public_proxy_url_required()),
    authentication_period_days: z.number().min(1, m.form_error_invalid()),
    enable_stats_purge: z.boolean(),
    stats_purge_frequency_hours: purgeFrequencyHoursSchema,
    stats_purge_threshold_days: purgeThresholdDaysSchema,
    enable_connection_event_purge: z.boolean(),
    connection_event_purge_frequency_hours: purgeFrequencyHoursSchema,
    connection_event_purge_threshold_days: purgeThresholdDaysSchema,
    password_reset_token_timeout_hours: z.number(m.form_error_required()).int().min(1),
    password_reset_session_timeout_minutes: z
      .number(m.form_error_required())
      .int()
      .min(1),
  })
  .superRefine(({ defguard_url, public_proxy_url }, context) => {
    if (canonicalizeUrl(defguard_url) === canonicalizeUrl(public_proxy_url)) {
      for (const path of ['defguard_url', 'public_proxy_url'] as const) {
        context.addIssue({
          code: 'custom',
          path: [path],
          message: m.settings_instance_error_urls_must_differ(),
        });
      }
    }
  });

type FormFields = z.infer<typeof formSchema>;

const sessionDurationOptions = createNumericSelectOptions({
  1: m.settings_duration_one_day(),
  2: m.settings_duration_days({ days: 2 }),
  3: m.settings_duration_days({ days: 3 }),
  7: m.settings_duration_days({ days: 7 }),
  10: m.settings_duration_days({ days: 10 }),
  14: m.settings_duration_days({ days: 14 }),
  30: m.settings_duration_days({ days: 30 }),
});

const sessionDurationFallbackUnit = 'days';

const statsPurgeFrequencyOptions = createNumericSelectOptions({
  1: m.settings_duration_one_hour(),
  12: m.settings_duration_hours({ hours: 12 }),
  24: m.settings_duration_one_day(),
  48: m.settings_duration_days({ days: 2 }),
  168: m.settings_duration_one_week(),
  720: m.settings_duration_one_month(),
});

const statsPurgeThresholdOptions = createNumericSelectOptions({
  1: m.settings_duration_one_day(),
  7: m.settings_duration_days({ days: 7 }),
  14: m.settings_duration_days({ days: 14 }),
  30: m.settings_duration_days({ days: 30 }),
  90: m.settings_duration_days({ days: 90 }),
});

const passwordResetTokenTimeoutBaseOptions = createNumericSelectOptions({
  1: m.settings_duration_one_hour(),
  12: m.settings_duration_hours({ hours: 12 }),
  24: m.settings_duration_one_day(),
  168: m.settings_duration_one_week(),
});

const passwordResetSessionTimeoutBaseOptions = createNumericSelectOptions({
  10: m.settings_duration_minutes({ minutes: 10 }),
  30: m.settings_duration_minutes({ minutes: 30 }),
  60: m.settings_duration_one_hour(),
});

const Content = ({ settings }: { settings: Settings }) => {
  const { mutateAsync } = useMutation({
    mutationFn: api.settings.patchSettings,
    meta: {
      invalidate: ['settings'],
    },
    onSuccess: () => {
      Snackbar.default(m.settings_msg_saved());
    },
    onError: () => {
      Snackbar.error(m.settings_msg_save_failed());
    },
  });

  const defaultValues = useMemo(
    (): FormFields => ({
      defguard_url: settings.defguard_url ?? '',
      instance_name: settings.instance_name ?? '',
      public_proxy_url: settings.public_proxy_url ?? '',
      authentication_period_days: settings.authentication_period_days ?? 7,
      enable_stats_purge: settings.enable_stats_purge ?? true,
      stats_purge_frequency_hours: settings.stats_purge_frequency_hours ?? 24,
      stats_purge_threshold_days: settings.stats_purge_threshold_days ?? 30,
      enable_connection_event_purge: settings.enable_connection_event_purge ?? true,
      connection_event_purge_frequency_hours:
        settings.connection_event_purge_frequency_hours ?? 24,
      connection_event_purge_threshold_days:
        settings.connection_event_purge_threshold_days ?? 30,
      password_reset_token_timeout_hours:
        settings.password_reset_token_timeout_hours ?? 24,
      password_reset_session_timeout_minutes:
        settings.password_reset_session_timeout_minutes ?? 10,
    }),
    [
      settings.defguard_url,
      settings.instance_name,
      settings.public_proxy_url,
      settings.authentication_period_days,
      settings.enable_stats_purge,
      settings.stats_purge_frequency_hours,
      settings.stats_purge_threshold_days,
      settings.enable_connection_event_purge,
      settings.connection_event_purge_frequency_hours,
      settings.connection_event_purge_threshold_days,
      settings.password_reset_token_timeout_hours,
      settings.password_reset_session_timeout_minutes,
    ],
  );

  const sessionDurationSelectOptions = useMemo(
    () =>
      withNumericFallbackOption(
        sessionDurationOptions,
        defaultValues.authentication_period_days,
        sessionDurationFallbackUnit,
      ),
    [defaultValues.authentication_period_days],
  );

  const statsPurgeFrequencySelectOptions = useMemo(
    () =>
      withNumericFallbackOption(
        statsPurgeFrequencyOptions,
        defaultValues.stats_purge_frequency_hours,
        'hours',
      ),
    [defaultValues.stats_purge_frequency_hours],
  );

  const statsPurgeThresholdSelectOptions = useMemo(
    () =>
      withNumericFallbackOption(
        statsPurgeThresholdOptions,
        defaultValues.stats_purge_threshold_days,
        'days',
      ),
    [defaultValues.stats_purge_threshold_days],
  );

  const connectionEventPurgeFrequencySelectOptions = useMemo(
    () =>
      withNumericFallbackOption(
        statsPurgeFrequencyOptions,
        defaultValues.connection_event_purge_frequency_hours,
        'hours',
      ),
    [defaultValues.connection_event_purge_frequency_hours],
  );

  const connectionEventPurgeThresholdSelectOptions = useMemo(
    () =>
      withNumericFallbackOption(
        statsPurgeThresholdOptions,
        defaultValues.connection_event_purge_threshold_days,
        'days',
      ),
    [defaultValues.connection_event_purge_threshold_days],
  );

  const passwordResetTokenTimeoutOptions = useMemo(
    () =>
      withNumericFallbackOption(
        passwordResetTokenTimeoutBaseOptions,
        defaultValues.password_reset_token_timeout_hours,
        'hours',
      ),
    [defaultValues.password_reset_token_timeout_hours],
  );

  const passwordResetSessionTimeoutOptions = useMemo(
    () =>
      withNumericFallbackOption(
        passwordResetSessionTimeoutBaseOptions,
        defaultValues.password_reset_session_timeout_minutes,
        'minutes',
      ),
    [defaultValues.password_reset_session_timeout_minutes],
  );

  const form = useAppForm({
    defaultValues,
    validationLogic: formChangeLogic,
    validators: {
      onSubmit: formSchema,
      onChange: formSchema,
    },
    onSubmit: async ({ value }) => {
      await mutateAsync(value);
      form.reset(value);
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
        <MarkedSection icon="settings">
          <MarkedSectionHeader
            title={m.settings_instance_section_core()}
            description={m.settings_instance_section_core_description()}
          />
          <form.AppField name="defguard_url">
            {(field) => (
              <field.FormInput
                required
                label={m.settings_instance_label_defguard_url()}
                helper={m.settings_instance_helper_defguard_url()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl} />
          <form.AppField name="instance_name">
            {(field) => (
              <field.FormInput
                required
                label={m.settings_instance_label_name()}
                helper={m.settings_instance_helper_name()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl} />
          <form.AppField name="public_proxy_url">
            {(field) => (
              <field.FormInput
                required
                label={m.settings_instance_label_public_proxy_url()}
                helper={m.settings_instance_helper_public_proxy_url()}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl} />
          <form.AppField name="authentication_period_days">
            {(field) => (
              <field.FormSelect
                required
                label={m.settings_instance_label_session_duration()}
                helper={m.settings_instance_helper_session_duration()}
                options={sessionDurationSelectOptions}
              />
            )}
          </form.AppField>
        </MarkedSection>
        <Divider spacing={ThemeSpacing.Xl2} />
        <MarkedSection icon="activity">
          <MarkedSectionHeader
            title={m.settings_instance_section_data_retention()}
            description={m.settings_instance_section_data_retention_description()}
          />
          <form.AppField name="enable_stats_purge">
            {(field) => (
              <field.FormInteractiveBlock
                variant="toggle"
                title={m.settings_vpn_stats_toggle_title()}
              >
                <form.Subscribe selector={(s) => s.values.enable_stats_purge}>
                  {(enabled) => (
                    <Fold open={enabled}>
                      <SizedBox height={ThemeSpacing.Lg} />
                      <form.AppField name="stats_purge_frequency_hours">
                        {(field) => (
                          <field.FormSelect
                            required
                            label={m.settings_vpn_stats_label_purge_frequency()}
                            helper={m.settings_vpn_stats_helper_purge_frequency()}
                            options={statsPurgeFrequencySelectOptions}
                          />
                        )}
                      </form.AppField>
                      <SizedBox height={ThemeSpacing.Xl} />
                      <form.AppField name="stats_purge_threshold_days">
                        {(field) => (
                          <field.FormSelect
                            required
                            label={m.settings_vpn_stats_label_purge_threshold()}
                            helper={m.settings_vpn_stats_helper_purge_threshold()}
                            options={statsPurgeThresholdSelectOptions}
                          />
                        )}
                      </form.AppField>
                    </Fold>
                  )}
                </form.Subscribe>
              </field.FormInteractiveBlock>
            )}
          </form.AppField>
        </MarkedSection>
        <Divider spacing={ThemeSpacing.Xl2} />
        <MarkedSection icon="traffic-monitoring">
          <MarkedSectionHeader
            title={m.settings_instance_section_connection_monitoring()}
            description={m.settings_instance_section_connection_monitoring_description()}
          />
          <form.AppField name="enable_connection_event_purge">
            {(field) => (
              <field.FormToggle label={m.settings_connection_logs_toggle_title()} />
            )}
          </form.AppField>
          <form.Subscribe selector={(s) => s.values.enable_connection_event_purge}>
            {(enabled) => (
              <Fold open={enabled}>
                <SizedBox height={ThemeSpacing.Xl} />
                <form.AppField name="connection_event_purge_frequency_hours">
                  {(field) => (
                    <field.FormSelect
                      required
                      label={m.settings_connection_logs_label_purge_frequency()}
                      options={connectionEventPurgeFrequencySelectOptions}
                    />
                  )}
                </form.AppField>
                <SizedBox height={ThemeSpacing.Xl} />
                <form.AppField name="connection_event_purge_threshold_days">
                  {(field) => (
                    <field.FormSelect
                      required
                      label={m.settings_connection_logs_label_purge_threshold()}
                      options={connectionEventPurgeThresholdSelectOptions}
                    />
                  )}
                </form.AppField>
              </Fold>
            )}
          </form.Subscribe>
        </MarkedSection>
        <Divider spacing={ThemeSpacing.Xl2} />
        <MarkedSection icon="lock-open">
          <MarkedSectionHeader
            title={m.settings_instance_section_password_title()}
            description={m.settings_instance_section_password_description()}
          />
          <form.AppField name="password_reset_token_timeout_hours">
            {(field) => (
              <field.FormSelect
                required
                label={m.settings_enrollment_label_password_reset_token_validity()}
                helper={m.settings_enrollment_helper_password_reset_token_validity()}
                options={passwordResetTokenTimeoutOptions}
              />
            )}
          </form.AppField>
          <SizedBox height={ThemeSpacing.Xl} />
          <form.AppField name="password_reset_session_timeout_minutes">
            {(field) => (
              <field.FormSelect
                required
                label={m.settings_instance_label_password_reset_session_expiration()}
                helper={m.settings_instance_helper_password_reset_session_expiration()}
                options={passwordResetSessionTimeoutOptions}
              />
            )}
          </form.AppField>
        </MarkedSection>
      </form.AppForm>
      <form.Subscribe
        selector={(s) => ({
          isDefault: s.isDefaultValue || s.isPristine,
          isSubmitting: s.isSubmitting,
          canSubmit: s.canSubmit,
        })}
      >
        {({ isDefault, isSubmitting, canSubmit }) => (
          <Controls>
            <div className="right">
              <Button
                variant="primary"
                text={m.controls_save_changes()}
                disabled={isDefault || !canSubmit}
                loading={isSubmitting}
                type="submit"
                onClick={() => {
                  form.handleSubmit();
                }}
              />
            </div>
          </Controls>
        )}
      </form.Subscribe>
    </form>
  );
};
