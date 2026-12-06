import React from 'react';
import * as SliderPrimitive from '@radix-ui/react-slider';
import { cn } from './utils';

export interface SliderProps
  extends React.ComponentPropsWithoutRef<typeof SliderPrimitive.Root> {
  label?: string;
  formatValue?: (val: number) => string;
  showValue?: boolean;
}

export const Slider = React.forwardRef<
  React.ElementRef<typeof SliderPrimitive.Root>,
  SliderProps
>(({ className, label, formatValue, showValue = true, value, defaultValue, ...props }, ref) => {
  const current = value ?? defaultValue ?? [0];
  const thumbCount = Math.max(1, current.length);

  return (
    <div className="w-full space-y-1.5">
      {(label || showValue) && (
        <div className="flex items-center justify-between text-xs">
          {label ? <span className="text-text-secondary font-medium">{label}</span> : <span />}
          {showValue && (
            <span className="font-mono text-[11px] font-medium text-text-secondary tabular-nums bg-bg-panel px-1.5 py-0.5 rounded-md border border-border-subtle">
              {current.map((v) => (formatValue ? formatValue(v) : String(v))).join(' – ')}
            </span>
          )}
        </div>
      )}
      <SliderPrimitive.Root
        ref={ref}
        value={value}
        defaultValue={defaultValue}
        className={cn(
          'relative flex w-full touch-none select-none items-center h-5 cursor-pointer',
          className,
        )}
        {...props}
      >
        <SliderPrimitive.Track className="relative h-1.5 w-full grow overflow-hidden rounded-full bg-bg-active border border-border-subtle/70">
          <SliderPrimitive.Range className="absolute h-full rounded-full bg-accent" />
        </SliderPrimitive.Track>
        {Array.from({ length: thumbCount }).map((_, idx) => (
          <SliderPrimitive.Thumb
            key={idx}
            className={cn(
              'block h-4 w-4 rounded-full border-2 border-accent bg-bg-surface shadow-sm',
              'transition-all hover:scale-110 hover:ring-4 hover:ring-accent/20',
              'focus-visible:outline-none focus-visible:ring-4 focus-visible:ring-accent/25',
              'disabled:pointer-events-none disabled:opacity-50',
            )}
          />
        ))}
      </SliderPrimitive.Root>
    </div>
  );
});
Slider.displayName = 'Slider';
