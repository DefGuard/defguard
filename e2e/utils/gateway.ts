import { execSync } from 'child_process';
import path from 'path';

const dockerFilePath = path.resolve(__dirname, '..', '..', 'docker-compose.e2e.yaml');

// Public keys of the WireGuard peers the e2e gateway is configured with, on all of its
// interfaces. Core sends a device's peer to the gateway when the device is allowed in
// the location, so a peer is listed whether or not the device has ever connected.
export const gatewayPeers = (): string[] =>
  execSync(`docker compose -f ${dockerFilePath} exec -T gateway wg show all peers`)
    .toString()
    .split('\n')
    .map((line) => line.trim().split(/\s+/)[1])
    .filter((key): key is string => Boolean(key));
