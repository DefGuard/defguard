import { IconKind } from '../../../../defguard-ui/components/Icon';
import { IconButton } from '../../../../defguard-ui/components/IconButton/IconButton';
import { useTheme } from '../../../../hooks/theme/useTheme';

export const TopBarTheme = () => {
  const { theme, changeTheme } = useTheme();
  const isDark = theme === 'dark';

  return (
    <div className="top-bar-theme">
      <IconButton
        icon={isDark ? IconKind.DarkTheme : IconKind.LightTheme}
        onClick={() => {
          changeTheme(isDark ? 'light' : 'dark');
        }}
      />
    </div>
  );
};
