import { useMutation } from '@tanstack/react-query';
import { useMemo } from 'react';
import { m } from '../../paraglide/messages';
import api from '../../shared/api/api';
import type { Webhook } from '../../shared/api/types';
import { useTableLayout } from '../../shared/components/table/hooks/useTableLayout';
import { TableLayout } from '../../shared/components/table/TableLayout/TableLayout';
import { TableId } from '../../shared/components/table/tableIds';
import { Badge } from '../../shared/defguard-ui/components/Badge/Badge';
import type { ButtonProps } from '../../shared/defguard-ui/components/Button/types';
import type { MenuItemsGroup } from '../../shared/defguard-ui/components/Menu/types';
import { tableEditColumnSize } from '../../shared/defguard-ui/components/table/consts';
import { TableCell } from '../../shared/defguard-ui/components/table/TableCell/TableCell';
import { TableEditCell } from '../../shared/defguard-ui/components/table/TableEditCell/TableEditCell';
import { createDgColumnHelper } from '../../shared/defguard-ui/components/table/tableFeatures';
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
          size: 450,
          cell: (info) => (
            <TableCell>
              <span>{info.getValue()}</span>
            </TableCell>
          ),
        }),
        columnHelper.accessor('description', {
          header: m.form_label_description(),
          size: 300,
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
          enableResizing: false,
          enableHiding: false,
          meta: {
            lockPosition: 'end',
          },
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

  const layout = useTableLayout({ id: TableId.Webhooks, data: webhooks, columns });

  return (
    <TableLayout
      layout={layout}
      title={m.webhooks_table_title()}
      primaryAction={addButtonProps}
      testId="webhooks-table"
    />
  );
};
