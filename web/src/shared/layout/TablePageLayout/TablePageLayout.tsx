import './style.scss';
import type { PropsWithChildren } from 'react';

export const TablePageLayout = ({ children }: PropsWithChildren) => {
  return <div className="table-page-layout">{children}</div>;
};
