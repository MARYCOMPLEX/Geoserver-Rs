import { useTranslation } from 'react-i18next';
import { Check, ChevronDown, Languages } from 'lucide-react';
import { SUPPORTED_LOCALES, getLocaleMeta } from '@/i18n/locales';
import { useWorkbenchStore } from '@/store/workbenchStore';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
  cn,
} from '@/components/ui';

export interface LocaleSwitcherProps {
  align?: 'start' | 'center' | 'end';
  className?: string;
}

export function LocaleSwitcher({ align = 'end', className }: LocaleSwitcherProps) {
  const { t } = useTranslation();
  const locale = useWorkbenchStore((s) => s.locale);
  const setLocale = useWorkbenchStore((s) => s.setLocale);
  const currentMeta = getLocaleMeta(locale);

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={t('topbar.toggleLanguage')}
          title={t('topbar.toggleLanguage')}
          className={cn(
            'inline-flex h-8 items-center gap-1.5 rounded-full border border-border-default bg-bg-panel px-3 text-[13px] font-medium text-text-primary',
            'hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer shrink-0',
            className,
          )}
        >
          <Languages className="h-3.5 w-3.5 text-accent shrink-0" aria-hidden="true" />
          <span
            className="truncate max-w-[124px]"
            lang={currentMeta.code}
            dir={currentMeta.dir}
          >
            {currentMeta.label}
          </span>
          <ChevronDown className="h-3.5 w-3.5 text-text-muted shrink-0" aria-hidden="true" />
        </button>
      </DropdownMenuTrigger>

      <DropdownMenuContent align={align} className="w-72 sm:w-84 p-1.5">
        <DropdownMenuLabel className="flex items-center justify-between gap-2 text-xs">
          <span>{t('topbar.toggleLanguage')}</span>
          <span className="font-mono text-[10px] font-normal text-text-subtle">
            {currentMeta.code}
          </span>
        </DropdownMenuLabel>

        <div className="max-h-80 overflow-y-auto grid grid-cols-1 sm:grid-cols-2 gap-0.5 pt-0.5">
          {SUPPORTED_LOCALES.map((item) => {
            const isActive = item.code === locale;
            return (
              <DropdownMenuItem
                key={item.code}
                onSelect={() => setLocale(item.code)}
                className={cn(
                  'justify-between gap-2 py-2 px-2.5 text-[13px] border',
                  isActive
                    ? 'bg-accent-soft text-accent font-semibold border-accent/25 focus:bg-accent-soft focus:text-accent'
                    : 'border-transparent text-text-secondary hover:text-text-primary',
                )}
              >
                <div className="min-w-0 flex-1">
                  <div
                    className={cn(
                      'truncate leading-tight',
                      isActive ? 'text-accent' : 'text-text-primary',
                    )}
                    lang={item.code}
                    dir={item.dir}
                  >
                    {item.label}
                  </div>
                  <div className="truncate text-[10.5px] font-normal text-text-muted leading-tight mt-0.5">
                    {item.englishName}
                  </div>
                </div>
                {isActive ? (
                  <Check className="h-3.5 w-3.5 text-accent shrink-0" aria-hidden="true" />
                ) : (
                  <span className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                )}
              </DropdownMenuItem>
            );
          })}
        </div>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
