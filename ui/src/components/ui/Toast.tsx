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
      className="fixed bottom-9 right-4 z-[60] flex flex-col gap-2 w-[360px] max-w-[calc(100vw-2rem)] pointer-events-none"
    >
      {toasts.map((item) => (
        <div
          key={item.id}
          role="status"
          className={cn(
            'pointer-events-auto flex items-start gap-2.5 rounded-md border border-border-default border-l-3',
            'bg-bg-elevated p-3 text-text-primary shadow-xl',
            borderMap[item.variant],
          )}
        >
          <div className="mt-0.5">{iconMap[item.variant]}</div>
          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold text-text-primary leading-snug">{item.title}</div>
            {item.description && (
              <div className="mt-0.5 text-[11px] text-text-secondary break-words leading-relaxed">
                {item.description}
              </div>
            )}
            {(item.code || item.requestId) && (
              <div className="mt-1 flex items-center gap-2 font-mono text-[10px] text-text-muted">
                {item.code && <span>{item.code}</span>}
                {item.requestId && <span>req:{item.requestId.slice(0, 8)}</span>}
              </div>
            )}
          </div>
          <button
            type="button"
            onClick={() => dismiss(item.id)}
            aria-label="Dismiss"
            className="text-text-muted hover:text-text-primary p-0.5 rounded cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      ))}
    </div>
  );
}
