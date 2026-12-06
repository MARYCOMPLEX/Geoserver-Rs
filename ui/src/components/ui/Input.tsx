import React from 'react';
import { X } from 'lucide-react';
import { cn } from './utils';

export interface InputProps extends React.InputHTMLAttributes<HTMLInputElement> {
  leftIcon?: React.ReactNode;
  rightElement?: React.ReactNode;
  clearable?: boolean;
  onClear?: () => void;
  error?: boolean;
  inputSize?: 'sm' | 'md' | 'lg';
}

const inputSizeClasses: Record<'sm' | 'md' | 'lg', string> = {
  sm: 'h-8 text-[13px] px-3',
  md: 'h-9 text-sm px-3.5',
  lg: 'h-10 text-sm px-4',
};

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
      <div
        className={cn(
          'group relative flex items-center w-full rounded-lg bg-bg-input border border-border-default shadow-2xs transition-all',
          'hover:border-border-strong/80',
          'focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/20',
          error &&
            'border-status-err focus-within:border-status-err focus-within:ring-status-err/20',
          props.disabled && 'opacity-50 cursor-not-allowed bg-bg-panel/60',
        )}
      >
        {leftIcon && (
          <span className="pointer-events-none pl-3 flex items-center text-text-muted group-focus-within:text-accent transition-colors shrink-0">
            {leftIcon}
          </span>
        )}
        <input
          ref={ref}
          value={value}
          className={cn(
            'w-full min-w-0 bg-transparent text-text-primary placeholder:text-text-muted outline-none',
            'disabled:cursor-not-allowed',
            inputSizeClasses[inputSize],
            leftIcon && 'pl-2',
            (rightElement || showClear) && 'pr-2',
            className,
          )}
          {...props}
        />
        {showClear && (
          <button
            type="button"
            onClick={onClear}
            aria-label="Clear"
            className="mr-1.5 text-text-muted hover:text-text-primary hover:bg-bg-hover p-1 rounded-md transition-colors cursor-pointer shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        )}
        {!showClear && rightElement && (
          <span className="pr-2.5 flex items-center shrink-0">{rightElement}</span>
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
        'w-full min-h-[88px] rounded-lg bg-bg-input px-3.5 py-2.5 text-sm leading-relaxed text-text-primary placeholder:text-text-muted',
        'border border-border-default shadow-2xs transition-all resize-y hover:border-border-strong/80',
        'focus:outline-none focus:border-accent focus:ring-2 focus:ring-accent/20',
        'disabled:opacity-50 disabled:cursor-not-allowed disabled:bg-bg-panel/60',
        error && 'border-status-err focus:border-status-err focus:ring-status-err/20',
        className,
      )}
      {...props}
    />
  ),
);
Textarea.displayName = 'Textarea';
