import React from 'react';
import { X } from 'lucide-react';
import { cn } from './utils';

export interface InputProps extends React.InputHTMLAttributes<HTMLInputElement> {
  leftIcon?: React.ReactNode;
  rightElement?: React.ReactNode;
  clearable?: boolean;
  onClear?: () => void;
  error?: boolean;
  inputSize?: 'sm' | 'md';
}

export const Input = React.forwardRef<HTMLInputElement, InputProps>(
  (
    {
      className,
      leftIcon,
      rightElement,
      clearable,
      onClear,
      error,
      inputSize = 'md',
      value,
      ...props
    },
    ref,
  ) => {
    const showClear = clearable && value !== undefined && String(value).length > 0;

    return (
      <div className="relative flex items-center w-full">
        {leftIcon && (
          <span className="pointer-events-none absolute left-2.5 flex items-center text-text-muted">
            {leftIcon}
          </span>
        )}
        <input
          ref={ref}
          value={value}
          className={cn(
            'w-full rounded-md bg-bg-input text-text-primary placeholder:text-text-muted',
            'border border-border-default transition-colors',
            'focus:outline-none focus:border-accent focus:ring-1 focus:ring-accent/50',
            'disabled:opacity-50 disabled:cursor-not-allowed',
            inputSize === 'sm' ? 'h-7 text-xs px-2' : 'h-8 text-[13px] px-2.5',
            leftIcon && (inputSize === 'sm' ? 'pl-7' : 'pl-8'),
            (rightElement || showClear) && 'pr-8',
            error && 'border-status-err focus:border-status-err focus:ring-status-err/40',
            className,
          )}
          {...props}
        />
        {showClear && (
          <button
            type="button"
            onClick={onClear}
            aria-label="Clear"
            className="absolute right-2 text-text-muted hover:text-text-primary p-0.5 rounded cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        )}
        {!showClear && rightElement && (
          <span className="absolute right-2 flex items-center">{rightElement}</span>
        )}
      </div>
    );
  },
);
Input.displayName = 'Input';

export interface TextareaProps extends React.TextareaHTMLAttributes<HTMLTextAreaElement> {
  error?: boolean;
}

export const Textarea = React.forwardRef<HTMLTextAreaElement, TextareaProps>(
  ({ className, error, ...props }, ref) => (
    <textarea
      ref={ref}
      className={cn(
        'w-full min-h-[72px] rounded-md bg-bg-input px-2.5 py-2 text-[13px] text-text-primary placeholder:text-text-muted',
        'border border-border-default transition-colors resize-y',
        'focus:outline-none focus:border-accent focus:ring-1 focus:ring-accent/50',
        'disabled:opacity-50 disabled:cursor-not-allowed',
        error && 'border-status-err focus:border-status-err focus:ring-status-err/40',
        className,
      )}
      {...props}
    />
  ),
);
Textarea.displayName = 'Textarea';
