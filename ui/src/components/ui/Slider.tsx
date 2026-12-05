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
            <span className="font-mono text-[11px] text-text-muted tabular-nums">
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
          'relative flex w-full touch-none select-none items-center h-4 cursor-pointer',
          className,
        )}
        {...props}
      >
        <SliderPrimitive.Track className="relative h-1.5 w-full grow overflow-hidden rounded-full bg-bg-active">
          <SliderPrimitive.Range className="absolute h-full bg-accent" />
        </SliderPrimitive.Track>
        {Array.from({ length: thumbCount }).map((_, idx) => (
          <SliderPrimitive.Thumb
            key={idx}
            className={cn(
              'block h-3.5 w-3.5 rounded-full border-2 border-accent bg-bg-surface shadow-xs',
              'transition-transform hover:scale-110 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60',
              'disabled:pointer-events-none disabled:opacity-50',
            )}
          />
        ))}
      </SliderPrimitive.Root>
    </div>
  );
});
Slider.displayName = 'Slider';
