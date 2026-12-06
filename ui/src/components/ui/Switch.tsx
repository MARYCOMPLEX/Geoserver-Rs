import React from 'react';
import * as SwitchPrimitive from '@radix-ui/react-switch';
import { cn } from './utils';

export interface SwitchProps
  extends React.ComponentPropsWithoutRef<typeof SwitchPrimitive.Root> {
  label?: string;
  description?: string;
}

export const Switch = React.forwardRef<
  React.ElementRef<typeof SwitchPrimitive.Root>,
  SwitchProps
>(({ className, label, description, id, ...props }, ref) => {
  const generatedId = React.useId();
  const controlId = id ?? generatedId;

  const toggle = (
    <SwitchPrimitive.Root
      ref={ref}
      id={controlId}
      className={cn(
        'peer inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border border-border-default p-0.5',
        'bg-bg-active/90 transition-all duration-150 hover:border-border-strong',
        'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
        'disabled:cursor-not-allowed disabled:opacity-50',
        'data-[state=checked]:bg-accent data-[state=checked]:border-accent',
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        className={cn(
          'pointer-events-none block h-3.5 w-3.5 rounded-full shadow-sm transition-transform duration-150',
          'bg-bg-surface dark:bg-text-secondary data-[state=checked]:bg-text-inverse',
          'translate-x-0 data-[state=checked]:translate-x-4',
        )}
      />
    </SwitchPrimitive.Root>
  );

  if (!label && !description) return toggle;

  return (
    <div className={cn('flex justify-between gap-3', description ? 'items-start' : 'items-center')}>
      <div className="min-w-0">
        {label && (
          <label
            htmlFor={controlId}
            className="text-sm font-medium text-text-primary cursor-pointer block leading-snug"
          >
            {label}
          </label>
        )}
        {description && (
          <p className="text-xs text-text-secondary mt-1 leading-relaxed">{description}</p>
        )}
      </div>
      {toggle}
    </div>
  );
});
Switch.displayName = 'Switch';
