import React from 'react';
import { cn } from './utils';

export interface CardProps extends React.HTMLAttributes<HTMLDivElement> {
  elevated?: boolean;
}

export function Card({ className, elevated = false, ...props }: CardProps) {
  return (
    <div
      className={cn(
        'rounded-xl border border-border-subtle bg-bg-surface text-text-primary shadow-xs transition-colors',
        elevated && 'gs-card-elevated',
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
        'flex items-center justify-between gap-3 px-5 py-4 border-b border-border-subtle',
        className,
      )}
      {...props}
    />
  );
}

export function CardTitle({ className, ...props }: React.HTMLAttributes<HTMLHeadingElement>) {
  return (
    <h3
      className={cn('text-[15px] font-semibold tracking-tight text-text-primary leading-snug', className)}
      {...props}
    />
  );
}

export function CardDescription({ className, ...props }: React.HTMLAttributes<HTMLParagraphElement>) {
  return <p className={cn('text-[13px] text-text-secondary leading-relaxed', className)} {...props} />;
}

export function CardContent({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cn('p-5', className)} {...props} />;
}

export function CardFooter({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        'flex items-center justify-end gap-2.5 px-5 py-3.5 border-t border-border-subtle bg-bg-panel/60 rounded-b-xl',
        className,
      )}
      {...props}
    />
  );
}

export type StatCardTone = 'accent' | 'ok' | 'warn' | 'err' | 'sync' | 'info';

export interface StatCardProps {
  label: string;
  value: React.ReactNode;
  sublabel?: React.ReactNode;
  icon?: React.ReactNode;
  trend?: 'up' | 'down' | 'neutral';
  tone?: StatCardTone;
  className?: string;
}

const statToneStyles: Record<
  StatCardTone,
  { dot: string; iconBox: string; sublabel: string }
> = {
  accent: {
    dot: 'bg-accent ring-accent/20',
    iconBox: 'bg-accent-soft text-accent border-accent/25',
    sublabel: 'text-accent',
  },
  ok: {
    dot: 'bg-status-ok ring-status-ok/20',
    iconBox: 'bg-status-ok-soft text-status-ok border-status-ok/25',
    sublabel: 'text-status-ok',
  },
  warn: {
    dot: 'bg-status-warn ring-status-warn/20',
    iconBox: 'bg-status-warn-soft text-status-warn border-status-warn/25',
    sublabel: 'text-status-warn',
  },
  err: {
    dot: 'bg-status-err ring-status-err/20',
    iconBox: 'bg-status-err-soft text-status-err border-status-err/25',
    sublabel: 'text-status-err',
  },
  sync: {
    dot: 'bg-status-sync ring-status-sync/20',
    iconBox: 'bg-status-sync-soft text-status-sync border-status-sync/25',
    sublabel: 'text-status-sync',
  },
  info: {
    dot: 'bg-status-info ring-status-info/20',
    iconBox: 'bg-status-info-soft text-status-info border-status-info/25',
    sublabel: 'text-status-info',
  },
};

export function StatCard({ label, value, sublabel, icon, trend, tone, className }: StatCardProps) {
  const effectiveTone: StatCardTone =
    tone ?? (trend === 'up' ? 'ok' : trend === 'down' ? 'err' : 'accent');
  const styles = statToneStyles[effectiveTone];
  const sublabelColor = tone
    ? styles.sublabel
    : trend === 'up'
      ? 'text-status-ok'
      : trend === 'down'
        ? 'text-status-err'
        : 'text-text-muted';

  return (
    <Card
      className={cn(
        'p-5 flex flex-col justify-between gap-2.5 hover:border-border-default transition-colors',
        className,
      )}
    >
      <div className="flex items-center justify-between gap-3">
        <div className="text-[13px] font-medium text-text-secondary truncate">
          {label}
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {icon ? (
            <div
              className={cn(
                'h-10 w-10 rounded-lg border flex items-center justify-center shrink-0',
                styles.iconBox,
              )}
            >
              {icon}
            </div>
          ) : (
            <span
              aria-hidden="true"
              className={cn('h-2.5 w-2.5 rounded-full ring-4 shrink-0', styles.dot)}
            />
          )}
        </div>
      </div>

      <div className="text-[26px] font-bold tracking-tight leading-tight text-text-primary tabular-nums truncate">
        {value}
      </div>

      {sublabel && (
        <div className={cn('text-xs font-medium mt-1.5 truncate', sublabelColor)}>{sublabel}</div>
      )}
    </Card>
  );
}
