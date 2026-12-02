import { m } from '../../../../../paraglide/messages';
import { LayoutGrid } from '../../../../../shared/components/LayoutGrid/LayoutGrid';
import { AddAuthKeyModal } from '../../../../../shared/components/modals/AddAuthKeyModal/AddAuthKeyModal';
import { openModal } from '../../../../../shared/hooks/modalControls/modalsSubjects';
import { ModalName } from '../../../../../shared/hooks/modalControls/modalTypes';
import { useUserProfile } from '../../hooks/useUserProfilePage';
import { RenameAuthKeyModal } from './modals/RenameAuthKeyModal/RenameAuthKeyModal';
import { ProfileAuthKeysTable } from './ProfileAuthKeysTable';

export const ProfileAuthKeysTab = () => {
  const username = useUserProfile((s) => s.user.username);

  return (
    <>
      <LayoutGrid id="profile-auth-keys-tab">
        <ProfileAuthKeysTable
          primaryAction={{
            iconLeft: 'key',
            testId: 'add-new-key',
            text: m.profile_auth_keys_no_data_cta(),
            onClick: () => {
              openModal(ModalName.AddAuthKey, {
                username,
              });
            },
          }}
        />
      </LayoutGrid>
      <AddAuthKeyModal />
      <RenameAuthKeyModal />
    </>
  );
};
