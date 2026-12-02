import './style.scss';
import type { PropsWithChildren } from 'react';

type Props = {
  title: string;
} & PropsWithChildren;

export const TableLayoutTop = ({ title, children }: Props) => {
  return (
    <div className="table-layout-top">
      <p className="title">{title}</p>
      <div className="right">{children}</div>
    </div>
  );
};
