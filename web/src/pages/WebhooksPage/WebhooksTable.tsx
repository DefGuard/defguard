import { useMutation } from '@tanstack/react-query';
import { useTable } from '@tanstack/react-table';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import type { Webhook } from '../../shared/api/types';
import { Badge } from '../../shared/defguard-ui/components/Badge/Badge';
import { Button } from '../../shared/defguard-ui/components/Button/Button';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import { EmptyStateFlexible } from '../../shared/defguard-ui/components/EmptyStateFlexible/EmptyStateFlexible';
import type { MenuItemsGroup } from '../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableBody } from '../../shared/defguard-ui/components/table/TableBody/TableBody';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { TableTop } from '../../shared/defguard-ui/components/table/TableTop/TableTop';
import {
  createDgColumnHelper,
  defguardTableFeatures,
} from '../../shared/defguard-ui/components/table/tableFeatures';
import { Snackbar } from '../../shared/defguard-ui/providers/snackbar/snackbar';
import { openModal } from '../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../shared/hooks/modalControls/modalTypes';

type RowData = Webhook;

const columnHelper = createDgColumnHelper<RowData>();

type Props = {
  webhooks: Webhook[];
};

export const WebhooksTable = ({ webhooks }: Props) => {
  const { mutate: toggleWebhook } = useMutation({
    mutationFn: api.webhook.changeWebhookState,
    meta: {
      invalidate: [['webhook'], ['settings_essentials']],
    },
  });
  const addButtonProps = useMemo(
    (): ButtonProps => ({
      text: m.webhooks_add(),
      iconLeft: 'webhooks',
      testId: 'add-new-webhook',
      onClick: () => {
        openModal(ModalName.CEWebhook, {});
      },
    }),
    [],
  );

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor('url', {
          header: m.form_label_webhook_url(),
          minSize: 300,
          size: 450,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('description', {
          header: m.form_label_description(),
          minSize: 300,
          meta: {
            flex: true,
          },
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('enabled', {
          header: m.col_status(),
          minSize: 125,
          cell: (info) => (
            <TableCell>
              {info.getValue() ? (
                <Badge variant="success" text={m.state_active()} />
              ) : (
                <Badge variant="critical" text={m.state_disabled()} />
              )}
            </TableCell>
          ),
        }),
        columnHelper.display({
          id: 'edit',
          header: '',
          size: tableEditColumnSize,
          cell: (info) => {
            const row = info.row.original;
            const menuItems: MenuItemsGroup[] = [
              {
                items: [
                  {
                    text: m.controls_edit(),
                    icon: 'edit',
                    testId: 'edit',
                    onClick: () => {
                      openModal(ModalName.CEWebhook, {
                        webhook: row,
                      });
                    },
                  },
                  {
                    text: row.enabled ? m.controls_disable() : m.controls_enable(),
                    icon: row.enabled ? 'disabled' : 'check-circle',
                    testId: 'change-state',
                    onClick: () => {
                      toggleWebhook({
                        enabled: !row.enabled,
                        id: row.id,
                      });
                    },
                  },
                ],
              },
              {
                items: [
                  {
                    text: m.controls_delete(),
                    icon: 'delete',
                    testId: 'delete',
                    variant: 'danger',
                    onClick: () => {
                      openModal(ModalName.ConfirmAction, {
                        title: m.webhooks_delete_confirm_title(),
                        contentMd: m.webhooks_delete_confirm_body(),
                        actionPromise: () => api.webhook.deleteWebhook(row.id),
                        invalidateKeys: [['webhook'], ['settings_essentials']],
                        submitProps: { text: m.controls_delete(), variant: 'critical' },
                        onSuccess: () => Snackbar.default(m.webhooks_delete_success()),
                        onError: () => Snackbar.error(m.webhooks_delete_failed()),
                      });
                    },
                  },
                ],
              },
            ];
            return <TableEditCell menuItems={menuItems} />;
          },
        }),
      ]),
    [toggleWebhook],
  );
  const table = useTable({
    features: defguardTableFeatures,
    columns,
    data: webhooks,
    enableRowSelection: false,
    columnResizeMode: 'onChange',
  });

  return (
    <>
      {webhooks.length > 0 && (
        <>
          <TableTop text={m.webhooks_table_title()}>
            <Button {...addButtonProps} />
          </TableTop>
          <TableBody table={table} />
        </>
      )}
      {webhooks.length === 0 && (
        <EmptyStateFlexible
          icon="webhook"
          title={m.webhooks_empty_title()}
          subtitle={m.webhooks_empty_subtitle()}
          primaryAction={addButtonProps}
        />
      )}
    </>
  );
};
