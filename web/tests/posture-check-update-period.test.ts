import { describe, expect, it } from 'vitest';
import { buildOperatingSystemSummarySection } from '../src/pages/AddPostureCheckWizardPage/summary';
import type { OperatingSystemFormState } from '../src/pages/AddPostureCheckWizardPage/useAddPostureCheckWizardStore';
import {
  getPostureCheckColumnFilterOptions,
  mapApiDevicePostureToRow,
} from '../src/pages/PostureChecksPage/postureChecks';
import {
  PostureCheckOs,
  PostureCheckRequirement,
} from '../src/pages/PostureChecksPage/types';
import type { ApiDevicePosture } from '../src/shared/api/types';
import { getPostureCheckAssignmentSummarySections } from '../src/shared/utils/postureCheckAssignmentSummary';
import { buildOsSections } from '../src/shared/utils/postureInfo';

const posture: ApiDevicePosture = {
  id: 1,
  name: 'Update periods',
  description: null,
  min_desktop_client_version: null,
  min_mobile_client_version: null,
  allow_prerelease_client: false,
  locations: [],
  os_rules: [
    {
      os_type: 'windows',
      min_os_version: 11,
      disk_encryption_required: false,
      antivirus_required: false,
      ad_domain_joined_required: false,
      windows_security_update_max_age: 60,
    },
    {
      os_type: 'android',
      min_os_version: 15,
      device_integrity_required: false,
      android_security_patch_level_max_age: 90,
    },
  ],
};

describe('posture check security update period', () => {
  it('shows the Windows period in days in the drawer', () => {
    const windows = buildOsSections(posture).find((s) => s.name === 'Windows');

    expect(windows?.rows).toContainEqual({ label: 'Update', value: 'Within 60 days' });
  });

  it('shows the Android patch period in the wizard summary', () => {
    const details: OperatingSystemFormState = {
      version: 15,
      securityUpdateMaxAge: null,
      androidSecurityPatchLevelMaxAge: 90,
      conditions: [],
    };

    const section = buildOperatingSystemSummarySection(PostureCheckOs.Android, details);

    expect(section.lines.map((line) => line.text)).toContain('Within 90 days');
  });

  it('shows the Android patch period in the assignment summary', () => {
    const android = getPostureCheckAssignmentSummarySections(posture).find(
      (s) => s.label === 'Android',
    );

    expect(android?.lines.map((line) => line.text)).toContain('Within 90 days');
  });

  it('shows and filters the Android security patch requirement in the table', () => {
    const row = mapApiDevicePostureToRow(posture);
    const options = getPostureCheckColumnFilterOptions({
      windows: [],
      macos: [],
      linux: [],
      ios: [],
      android: [],
      defguardDesktop: [],
      defguardMobile: [],
    });

    expect(row.android).toContain(PostureCheckRequirement.SecurityUpdates);
    expect(row.androidFilters).toContain(PostureCheckRequirement.SecurityUpdates);
    expect(options.android.map((o) => o.id)).toContain(
      PostureCheckRequirement.SecurityUpdates,
    );
  });
});
