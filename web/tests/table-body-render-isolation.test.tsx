import { act, render } from '@testing-library/react';
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { TableColumns } from '../src/shared/components/table/types';
import { useDgTable } from '../src/shared/defguard-ui/components/table/hooks/useDgTable';
import { TableBody } from '../src/shared/defguard-ui/components/table/TableBody/TableBody';
import { TableCell } from '../src/shared/defguard-ui/components/table/TableCell/TableCell';
import type { DgTable } from '../src/shared/defguard-ui/components/table/tableFeatures';

type Row = { id: string; name: string; email: string };

const data: Row[] = [
  { id: '1', name: 'alice', email: 'alice@example.com' },
  { id: '2', name: 'bob', email: 'bob@example.com' },
];

const cellRender = vi.fn();
const pageRender = vi.fn();
let table: DgTable<Row> | null = null;

const CountingCell = ({ value }: { value: string }) => {
  cellRender();
  return (
    <TableCell>
      <span>{value}</span>
    </TableCell>
  );
};

const columns: TableColumns<Row> = [
  {
    accessorKey: 'name',
    header: 'Name',
    cell: (info) => <CountingCell value={info.getValue()} />,
  },
  {
    accessorKey: 'email',
    header: 'Email',
    cell: (info) => <CountingCell value={info.getValue()} />,
  },
];

const Page = () => {
  pageRender();
  table = useDgTable({
    data,
    columns,
    getRowId: (row) => row.id,
    enableRowSelection: false,
    columnResizeMode: 'onChange',
  });
  return <TableBody table={table} />;
};

const getTable = () => {
  if (!table) throw new Error('table not rendered');
  return table;
};

const firstRowTexts = (container: HTMLElement) =>
  Array.from(
    container.querySelector('.virtual-row')?.querySelectorAll('.table-cell span') ?? [],
    (span) => span.textContent,
  );

const headerTexts = (container: HTMLElement) =>
  Array.from(
    container.querySelectorAll('.table-header .table-cell > span'),
    (span) => span.textContent,
  );

class ObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}

const layoutSizes = { clientWidth: 1000, clientHeight: 800 };

beforeAll(() => {
  vi.stubGlobal('ResizeObserver', ObserverStub);
  vi.stubGlobal('IntersectionObserver', ObserverStub);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  // jsdom has no layout, the virtualizer renders no rows in a zero sized viewport
  for (const [key, value] of Object.entries(layoutSizes)) {
    vi.spyOn(Element.prototype, key as keyof typeof layoutSizes, 'get').mockReturnValue(
      value,
    );
  }
});

afterAll(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

beforeEach(() => {
  cellRender.mockClear();
  pageRender.mockClear();
});

describe('TableBody render isolation', () => {
  it('updates column size vars without rendering the page or the rows', () => {
    const { container } = render(<Page />);
    expect(cellRender).toHaveBeenCalled();
    cellRender.mockClear();
    pageRender.mockClear();

    act(() => {
      getTable().setColumnSizing((prev) => ({ ...prev, email: 321 }));
    });

    const root = container.querySelector<HTMLElement>('.table');
    expect(root?.style.getPropertyValue('--col-email-size')).toBe('321');
    expect(pageRender).not.toHaveBeenCalled();
    expect(cellRender).not.toHaveBeenCalled();
  });

  it('renders cells in column order and skips hidden columns', () => {
    const { container } = render(<Page />);
    expect(firstRowTexts(container)).toEqual(['alice', 'alice@example.com']);

    act(() => {
      getTable().setColumnOrder(['email', 'name']);
    });
    expect(headerTexts(container)).toEqual(['Email', 'Name']);
    expect(firstRowTexts(container)).toEqual(['alice@example.com', 'alice']);

    act(() => {
      getTable().setColumnVisibility({ name: false });
    });
    expect(headerTexts(container)).toEqual(['Email']);
    expect(firstRowTexts(container)).toEqual(['alice@example.com']);
  });
});
