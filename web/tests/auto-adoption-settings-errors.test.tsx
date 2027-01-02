import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { AxiosError, type AxiosResponse } from 'axios';
import type { ReactElement } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AutoAdoptionMfaSetupStep } from '../src/pages/SetupPage/autoAdoption/steps/AutoAdoptionMfaSetupStep';
import { AutoAdoptionVpnSettingsStep } from '../src/pages/SetupPage/autoAdoption/steps/AutoAdoptionVpnSettingsStep';
import { AutoAdoptionSetupStep } from '../src/pages/SetupPage/autoAdoption/types';
import { useAutoAdoptionSetupWizardStore } from '../src/pages/SetupPage/autoAdoption/useAutoAdoptionSetupWizardStore';
import { m } from '../src/paraglide/messages';
import api from '../src/shared/api/api';
import { Snackbar } from '../src/shared/defguard-ui/providers/snackbar/snackbar';

const apiError = (status: number, data: unknown) =>
  new AxiosError('Request failed', undefined, undefined, undefined, {
    status,
    data,
  } as AxiosResponse);

const mfaFlowError = (code: string) =>
  apiError(400, { error: 'validation_failed', fields: [{ field: 'mfa_enabled', code }] });

const renderStep = (step: ReactElement) =>
  render(<QueryClientProvider client={new QueryClient()}>{step}</QueryClientProvider>);

const clickContinue = () =>
  userEvent.click(screen.getByRole('button', { name: 'Continue' }));

const activeStep = () => useAutoAdoptionSetupWizardStore.getState().activeStep;

describe('auto-adoption wizard settings errors', () => {
  beforeEach(() => {
    vi.spyOn(Snackbar, 'error').mockImplementation(() => {});
    vi.spyOn(console, 'error').mockImplementation(() => {});
  });

  afterEach(() => {
    vi.restoreAllMocks();
    useAutoAdoptionSetupWizardStore.getState().reset();
  });

  describe('MFA step', () => {
    beforeEach(() => {
      useAutoAdoptionSetupWizardStore.setState({
        activeStep: AutoAdoptionSetupStep.MfaSetup,
        mfa_enabled: true,
      });
    });

    it.each([
      [
        'no_flows_exist',
        mfaFlowError('no_flows_exist'),
        m.add_location_step_mfa_no_flows(),
      ],
      [
        'no_flows_assigned',
        mfaFlowError('no_flows_assigned'),
        m.add_location_step_mfa_no_flows(),
      ],
      ['a server message', apiError(404, { msg: 'Not found' }), 'Not found'],
      [
        'no response',
        new AxiosError('Network Error'),
        m.initial_setup_general_config_error_save_failed(),
      ],
    ])('shows an error and stays on the step on %s', async (_, error, message) => {
      vi.spyOn(api.initial_setup, 'setAutoAdoptionMfaSettings').mockRejectedValue(error);

      renderStep(<AutoAdoptionMfaSetupStep />);
      await clickContinue();

      await waitFor(() => expect(Snackbar.error).toHaveBeenCalledWith(message));
      expect(activeStep()).toBe(AutoAdoptionSetupStep.MfaSetup);
    });

    it('continues to the summary when the settings are saved', async () => {
      const save = vi
        .spyOn(api.initial_setup, 'setAutoAdoptionMfaSettings')
        .mockResolvedValue({} as AxiosResponse);
      useAutoAdoptionSetupWizardStore.setState({ mfa_enabled: false });

      renderStep(<AutoAdoptionMfaSetupStep />);
      await clickContinue();

      await waitFor(() => expect(activeStep()).toBe(AutoAdoptionSetupStep.Summary));
      expect(save.mock.calls[0][0]).toEqual({ mfa_enabled: false });
      expect(Snackbar.error).not.toHaveBeenCalled();
    });
  });

  describe('VPN step', () => {
    beforeEach(() => {
      useAutoAdoptionSetupWizardStore.setState({
        activeStep: AutoAdoptionSetupStep.VpnSettings,
        vpn_public_ip: '203.0.113.10',
        vpn_gateway_address: '10.0.0.1/24',
      });
    });

    it.each([
      [
        'a server message',
        apiError(400, { msg: 'Invalid allowed IPs value' }),
        'Invalid allowed IPs value',
      ],
      [
        'no response',
        new AxiosError('Network Error'),
        m.initial_setup_general_config_error_save_failed(),
      ],
    ])('shows an error and stays on the step on %s', async (_, error, message) => {
      vi.spyOn(api.initial_setup, 'setAutoAdoptionVpnSettings').mockRejectedValue(error);

      renderStep(<AutoAdoptionVpnSettingsStep />);
      await clickContinue();

      await waitFor(() => expect(Snackbar.error).toHaveBeenCalledWith(message));
      expect(activeStep()).toBe(AutoAdoptionSetupStep.VpnSettings);
    });
  });
});
