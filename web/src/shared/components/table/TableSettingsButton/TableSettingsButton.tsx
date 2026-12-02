import './style.scss';
import clsx from 'clsx';
import { IconButton } from '../../../defguard-ui/components/IconButton/IconButton';
import type { IconButtonProps } from '../../../defguard-ui/components/IconButton/types';

type Props = Pick<IconButtonProps, 'ref' | 'testId' | 'onClick' | 'disabled'> & {
  indicator?: boolean;
  active?: boolean;
  className?: string;
};

export const TableSettingsButton = ({
  ref,
  testId,
  onClick,
  indicator = false,
  active = false,
  disabled = false,
  className,
}: Props) => {
  return (
    <div className={clsx('table-settings-button', className)}>
      <IconButton
        ref={ref}
        testId={testId}
        icon="table-settings"
        variant="outlined"
        className={clsx({ active })}
        disabled={disabled}
        onClick={onClick}
      />
      {indicator && <span className="indicator"></span>}
    </div>
  );
};
