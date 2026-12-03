import './style.scss';
import clsx from 'clsx';
import { Reorder, useDragControls } from 'motion/react';
import { type RefObject, useState } from 'react';
import { m } from '../../../../../../paraglide/messages';
import { CheckboxIndicator } from '../../../../../defguard-ui/components/CheckboxIndicator/CheckboxIndicator';
import { Icon } from '../../../../../defguard-ui/components/Icon/Icon';
import { TooltipContent } from '../../../../../defguard-ui/providers/tooltip/TooltipContent';
import { TooltipProvider } from '../../../../../defguard-ui/providers/tooltip/TooltipContext';
import { TooltipTrigger } from '../../../../../defguard-ui/providers/tooltip/TooltipTrigger';
import { ThemeVariable } from '../../../../../defguard-ui/types';
import { isPresent } from '../../../../../defguard-ui/utils/isPresent';
import {
  type TableSettingsColumn,
  TableSettingsColumnLock,
  type TableSettingsColumnLockValue,
} from '../../types';

type Props = {
  column: TableSettingsColumn;
  dragConstraints: RefObject<HTMLUListElement | null>;
  lock: TableSettingsColumnLockValue | null;
  onToggle: () => void;
  onDragEnd: () => void;
};

const getLockMessage = (lock: TableSettingsColumnLockValue) => {
  switch (lock) {
    case TableSettingsColumnLock.LastVisible:
      return m.cmp_table_settings_last_visible();
    case TableSettingsColumnLock.NotHideable:
      return m.cmp_table_settings_not_hideable();
  }
};

export const ColumnItem = ({
  column,
  dragConstraints,
  lock,
  onToggle,
  onDragEnd,
}: Props) => {
  const dragControls = useDragControls();
  const [dragging, setDragging] = useState(false);
  const locked = isPresent(lock);

  return (
    <Reorder.Item
      value={column.id}
      dragListener={false}
      dragControls={dragControls}
      dragConstraints={dragConstraints}
      dragElastic={false}
      layout="position"
      onDragStart={() => {
        setDragging(true);
      }}
      onDragEnd={() => {
        setDragging(false);
        onDragEnd();
      }}
      className={clsx('column-item', { dragging })}
      data-testid={`table-settings-column-${column.id}`}
    >
      <button
        type="button"
        className="drag-button"
        aria-label={m.cmp_table_settings_reorder({ name: column.label })}
        onPointerDown={(event) => dragControls.start(event)}
      >
        <Icon icon="dnd" size={20} staticColor={ThemeVariable.FgDisabledLight} />
      </button>
      <TooltipProvider disabled={!locked || dragging}>
        <TooltipTrigger>
          {/* aria-disabled instead of disabled, a disabled button swallows the hover and focus the tooltip needs */}
          <button
            type="button"
            className={clsx('toggle', { disabled: locked })}
            aria-pressed={column.visible}
            aria-disabled={locked}
            onClick={() => {
              if (!locked) onToggle();
            }}
          >
            <CheckboxIndicator active={column.visible} disabled={locked} />
            <span className="label">{column.label}</span>
          </button>
        </TooltipTrigger>
        {locked && (
          <TooltipContent>
            <p>{getLockMessage(lock)}</p>
          </TooltipContent>
        )}
      </TooltipProvider>
    </Reorder.Item>
  );
};
