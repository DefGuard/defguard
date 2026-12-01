import { m } from '../../../../../paraglide/messages';
import { LayoutGrid } from '../../../../../shared/components/LayoutGrid/LayoutGrid';
import { EmptyStateFlexible } from '../../../../../shared/defguard-ui/components/EmptyStateFlexible/EmptyStateFlexible';
import { Snackbar } from '../../../../../shared/defguard-ui/providers/snackbar/snackbar';
import { openModal } from '../../../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../../../shared/hooks/modalControls/modalTypes';
import { useUserProfile } from '../../hooks/useUserProfilePage';
import { ApiTokensTabAvailability, type ApiTokensTabAvailabilityValue } from '../types';
import { ProfileApiTokensTable } from './components/ProfileApiTokensTable/ProfileApiTokensTable';
import { AddApiTokenModal } from './modals/AddApiTokenModal/AddApiTokenModal';
import { RenameApiTokenModal } from './modals/RenameApiTokenModal/RenameApiTokenModal';

type Props = {
  availability: ApiTokensTabAvailabilityValue;
  isLoading: boolean;
};

export const ProfileApiTokensTab = ({ availability, isLoading }: Props) => {
  if (availability === ApiTokensTabAvailability.Hidden) {
    return null;
  }

  if (availability === ApiTokensTabAvailability.Loading || isLoading) {
    return (
      <EmptyStateFlexible icon="api-token" title={m.profile_api_tokens_loading_title()} />
    );
  }

  if (availability === ApiTokensTabAvailability.Unavailable) {
    return (
      <EmptyStateFlexible
        icon="api-token"
        title={m.profile_api_tokens_unavailable_title()}
        subtitle={m.profile_api_tokens_unavailable_subtitle()}
      />
    );
  }

  return <AvailableProfileApiTokensTab />;
};

const AvailableProfileApiTokensTab = () => {
  const username = useUserProfile((s) => s.user.username);
  const isUserActive = useUserProfile((s) => s.user.is_active);

  const handleAddApiToken = () => {
    if (!isUserActive) {
      Snackbar.error(m.modal_add_api_token_disabled_user_error());
      return;
    }

    openModal(ModalName.AddApiToken, {
      username,
    });
  };

  return (
    <>
      <LayoutGrid id="profile-api-tokens-tab">
        <ProfileApiTokensTable
          primaryAction={{
            iconLeft: 'add-token',
            testId: 'add-token',
            text: m.profile_api_tokens_add(),
            onClick: handleAddApiToken,
          }}
        />
      </LayoutGrid>
      <AddApiTokenModal />
      <RenameApiTokenModal />
    </>
  );
};
