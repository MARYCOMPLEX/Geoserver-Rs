import React from 'react';
import { AlertCircle, AlertTriangle, CheckCircle2, Info, X } from 'lucide-react';
import { useToastStore, type ToastVariant } from '@/store/toastStore';
import { cn } from './utils';

const iconMap: Record<ToastVariant, React.ReactNode> = {
  info: <Info className="h-4 w-4 text-status-info shrink-0" />,
  success: <CheckCircle2 className="h-4 w-4 text-status-ok shrink-0" />,
  warning: <AlertTriangle className="h-4 w-4 text-status-warn shrink-0" />,
  error: <AlertCircle className="h-4 w-4 text-status-err shrink-0" />,
};

const iconBgMap: Record<ToastVariant, string> = {
  info: 'bg-status-info-soft border-status-info/25',
  success: 'bg-status-ok-soft border-status-ok/25',
  warning: 'bg-status-warn-soft border-status-warn/25',
  error: 'bg-status-err-soft border-status-err/25',
};

const borderMap: Record<ToastVariant, string> = {
  info: 'border-l-status-info',
  success: 'border-l-status-ok',
  warning: 'border-l-status-warn',
  error: 'border-l-status-err',
};

export function Toaster() {
  const toasts = useToastStore((s) => s.toasts);
  const dismiss = useToastStore((s) => s.dismiss);

  if (toasts.length === 0) return null;

  return (
    <div
      aria-live="polite"
      className="fixed bottom-9 right-4 z-[60] flex flex-col gap-2.5 w-[372px] max-w-[calc(100vw-2rem)] pointer-events-none"
    >
      {toasts.map((item) => (
        <div
          key={item.id}
          role="status"
          className={cn(
            'pointer-events-auto flex items-start gap-3 rounded-xl border border-border-default border-l-3',
            'bg-bg-elevated/95 backdrop-blur-md p-3.5 text-text-primary shadow-xl transition-all',
            borderMap[item.variant],
          )}
        >
          <div
            className={cn(
              'mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border',
              iconBgMap[item.variant],
            )}
          >
            {iconMap[item.variant]}
          </div>
          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold text-text-primary leading-snug">{item.title}</div>
            {item.description && (
              <div className="mt-0.5 text-[11px] text-text-secondary break-words leading-relaxed">
                {item.description}
              </div>
            )}
            {(item.code || item.requestId) && (
              <div className="mt-1.5 flex flex-wrap items-center gap-1.5 font-mono text-[10px] text-text-muted">
                {item.code && (
                  <span className="rounded-md bg-bg-panel border border-border-subtle px-1.5 py-0.5">
                    {item.code}
                  </span>
                )}
                {item.requestId && (
                  <span className="rounded-md bg-bg-panel border border-border-subtle px-1.5 py-0.5">
                    req:{item.requestId.slice(0, 8)}
                  </span>
                )}
              </div>
            )}
          </div>
          <button
            type="button"
            onClick={() => dismiss(item.id)}
            aria-label="Dismiss"
            className="text-text-muted hover:text-text-primary hover:bg-bg-hover p-1 rounded-lg transition-colors cursor-pointer shrink-0"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
