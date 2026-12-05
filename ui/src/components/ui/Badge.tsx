import React from 'react';
import { cn } from './utils';

export type BadgeVariant =
  | 'default'
  | 'secondary'
  | 'success'
  | 'warning'
  | 'destructive'
  | 'info'
  | 'outline';

export interface BadgeProps extends React.HTMLAttributes<HTMLSpanElement> {
  variant?: BadgeVariant;
  dot?: boolean;
}

const variantClasses: Record<BadgeVariant, string> = {
  default: 'bg-accent-soft text-accent border-accent/30',
  secondary: 'bg-bg-hover text-text-secondary border-border-default',
  success: 'bg-status-ok/15 text-status-ok border-status-ok/30',
  warning: 'bg-status-warn/15 text-status-warn border-status-warn/30',
  destructive: 'bg-status-err/15 text-status-err border-status-err/30',
  info: 'bg-status-info/15 text-status-info border-status-info/30',
  outline: 'bg-transparent text-text-secondary border-border-default',
};

const dotClasses: Record<BadgeVariant, string> = {
  default: 'bg-accent',
  secondary: 'bg-text-muted',
  success: 'bg-status-ok',
  warning: 'bg-status-warn',
  destructive: 'bg-status-err',
  info: 'bg-status-info',
  outline: 'bg-text-muted',
};

export function Badge({ className, variant = 'secondary', dot, children, ...props }: BadgeProps) {
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1.5 rounded px-1.5 py-0.5 text-[11px] font-medium leading-tight border select-none whitespace-nowrap',
        variantClasses[variant],
        className,
      )}
      {...props}
    >
      {dot && <span className={cn('h-1.5 w-1.5 rounded-full shrink-0', dotClasses[variant])} />}
      {children}
    </span>
  );
}
