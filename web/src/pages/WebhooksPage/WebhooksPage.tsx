import { useSuspenseQuery } from '@tanstack/react-query';
import { m } from '../../paraglide/messages';
import { Page } from '../../shared/components/Page/Page';
import { TablePageLayout } from '../../shared/layout/TablePageLayout/TablePageLayout';
import { getWebhooksQueryOptions } from '../../shared/query';
import { CeWebhookModal } from './modals/CEWebhookModal/CEWebhookModal';
import { WebhooksTable } from './WebhooksTable';

export const WebhooksPage = () => {
  const { data: webhooks } = useSuspenseQuery(getWebhooksQueryOptions);

  return (
    <>
      <Page id="webhooks-page" title={m.webhooks_title()}>
        <TablePageLayout>
          <WebhooksTable webhooks={webhooks} />
        </TablePageLayout>
      </Page>
      <CeWebhookModal />
    </>
  );
};
