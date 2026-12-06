import React, { useRef, useState } from 'react';
import {
  flexRender,
  getCoreRowModel,
  getSortedRowModel,
  useReactTable,
  type ColumnDef,
  type Row,
  type SortingState,
} from '@tanstack/react-table';
import { useVirtualizer } from '@tanstack/react-virtual';
import { ArrowDown, ArrowUp, ArrowUpDown, Loader2 } from 'lucide-react';
import { cn } from './utils';

export type { ColumnDef };

export interface DataTableProps<TData> {
  data: TData[];
  columns: ColumnDef<TData, unknown>[];
  /** Enables TanStack Virtual row virtualization (recommended for 100+ rows / attribute tables). */
  virtualized?: boolean;
  rowHeight?: number;
  maxHeight?: number | string;
  loading?: boolean;
  emptyMessage?: React.ReactNode;
  selectedRowId?: string;
  getRowId?: (row: TData, index: number) => string;
  onRowClick?: (row: TData, index: number) => void;
  onRowDoubleClick?: (row: TData, index: number) => void;
  className?: string;
  compact?: boolean;
}

export function DataTable<TData>({
  data,
  columns,
  virtualized = true,
  rowHeight = 30,
  maxHeight = '100%',
  loading = false,
  emptyMessage = 'No records',
  selectedRowId,
  getRowId,
  onRowClick,
  onRowDoubleClick,
  className,
  compact = true,
}: DataTableProps<TData>) {
  const [sorting, setSorting] = useState<SortingState>([]);
  const scrollRef = useRef<HTMLDivElement>(null);

  const table = useReactTable({
    data,
    columns,
    state: { sorting },
    onSortingChange: setSorting,
    getRowId: getRowId ? (row, idx) => getRowId(row, idx) : undefined,
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
  });

  const { rows } = table.getRowModel();

  const rowVirtualizer = useVirtualizer({
    count: virtualized ? rows.length : 0,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 12,
    enabled: virtualized,
  });

  const virtualRows = virtualized ? rowVirtualizer.getVirtualItems() : [];
  const paddingTop = virtualized && virtualRows.length > 0 ? (virtualRows[0]?.start ?? 0) : 0;
  const paddingBottom =
    virtualized && virtualRows.length > 0
      ? rowVirtualizer.getTotalSize() - (virtualRows[virtualRows.length - 1]?.end ?? 0)
      : 0;

  const renderRow = (row: Row<TData>, index: number) => {
    const isSelected = selectedRowId !== undefined && row.id === selectedRowId;
    return (
      <tr
        key={row.id}
        onClick={() => onRowClick?.(row.original, index)}
        onDoubleClick={() => onRowDoubleClick?.(row.original, index)}
        style={virtualized ? { height: rowHeight } : undefined}
        className={cn(
          'border-b border-border-subtle/70 last:border-b-0 transition-colors',
          onRowClick && 'cursor-pointer',
          isSelected ? 'bg-accent-soft text-text-primary' : 'hover:bg-bg-hover/70',
        )}
      >
        {row.getVisibleCells().map((cell) => (
          <td
            key={cell.id}
            className={cn(
              'truncate max-w-[320px] tabular-nums',
              isSelected ? 'text-text-primary font-medium' : 'text-text-secondary',
              compact ? 'px-3 py-1.5 text-xs' : 'px-3.5 py-2.5 text-[13px]',
            )}
          >
            {flexRender(cell.column.columnDef.cell, cell.getContext())}
          </td>
        ))}
      </tr>
    );
  };

  return (
    <div
      ref={scrollRef}
      style={{ maxHeight }}
      className={cn(
        'relative w-full overflow-auto rounded-xl border border-border-subtle bg-bg-surface shadow-xs',
        className,
      )}
    >
      <table className="w-full border-collapse text-left">
        <thead className="sticky top-0 z-10 bg-bg-panel/90 backdrop-blur-sm border-b border-border-default">
          {table.getHeaderGroups().map((headerGroup) => (
            <tr key={headerGroup.id}>
              {headerGroup.headers.map((header) => {
                const canSort = header.column.getCanSort();
                const sorted = header.column.getIsSorted();
                return (
                  <th
                    key={header.id}
                    style={{ width: header.getSize() !== 150 ? header.getSize() : undefined }}
                    onClick={canSort ? header.column.getToggleSortingHandler() : undefined}
                    className={cn(
                      'select-none whitespace-nowrap text-[11px] font-semibold text-text-muted uppercase tracking-wider transition-colors',
                      compact ? 'px-3 py-2' : 'px-3.5 py-2.5',
                      canSort && 'cursor-pointer hover:text-text-primary',
                    )}
                  >
                    <div className="inline-flex items-center gap-1">
                      {header.isPlaceholder
                        ? null
                        : flexRender(header.column.columnDef.header, header.getContext())}
                      {canSort && (
                        <span className="text-text-muted/70">
                          {sorted === 'asc' ? (
                            <ArrowUp className="h-3 w-3 text-accent" />
                          ) : sorted === 'desc' ? (
                            <ArrowDown className="h-3 w-3 text-accent" />
                          ) : (
                            <ArrowUpDown className="h-3 w-3 opacity-40" />
                          )}
                        </span>
                      )}
                    </div>
                  </th>
                );
              })}
            </tr>
          ))}
        </thead>

        <tbody>
          {loading && rows.length === 0 ? (
            <tr>
              <td colSpan={columns.length} className="py-10 text-center text-text-muted">
                <div className="inline-flex items-center gap-2 text-xs">
                  <Loader2 className="h-4 w-4 animate-spin text-accent" />
                  <span>Loading...</span>
                </div>
              </td>
            </tr>
          ) : rows.length === 0 ? (
            <tr>
              <td colSpan={columns.length} className="py-10 text-center text-xs text-text-muted">
                {emptyMessage}
              </td>
            </tr>
          ) : virtualized ? (
            <>
              {paddingTop > 0 && (
                <tr>
                  <td colSpan={columns.length} style={{ height: paddingTop }} />
                </tr>
              )}
              {virtualRows.map((vRow) => {
                const row = rows[vRow.index];
                return row ? renderRow(row, vRow.index) : null;
              })}
              {paddingBottom > 0 && (
                <tr>
                  <td colSpan={columns.length} style={{ height: paddingBottom }} />
                </tr>
              )}
            </>
          ) : (
            rows.map((row, idx) => renderRow(row, idx))
          )}
        </tbody>
      </table>
    </div>
  );
}
