import { useSuspenseQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { Suspense } from 'react';
import { m } from '../../paraglide/messages';
import { Page } from '../../shared/components/Page/Page';
import { TableSkeleton } from '../../shared/components/skeleton/TableSkeleton/TableSkeleton';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import { TablePageLayout } from '../../shared/layout/TablePageLayout/TablePageLayout';
import { getLicenseInfoQueryOptions, getMfaFlowsQueryOptions } from '../../shared/query';
import { canUseBusinessFeature, licenseActionCheck } from '../../shared/utils/license';
import { DeletionBlockedModal } from '../Acl/components/DeletionBlockedModal/DeletionBlockedModal';
import { MfaFlowsTable } from './MfaFlowsTable';

const MfaPageContent = () => {
  const navigate = useNavigate();
  const { data: flows } = useSuspenseQuery(getMfaFlowsQueryOptions);
  const { data: licenseInfo } = useSuspenseQuery(getLicenseInfoQueryOptions);
  const addMfaFlowButtonProps: ButtonProps = {
    text: m.mfa_flows_button_add(),
    iconLeft: 'plus',
    testId: 'add-mfa-flow',
    onClick: () => {
      if (flows.length === 0) {
        void navigate({ to: '/mfa/add-flow' });
        return;
      }

      licenseActionCheck(canUseBusinessFeature(licenseInfo), () => {
        void navigate({ to: '/mfa/add-flow' });
      });
    },
  };

  return <MfaFlowsTable flows={flows} addButtonProps={addMfaFlowButtonProps} />;
};

export const MfaPage = () => {
  return (
    <Page id="mfa-page" title={m.cmp_nav_item_mfa()}>
      <TablePageLayout>
        <Suspense fallback={<TableSkeleton />}>
          <MfaPageContent />
        </Suspense>
      </TablePageLayout>
      <DeletionBlockedModal />
    </Page>
  );
};
