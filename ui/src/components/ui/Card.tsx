import React from 'react';
import { cn } from './utils';

export function Card({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        'rounded-lg border border-border-subtle bg-bg-surface text-text-primary shadow-xs',
        className,
      )}
      {...props}
    />
  );
}

export function CardHeader({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        'flex items-center justify-between gap-2 px-4 py-3 border-b border-border-subtle',
        className,
      )}
      {...props}
    />
  );
}

export function CardTitle({ className, ...props }: React.HTMLAttributes<HTMLHeadingElement>) {
  return (
    <h3
      className={cn('text-[13px] font-semibold tracking-tight text-text-primary', className)}
      {...props}
    />
  );
}

export function CardDescription({ className, ...props }: React.HTMLAttributes<HTMLParagraphElement>) {
  return <p className={cn('text-xs text-text-muted', className)} {...props} />;
}

export function CardContent({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn('p-4', className)} {...props} />;
}

export function CardFooter({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        'flex items-center justify-end gap-2 px-4 py-2.5 border-t border-border-subtle bg-bg-panel/60 rounded-b-lg',
        className,
      )}
      {...props}
    />
  );
}

export interface StatCardProps {
  label: string;
  value: React.ReactNode;
  sublabel?: React.ReactNode;
  icon?: React.ReactNode;
  trend?: 'up' | 'down' | 'neutral';
  className?: string;
}

export function StatCard({ label, value, sublabel, icon, className }: StatCardProps) {
  return (
    <Card className={cn('p-3.5 flex items-start justify-between gap-3', className)}>
      <div className="min-w-0">
        <div className="text-[11px] font-medium uppercase tracking-wider text-text-muted">
          {label}
        </div>
        <div className="mt-1 text-xl font-semibold text-text-primary tabular-nums truncate">
          {value}
        </div>
        {sublabel && <div className="mt-1 text-[11px] text-text-muted truncate">{sublabel}</div>}
      </div>
      {icon && (
        <div className="h-8 w-8 rounded-md bg-accent-soft text-accent flex items-center justify-center shrink-0">
          {icon}
        </div>
      )}
    </Card>
  );
}
