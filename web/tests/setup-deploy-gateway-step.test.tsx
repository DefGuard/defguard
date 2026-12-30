import { render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { SetupDeployGatewayStep } from '../src/pages/GatewaySetupPage/steps/SetupDeployGatewayStep';
import { useGatewayWizardStore } from '../src/pages/GatewaySetupPage/useGatewayWizardStore';

describe('SetupDeployGatewayStep back button', () => {
  afterEach(() => {
    useGatewayWizardStore.getState().reset();
  });

  it('is shown in the gateway setup wizard', () => {
    render(<SetupDeployGatewayStep />);

    expect(screen.getByRole('button', { name: 'Back' })).toBeInTheDocument();
  });

  it('is hidden during location migration', () => {
    useGatewayWizardStore.setState({ isMigrationWizard: true });

    render(<SetupDeployGatewayStep />);

    expect(screen.queryByRole('button', { name: 'Back' })).not.toBeInTheDocument();
  });
});
