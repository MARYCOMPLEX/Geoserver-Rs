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
        'peer inline-flex h-4.5 w-8 shrink-0 cursor-pointer items-center rounded-full border border-border-default',
        'bg-bg-input transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60',
        'disabled:cursor-not-allowed disabled:opacity-50 data-[state=checked]:bg-accent data-[state=checked]:border-accent',
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        className={cn(
          'pointer-events-none block h-3.5 w-3.5 rounded-full bg-white shadow-xs transition-transform',
          'translate-x-0.5 data-[state=checked]:translate-x-3.5',
        )}
      />
    </SwitchPrimitive.Root>
  );

  if (!label && !description) return toggle;

  return (
    <div className="flex items-start justify-between gap-3">
      <div className="min-w-0">
        {label && (
          <label
            htmlFor={controlId}
            className="text-[13px] font-medium text-text-primary cursor-pointer block"
          >
            {label}
          </label>
        )}
        {description && <p className="text-[11px] text-text-muted mt-0.5">{description}</p>}
      </div>
      {toggle}
    </div>
  );
});
Switch.displayName = 'Switch';
