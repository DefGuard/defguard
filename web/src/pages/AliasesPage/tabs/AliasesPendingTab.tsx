import { useMutation, useSuspenseQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { m } from '../../../paraglide/messages';
import { AclListTab } from '../../../shared/aclTabs';
import api from '../../../shared/api/api';
import { AclStatus } from '../../../shared/api/types';
import type { ButtonProps } from '../../../shared/defguard-ui/components/Button/types';
import { getAliasesQueryOptions, getRulesQueryOptions } from '../../../shared/query';
import { canUseBusinessFeature, licenseActionCheck } from '../../../shared/utils/license';
import { useRuleDeps } from '../../RulesPage/useRuleDeps';
import { AliasTable } from '../AliasTable';

export const AliasesPendingTab = () => {
  const { data: aliases } = useSuspenseQuery({
    ...getAliasesQueryOptions,
    select: (resp) => resp.data.filter((alias) => alias.state !== AclStatus.Applied),
  });
  const { license, loading } = useRuleDeps();
  const { data: rules } = useSuspenseQuery(getRulesQueryOptions);
  const { mutate: applyAliases, isPending } = useMutation({
    mutationFn: api.acl.alias.applyAliases,
    meta: {
      invalidate: ['acl'],
    },
  });

  const deployAllButtonProps = useMemo(
    (): ButtonProps => ({
      variant: 'primary',
      iconLeft: 'deploy',
      testId: 'aliases-deploy-all-pending',
      text: m.acl_destinations_button_deploy_all_pending({ count: aliases.length }),
      loading: isPending,
      disabled: loading || aliases.length === 0,
      onClick: () => {
        if (license === undefined) return;
        licenseActionCheck(canUseBusinessFeature(license), () => {
          applyAliases(aliases.map((alias) => alias.id));
        });
      },
    }),
    [aliases, applyAliases, isPending, license, loading],
  );

  return (
    <AliasTable
      data={aliases}
      rules={rules}
      tab={AclListTab.Pending}
      title={m.acl_aliases_table_title_pending()}
      license={license}
      primaryAction={deployAllButtonProps}
      disableBlockedModal
    />
  );
};
