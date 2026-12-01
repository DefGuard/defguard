import './style.scss';
import clsx from 'clsx';
import { Reorder, useDragControls } from 'motion/react';
import { type RefObject, useState } from 'react';
import { m } from '../../../../../../paraglide/messages';
import { CheckboxIndicator } from '../../../../../defguard-ui/components/CheckboxIndicator/CheckboxIndicator';
import { Icon } from '../../../../../defguard-ui/components/Icon/Icon';
import type { TableSettingsColumn } from '../../types';

type Props = {
  column: TableSettingsColumn;
  dragConstraints: RefObject<HTMLUListElement | null>;
  onToggle: () => void;
};

export const ColumnItem = ({ column, dragConstraints, onToggle }: Props) => {
  const dragControls = useDragControls();
  const [dragging, setDragging] = useState(false);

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
        <Icon icon="dnd" size={20} />
      </button>
      <button
        type="button"
        className="toggle"
        aria-pressed={column.visible}
        onClick={onToggle}
      >
        <CheckboxIndicator active={column.visible} />
        <span className="label">{column.label}</span>
      </button>
    </Reorder.Item>
  );
};
