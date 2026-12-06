import React from 'react';
import { cn } from './utils';

export type BadgeVariant =
  | 'default'
  | 'secondary'
  | 'success'
  | 'warning'
  | 'destructive'
  | 'info'
  | 'sync'
  | 'outline';

export interface BadgeProps extends React.HTMLAttributes<HTMLSpanElement> {
  variant?: BadgeVariant;
  dot?: boolean;
}

const variantClasses: Record<BadgeVariant, string> = {
  default: 'bg-accent-soft text-accent border-accent/35',
  secondary: 'bg-bg-hover text-text-secondary border-border-default',
  success: 'bg-status-ok-soft text-status-ok border-status-ok/35',
  warning: 'bg-status-warn-soft text-status-warn border-status-warn/35',
  destructive: 'bg-status-err-soft text-status-err border-status-err/35',
  info: 'bg-status-info-soft text-status-info border-status-info/35',
  sync: 'bg-status-sync-soft text-status-sync border-status-sync/35',
  outline: 'bg-transparent text-text-secondary border-border-default',
};

const dotClasses: Record<BadgeVariant, string> = {
  default: 'bg-accent',
  secondary: 'bg-text-muted',
  success: 'bg-status-ok',
  warning: 'bg-status-warn',
  destructive: 'bg-status-err',
  info: 'bg-status-info',
  sync: 'bg-status-sync',
  outline: 'bg-text-muted',
};

export function Badge({ className, variant = 'secondary', dot, children, ...props }: BadgeProps) {
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1.5 rounded-full px-2 py-0.5 text-[11px] font-medium leading-tight border select-none whitespace-nowrap transition-colors',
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
