import { request } from '@playwright/test';

import { testsConfig } from '../config';
import {
  dockerCheckContainersAutoAdoption,
  dockerCreateSnapshotAutoAdoption,
  dockerUpAutoAdoption,
  dockerWaitForAutoAdoption,
  dockerWaitForCoreAutoAdoption,
} from './docker';
import { loadEnv } from './loadEnv';

const isAdopted = async () => {
  const ctx = await request.newContext({ baseURL: testsConfig.BASE_URL });
  try {
    const res = await ctx.get('/api/v1/initial_setup/auto_adoption', { timeout: 5000 });
    if (!res.ok()) return false;
    const data = await res.json();
    const results: Record<string, { success: boolean }> = data.adoption_result ?? {};
    const components = Object.values(results);
    return components.length > 0 && components.every(({ success }) => success === true);
  } catch {
    return false;
  } finally {
    await ctx.dispose();
  }
};

export default async function globalSetupAutoAdoption() {
  loadEnv();

  if (!dockerCheckContainersAutoAdoption()) {
    dockerUpAutoAdoption();
  }

  console.log('Waiting for Core (auto adoption) to be ready...');
  dockerWaitForCoreAutoAdoption();
  console.log('Waiting for auto adoption components to report success...');
  await dockerWaitForAutoAdoption(isAdopted);
  // Snapshot taken BEFORE running the wizard so each test can run the wizard
  // from scratch by calling dockerRestartAutoAdoption().
  console.log('Components ready. Creating pre-wizard snapshot...');
  dockerCreateSnapshotAutoAdoption();
  console.log('Snapshot created.');
}
