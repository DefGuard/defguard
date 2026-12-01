import { useSuspenseQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { useMemo } from 'react';
import { m } from '../../../paraglide/messages';
import { AclListTab } from '../../../shared/aclTabs';
import { AclStatus } from '../../../shared/api/types';
import type { ButtonProps } from '../../../shared/defguard-ui/components/Button/types';
import { getAliasesQueryOptions, getRulesQueryOptions } from '../../../shared/query';
import { canUseBusinessFeature, licenseActionCheck } from '../../../shared/utils/license';
import { DeletionBlockedModal } from '../../Acl/components/DeletionBlockedModal/DeletionBlockedModal';
import { useRuleDeps } from '../../RulesPage/useRuleDeps';
import { AliasTable } from '../AliasTable';

export const AliasesDeployedTab = () => {
  const { data: aliases } = useSuspenseQuery({
    ...getAliasesQueryOptions,
    select: (resp) => resp.data.filter((alias) => alias.state === AclStatus.Applied),
  });
  const navigate = useNavigate();
  const { license, loading } = useRuleDeps();
  const { data: rules } = useSuspenseQuery(getRulesQueryOptions);

  const addButtonProps = useMemo(
    (): ButtonProps => ({
      text: m.acl_aliases_button_create(),
      iconLeft: 'add-alias',
      variant: 'primary',
      testId: 'add-alias',
      disabled: loading,
      onClick: () => {
        if (license === undefined) return;
        licenseActionCheck(canUseBusinessFeature(license), () => {
          navigate({
            to: '/acl/add-alias',
            search: {
              tab: AclListTab.Deployed,
            },
          });
        });
      },
    }),
    [navigate, loading, license],
  );

  return (
    <>
      <AliasTable
        data={aliases}
        rules={rules}
        tab={AclListTab.Deployed}
        title={m.acl_aliases_table_title_deployed()}
        license={license}
        primaryAction={addButtonProps}
        enableSearch
      />
      <DeletionBlockedModal />
    </>
  );
};
