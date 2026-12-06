import React from 'react';
import { Loader2 } from 'lucide-react';
import { cn } from './utils';

export type ButtonVariant =
  | 'primary'
  | 'secondary'
  | 'outline'
  | 'ghost'
  | 'destructive'
  | 'warning'
  | 'subtle';
export type ButtonSize = 'xs' | 'sm' | 'md' | 'lg' | 'icon' | 'icon-sm';

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  loading?: boolean;
  leftIcon?: React.ReactNode;
  rightIcon?: React.ReactNode;
}

const variantClasses: Record<ButtonVariant, string> = {
  primary:
    'bg-accent text-text-inverse hover:bg-accent-hover border border-transparent shadow-xs font-medium',
  secondary:
    'bg-bg-elevated text-text-primary hover:bg-bg-hover border border-border-default shadow-2xs font-medium',
  outline:
    'bg-transparent text-text-primary hover:bg-bg-hover hover:border-border-strong border border-border-default font-medium',
  ghost:
    'bg-transparent text-text-secondary hover:text-text-primary hover:bg-bg-hover border border-transparent',
  destructive:
    'bg-status-err text-text-inverse hover:bg-status-err/90 border border-transparent font-medium shadow-xs',
  warning:
    'bg-status-warn text-text-inverse hover:bg-status-warn/90 border border-transparent font-medium shadow-xs',
  subtle:
    'bg-accent-soft text-accent hover:bg-accent/20 border border-accent/30 font-medium',
};

const sizeClasses: Record<ButtonSize, string> = {
  xs: 'h-6 px-2 text-[11px] gap-1 rounded-md',
  sm: 'h-7 px-2.5 text-xs gap-1.5 rounded-lg',
  md: 'h-8 px-3 text-[13px] gap-1.5 rounded-lg',
  lg: 'h-9 px-4 text-sm gap-2 rounded-lg',
  icon: 'h-8 w-8 p-0 rounded-lg',
  'icon-sm': 'h-6 w-6 p-0 rounded-md',
};

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  (
    {
      className,
      variant = 'secondary',
      size = 'md',
      loading = false,
      disabled,
      leftIcon,
      rightIcon,
      children,
      type = 'button',
      ...props
    },
    ref,
  ) => {
    return (
      <button
        ref={ref}
        type={type}
        disabled={disabled || loading}
        className={cn(
          'inline-flex items-center justify-center whitespace-nowrap transition-all duration-150 select-none cursor-pointer active:scale-[0.99]',
          'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/50',
          'disabled:opacity-50 disabled:pointer-events-none disabled:active:scale-100',
          variantClasses[variant],
          sizeClasses[size],
          className,
        )}
        {...props}
      >
        {loading ? (
          <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
        ) : (
          leftIcon && <span className="shrink-0 flex items-center">{leftIcon}</span>
        )}
        {children}
        {rightIcon && !loading && <span className="shrink-0 flex items-center">{rightIcon}</span>}
      </button>
    );
  },
);
Button.displayName = 'Button';
