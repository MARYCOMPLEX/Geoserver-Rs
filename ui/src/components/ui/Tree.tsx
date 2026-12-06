import React, { useMemo, useState } from 'react';
import { ChevronDown, ChevronRight, Loader2 } from 'lucide-react';
import { cn } from './utils';

export interface TreeNodeData<TMeta = unknown> {
  id: string;
  label: string;
  sublabel?: string;
  icon?: React.ReactNode;
  badge?: React.ReactNode;
  actions?: React.ReactNode;
  children?: TreeNodeData<TMeta>[];
  hasChildren?: boolean;
  loading?: boolean;
  disabled?: boolean;
  meta?: TMeta;
}

export interface TreeProps<TMeta = unknown> {
  nodes: TreeNodeData<TMeta>[];
  selectedId?: string | null;
  defaultExpandedIds?: string[];
  expandedIds?: Set<string>;
  onToggleExpand?: (node: TreeNodeData<TMeta>, nextExpanded: boolean) => void;
  onSelect?: (node: TreeNodeData<TMeta>) => void;
  onDoubleClick?: (node: TreeNodeData<TMeta>) => void;
  filterText?: string;
  emptyMessage?: React.ReactNode;
  className?: string;
}

function filterTreeNodes<TMeta>(
  nodes: TreeNodeData<TMeta>[],
  query: string,
): TreeNodeData<TMeta>[] {
  const q = query.trim().toLowerCase();
  if (!q) return nodes;

  const out: TreeNodeData<TMeta>[] = [];
  for (const node of nodes) {
    const selfMatch =
      node.label.toLowerCase().includes(q) ||
      (node.sublabel?.toLowerCase().includes(q) ?? false);
    const filteredChildren = node.children ? filterTreeNodes(node.children, q) : undefined;
    if (selfMatch || (filteredChildren && filteredChildren.length > 0)) {
      out.push({
        ...node,
        children: selfMatch ? node.children : filteredChildren,
      });
    }
  }
  return out;
}

export function Tree<TMeta = unknown>({
  nodes,
  selectedId,
  defaultExpandedIds = [],
  expandedIds: controlledExpanded,
  onToggleExpand,
  onSelect,
  onDoubleClick,
  filterText = '',
  emptyMessage = 'No matching items',
  className,
}: TreeProps<TMeta>) {
  const [internalExpanded, setInternalExpanded] = useState<Set<string>>(
    () => new Set(defaultExpandedIds),
  );
  const expanded = controlledExpanded ?? internalExpanded;
  const isFiltering = filterText.trim().length > 0;

  const visibleNodes = useMemo(
    () => filterTreeNodes(nodes, filterText),
    [nodes, filterText],
  );

  const toggle = (node: TreeNodeData<TMeta>) => {
    const nextExpanded = !expanded.has(node.id);
    if (!controlledExpanded) {
      setInternalExpanded((prev) => {
        const next = new Set(prev);
        if (nextExpanded) next.add(node.id);
        else next.delete(node.id);
        return next;
      });
    }
    onToggleExpand?.(node, nextExpanded);
  };

  const renderBranch = (items: TreeNodeData<TMeta>[], depth: number): React.ReactNode =>
    items.map((node) => {
      const expandable = Boolean(node.hasChildren || (node.children && node.children.length > 0));
      const isExpanded = isFiltering || expanded.has(node.id);
      const isSelected = selectedId === node.id;

      return (
        <div key={node.id} role="treeitem" aria-expanded={expandable ? isExpanded : undefined}>
          <div
            onClick={() => {
              if (!node.disabled) onSelect?.(node);
            }}
            onDoubleClick={() => {
              if (!node.disabled) {
                if (expandable) toggle(node);
                onDoubleClick?.(node);
              }
            }}
            style={{ paddingLeft: `${depth * 14 + 6}px` }}
            className={cn(
              'group flex items-center gap-1.5 pr-2 py-1.5 rounded-lg border text-xs transition-colors select-none',
              node.disabled ? 'opacity-45 cursor-not-allowed' : 'cursor-pointer',
              isSelected
                ? 'bg-accent-soft text-accent border-accent/30 font-medium'
                : 'border-transparent text-text-secondary hover:bg-bg-hover hover:text-text-primary',
            )}
          >
            <button
              type="button"
              aria-label={isExpanded ? 'Collapse' : 'Expand'}
              onClick={(e) => {
                e.stopPropagation();
                if (expandable) toggle(node);
              }}
              className={cn(
                'flex h-4 w-4 shrink-0 items-center justify-center rounded-md transition-colors',
                isSelected
                  ? 'text-accent/80 hover:text-accent hover:bg-accent/15'
                  : 'text-text-muted hover:text-text-primary hover:bg-bg-active/60',
                !expandable && 'invisible pointer-events-none',
              )}
            >
              {node.loading ? (
                <Loader2 className="h-3 w-3 animate-spin text-accent" />
              ) : isExpanded ? (
                <ChevronDown className="h-3.5 w-3.5" />
              ) : (
                <ChevronRight className="h-3.5 w-3.5" />
              )}
            </button>

            {node.icon && <span className="shrink-0 flex items-center">{node.icon}</span>}

            <span
              className="truncate flex-1"
              title={node.sublabel ? `${node.label} — ${node.sublabel}` : node.label}
            >
              {node.label}
            </span>

            {node.badge && <span className="shrink-0">{node.badge}</span>}

            {node.actions && (
              <span
                onClick={(e) => e.stopPropagation()}
                className="shrink-0 opacity-0 group-hover:opacity-100 transition-opacity flex items-center gap-0.5"
              >
                {node.actions}
              </span>
            )}
          </div>

          {expandable && isExpanded && node.children && node.children.length > 0 && (
            <div role="group">{renderBranch(node.children, depth + 1)}</div>
          )}
        </div>
      );
    });

  return (
    <div role="tree" className={cn('space-y-0.5', className)}>
      {visibleNodes.length === 0 ? (
        <div className="px-3 py-6 text-center text-xs text-text-muted">{emptyMessage}</div>
      ) : (
        renderBranch(visibleNodes, 0)
      )}
    </div>
  );
}
