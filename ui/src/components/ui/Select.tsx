import * as SelectPrimitive from '@radix-ui/react-select';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from './utils';

export interface SelectOption {
  value: string;
  label: string;
  description?: string;
  disabled?: boolean;
}

export interface SelectProps {
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  options: SelectOption[];
  placeholder?: string;
  disabled?: boolean;
  className?: string;
  size?: 'sm' | 'md' | 'lg';
  'aria-label'?: string;
}

const selectSizeClasses: Record<'sm' | 'md' | 'lg', string> = {
  sm: 'h-8 px-3 text-[13px]',
  md: 'h-9 px-3.5 text-sm',
  lg: 'h-10 px-4 text-sm',
};

export function Select({
  value,
  defaultValue,
  onValueChange,
  options,
  placeholder = 'Select...',
  disabled,
  className,
  size = 'md',
  'aria-label': ariaLabel,
}: SelectProps) {
  return (
    <SelectPrimitive.Root
      value={value}
      defaultValue={defaultValue}
      onValueChange={onValueChange}
      disabled={disabled}
    >
      <SelectPrimitive.Trigger
        aria-label={ariaLabel}
        className={cn(
          'group inline-flex w-full min-w-0 items-center justify-between gap-2 overflow-hidden whitespace-nowrap rounded-lg border border-border-default',
          '[&>span]:truncate [&>span]:min-w-0 [&>span]:text-left',
          'bg-bg-input text-text-primary shadow-2xs transition-all cursor-pointer hover:border-border-strong/80',
          'focus:outline-none focus:border-accent focus:ring-2 focus:ring-accent/20',
          'data-[state=open]:border-accent data-[state=open]:ring-2 data-[state=open]:ring-accent/20',
          'disabled:cursor-not-allowed disabled:opacity-50 data-[placeholder]:text-text-muted',
          selectSizeClasses[size],
          className,
        )}
      >
        <SelectPrimitive.Value placeholder={placeholder} />
        <SelectPrimitive.Icon asChild>
          <ChevronDown className="h-4 w-4 text-text-muted shrink-0 transition-transform duration-150 group-data-[state=open]:rotate-180" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          position="popper"
          sideOffset={6}
          className={cn(
            'z-50 max-h-64 min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-xl',
            'border border-border-default bg-bg-elevated/95 backdrop-blur-md text-text-primary shadow-xl',
          )}
        >
          <SelectPrimitive.Viewport className="p-1.5">
            {options.map((opt) => (
              <SelectPrimitive.Item
                key={opt.value}
                value={opt.value}
                disabled={opt.disabled}
                className={cn(
                  'relative flex w-full cursor-pointer select-none items-center rounded-lg px-3 py-2 pr-8 text-sm outline-none transition-colors',
                  'text-text-secondary focus:bg-bg-hover focus:text-text-primary',
                  'data-[state=checked]:bg-accent-soft/60 data-[state=checked]:text-accent data-[state=checked]:font-medium',
                  'data-[disabled]:pointer-events-none data-[disabled]:opacity-40',
                )}
              >
                <div className="min-w-0">
                  <SelectPrimitive.ItemText>{opt.label}</SelectPrimitive.ItemText>
                  {opt.description && (
                    <div className="text-xs text-text-muted font-normal truncate mt-0.5">
                      {opt.description}
                    </div>
                  )}
                </div>
                <SelectPrimitive.ItemIndicator className="absolute right-2.5 flex items-center text-accent">
                  <Check className="h-4 w-4" />
                </SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}
