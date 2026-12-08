import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  type TableLayoutController,
  useTableLayout,
} from '../src/shared/components/table/hooks/useTableLayout';
import { useTablePreferencesStore } from '../src/shared/components/table/store/useTablePreferencesStore';
import { useTableSessionStore } from '../src/shared/components/table/store/useTableSessionStore';
import { TableLayout } from '../src/shared/components/table/TableLayout/TableLayout';
import { TableId } from '../src/shared/components/table/tableIds';
import type { TableColumns } from '../src/shared/components/table/types';
import { TableCell } from '../src/shared/defguard-ui/components/table/TableCell/TableCell';

// the drawer resolves its portal and scroll lock targets at import time
vi.hoisted(() => {
  for (const id of ['root', 'modals-root']) {
    const element = document.createElement('div');
    element.id = id;
    document.body.appendChild(element);
  }
});

type Row = { id: string; name: string; email: string; status: string };

const data: Row[] = [
  { id: '1', name: 'alice', email: 'alice@example.com', status: 'ok' },
];

const textCell = (value: string) => (
  <TableCell>
    <span>{value}</span>
  </TableCell>
);

const columns: TableColumns<Row> = [
  { accessorKey: 'name', header: 'Name', cell: (info) => textCell(info.getValue()) },
  { accessorKey: 'email', header: 'Email', cell: (info) => textCell(info.getValue()) },
  { accessorKey: 'status', header: 'Status', cell: (info) => textCell(info.getValue()) },
];

let layout: TableLayoutController<Row> | null = null;

const getLayout = () => {
  if (!layout) throw new Error('table not rendered');
  return layout;
};

const Page = () => {
  layout = useTableLayout({
    id: TableId.Users,
    data,
    columns,
    getRowId: (row) => row.id,
  });
  return <TableLayout layout={layout} title="Users" />;
};

const SearchPage = () => {
  layout = useTableLayout({
    id: TableId.Users,
    data,
    columns,
    search: true,
    getRowId: (row) => row.id,
  });
  return <TableLayout layout={layout} title="Users" />;
};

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
  for (const [key, value] of Object.entries(layoutSizes)) {
    vi.spyOn(Element.prototype, key as keyof typeof layoutSizes, 'get').mockReturnValue(
      value,
    );
  }
});

beforeEach(() => {
  useTablePreferencesStore.setState({ tables: {} });
  useTableSessionStore.getState().clear();
});

afterAll(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const headerTexts = (container: HTMLElement) =>
  Array.from(
    container.querySelectorAll('.table-header .table-cell > span'),
    (span) => span.textContent,
  );

const toggleButton = (id: string) =>
  within(screen.getByTestId(`table-settings-column-${id}`))
    .getAllByRole('button')
    .find((button) => button.hasAttribute('aria-pressed')) as HTMLElement;

const openSettings = () => {
  act(() => {
    fireEvent.click(screen.getByTestId('table-settings'));
  });
};

describe('table settings', () => {
  it('shows default columns after reset and keeps them on the next edit', () => {
    const { container } = render(<Page />);
    openSettings();

    act(() => {
      fireEvent.click(toggleButton('email'));
    });
    expect(headerTexts(container)).not.toContain('Email');

    act(() => {
      fireEvent.click(screen.getByTestId('table-settings-reset'));
    });
    expect(headerTexts(container)).toContain('Email');
    expect(toggleButton('email')).toHaveAttribute('aria-pressed', 'true');

    act(() => {
      fireEvent.click(toggleButton('status'));
    });
    expect(headerTexts(container)).toEqual(['Name', 'Email']);
  });

  it('clears the filter of a column when it gets hidden', () => {
    render(<Page />);
    act(() => {
      getLayout().state.setColumnFilters([
        { id: 'email', value: ['alice@example.com'] },
        { id: 'status', value: ['ok'] },
      ]);
    });
    openSettings();

    act(() => {
      fireEvent.click(toggleButton('email'));
    });
    expect(getLayout().state.columnFilters).toEqual([{ id: 'status', value: ['ok'] }]);
  });

  it('restores hidden columns and their order after a remount', () => {
    const first = render(<Page />);
    openSettings();
    act(() => {
      fireEvent.click(toggleButton('email'));
    });
    act(() => {
      getLayout().table.setColumnOrder(['status', 'name', 'email']);
    });
    first.unmount();

    const { container } = render(<Page />);
    expect(headerTexts(container)).toEqual(['Status', 'Name']);
    expect(useTablePreferencesStore.getState().tables[TableId.Users]).toMatchObject({
      order: ['status', 'name', 'email'],
      visibility: { email: false },
    });
  });

  it('restores search and filters of the session after a remount', () => {
    const first = render(<Page />);
    act(() => {
      getLayout().state.setSearch('ali');
      getLayout().state.setColumnFilters([{ id: 'status', value: ['ok'] }]);
    });
    first.unmount();

    render(<Page />);
    expect(getLayout().state.search).toBe('ali');
    expect(getLayout().state.columnFilters).toEqual([{ id: 'status', value: ['ok'] }]);
  });

  it('shows the restored search in the search input', () => {
    const first = render(<SearchPage />);
    act(() => {
      getLayout().state.setSearch('ali');
    });
    first.unmount();

    render(<SearchPage />);
    expect(screen.getByRole('textbox')).toHaveValue('ali');
    expect(getLayout().state.search).toBe('ali');
  });
});
