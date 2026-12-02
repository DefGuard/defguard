import { Suspense } from 'react';
import { m } from '../../paraglide/messages';
import { Page } from '../../shared/components/Page/Page';
import { TableSkeleton } from '../../shared/components/skeleton/TableSkeleton/TableSkeleton';
import { TablePageLayout } from '../../shared/layout/TablePageLayout/TablePageLayout';
import { CeOpenIdClientModal } from './modals/CEOpenIdClientModal/CEOpenIdClientModal';
import { OpenIdClientTable } from './OpenIdTable';

export const OpenIdPage = () => {
  return (
    <>
      <Page title={m.openid_title()} id="openid-page">
        <TablePageLayout>
          <Suspense fallback={<TableSkeleton />}>
            <OpenIdClientTable />
          </Suspense>
        </TablePageLayout>
      </Page>
      <CeOpenIdClientModal />
    </>
  );
};
