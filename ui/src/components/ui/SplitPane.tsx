import React, { useCallback, useRef, useState } from 'react';
import { cn } from './utils';

export interface SplitPaneProps {
  direction?: 'horizontal' | 'vertical';
  /** Controlled primary pane size in pixels, or uncontrolled via defaultSize. */
  size?: number;
  defaultSize?: number;
  minSize?: number;
  maxSize?: number;
  /** Which pane is fixed-sized: 'first' (left/top) or 'second' (right/bottom). */
  primary?: 'first' | 'second';
  firstCollapsed?: boolean;
  secondCollapsed?: boolean;
  onSizeChange?: (size: number) => void;
  first: React.ReactNode;
  second: React.ReactNode;
  className?: string;
}

export function SplitPane({
  direction = 'horizontal',
  size: controlledSize,
  defaultSize = 280,
  minSize = 160,
  maxSize = 640,
  primary = 'first',
  firstCollapsed = false,
  secondCollapsed = false,
  onSizeChange,
  first,
  second,
  className,
}: SplitPaneProps) {
  const [uncontrolledSize, setUncontrolledSize] = useState(defaultSize);
  const [dragging, setDragging] = useState(false);
  const currentSize = controlledSize ?? uncontrolledSize;
  const startPosRef = useRef(0);
  const startSizeRef = useRef(currentSize);

  const commitSize = useCallback(
    (next: number) => {
      const clamped = Math.max(minSize, Math.min(maxSize, Math.round(next)));
      if (controlledSize === undefined) {
        setUncontrolledSize(clamped);
      }
      onSizeChange?.(clamped);
    },
    [controlledSize, maxSize, minSize, onSizeChange],
  );

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    startPosRef.current = direction === 'horizontal' ? e.clientX : e.clientY;
    startSizeRef.current = currentSize;
  };

  const onPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    const pos = direction === 'horizontal' ? e.clientX : e.clientY;
    const delta = pos - startPosRef.current;
    const next = primary === 'first' ? startSizeRef.current + delta : startSizeRef.current - delta;
    commitSize(next);
  };

  const onPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    setDragging(false);
    try {
      e.currentTarget.releasePointerCapture(e.pointerId);
    } catch {
      // ignore
    }
  };

  const isHorizontal = direction === 'horizontal';
  const showHandle = !firstCollapsed && !secondCollapsed;

  const firstStyle: React.CSSProperties =
    firstCollapsed
      ? { display: 'none' }
      : primary === 'first'
        ? isHorizontal
          ? { width: currentSize, flexShrink: 0 }
          : { height: currentSize, flexShrink: 0 }
        : { flex: 1, minWidth: 0, minHeight: 0 };

  const secondStyle: React.CSSProperties =
    secondCollapsed
      ? { display: 'none' }
      : primary === 'second'
        ? isHorizontal
          ? { width: currentSize, flexShrink: 0 }
          : { height: currentSize, flexShrink: 0 }
        : { flex: 1, minWidth: 0, minHeight: 0 };

  return (
    <div
      className={cn(
        'flex h-full w-full overflow-hidden',
        isHorizontal ? 'flex-row' : 'flex-col',
        dragging && (isHorizontal ? 'cursor-col-resize select-none' : 'cursor-row-resize select-none'),
        className,
      )}
    >
      <div style={firstStyle} className="overflow-hidden flex flex-col">
        {first}
      </div>

      {showHandle && (
        <div
          role="separator"
          aria-orientation={isHorizontal ? 'vertical' : 'horizontal'}
          tabIndex={0}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={onPointerUp}
          onDoubleClick={() => commitSize(defaultSize)}
          onKeyDown={(e) => {
            const step = e.shiftKey ? 32 : 12;
            if ((isHorizontal && e.key === 'ArrowRight') || (!isHorizontal && e.key === 'ArrowDown')) {
              commitSize(primary === 'first' ? currentSize + step : currentSize - step);
            } else if (
              (isHorizontal && e.key === 'ArrowLeft') ||
              (!isHorizontal && e.key === 'ArrowUp')
            ) {
              commitSize(primary === 'first' ? currentSize - step : currentSize + step);
            }
          }}
          className={cn(
            'group relative shrink-0 flex items-center justify-center bg-border-subtle transition-colors duration-150',
            'hover:bg-accent focus-visible:bg-accent focus-visible:outline-none',
            isHorizontal
              ? 'w-[3px] cursor-col-resize after:absolute after:inset-y-0 after:-inset-x-1 after:content-[""]'
              : 'h-[3px] cursor-row-resize after:absolute after:inset-x-0 after:-inset-y-1 after:content-[""]',
            dragging && 'bg-accent',
          )}
        >
          <span
            aria-hidden="true"
            className={cn(
              'pointer-events-none rounded-full bg-border-strong/70 transition-colors duration-150',
              'group-hover:bg-accent group-focus-visible:bg-accent',
              dragging && 'bg-accent',
              isHorizontal ? 'h-7 w-[2px]' : 'w-7 h-[2px]',
            )}
          />
        </div>
      )}

      <div style={secondStyle} className="overflow-hidden flex flex-col">
        {second}
      </div>
    </div>
  );
}
