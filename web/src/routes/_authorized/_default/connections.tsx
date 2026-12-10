import { createFileRoute } from '@tanstack/react-router';
import { ConnectionMonitoringPage } from '../../../pages/ConnectionMonitoringPage/ConnectionMonitoringPage';

export const Route = createFileRoute('/_authorized/_default/connections')({
  component: ConnectionMonitoringPage,
});
