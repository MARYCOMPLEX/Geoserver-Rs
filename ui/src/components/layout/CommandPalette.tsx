import React, { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import { ArrowRight, Globe, Moon, Search, Server, Sun } from 'lucide-react';
import { STUDIO_ROUTES } from '@/router/routes';
import { useWorkbenchStore } from '@/store/workbenchStore';
import i18n from '@/i18n';
import { Dialog, DialogContent, Input } from '@/components/ui';

interface CommandItem {
  id: string;
  label: string;
  group: string;
  keywords: string;
  icon: React.ReactNode;
  run: () => void;
}

export function CommandPalette() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const open = useWorkbenchStore((s) => s.commandPaletteOpen);
  const setOpen = useWorkbenchStore((s) => s.setCommandPaletteOpen);
  const theme = useWorkbenchStore((s) => s.theme);
  const toggleTheme = useWorkbenchStore((s) => s.toggleTheme);
  const locale = useWorkbenchStore((s) => s.locale);
  const setLocale = useWorkbenchStore((s) => s.setLocale);
  const setRemoteModalOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

  const [query, setQuery] = useState('');

  const commands = useMemo<CommandItem[]>(() => {
    const navCommands: CommandItem[] = STUDIO_ROUTES.filter((r) => r.id !== 'login').map((r) => ({
      id: `route:${r.id}`,
      label: t(r.navKey),
      group: r.group.toUpperCase(),
      keywords: `${r.id} ${r.path} ${t(r.navKey)}`,
      icon: <ArrowRight className="h-3.5 w-3.5 text-accent" />,
      run: () => navigate(r.path),
    }));

    const actionCommands: CommandItem[] = [
      {
        id: 'action:remote',
        label: t('connection.connectRemote'),
        group: 'ACTION',
        keywords: 'remote server connect profile',
        icon: <Server className="h-3.5 w-3.5 text-status-info" />,
        run: () => setRemoteModalOpen(true),
      },
      {
        id: 'action:theme',
        label: t('topbar.toggleTheme'),
        group: 'ACTION',
        keywords: 'theme dark light color mode',
        icon:
          theme === 'dark' ? (
            <Sun className="h-3.5 w-3.5 text-status-warn" />
          ) : (
            <Moon className="h-3.5 w-3.5 text-accent" />
          ),
        run: () => toggleTheme(),
      },
      {
        id: 'action:locale',
        label: t('topbar.toggleLanguage'),
        group: 'ACTION',
        keywords: 'language locale zh en chinese english',
        icon: <Globe className="h-3.5 w-3.5 text-accent" />,
        run: () => {
          const next = locale === 'zh-CN' ? 'en-US' : 'zh-CN';
          setLocale(next);
          void i18n.changeLanguage(next);
        },
      },
    ];

    return [...navCommands, ...actionCommands];
  }, [t, navigate, setRemoteModalOpen, theme, toggleTheme, locale, setLocale]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    return commands.filter(
      (c) => c.label.toLowerCase().includes(q) || c.keywords.toLowerCase().includes(q),
    );
  }, [commands, query]);

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setQuery('');
      }}
    >
      <DialogContent size="md" hideCloseButton className="p-0 overflow-hidden top-[28%]">
        <div className="border-b border-border-subtle p-2.5">
          <Input
            autoFocus
            leftIcon={<Search className="h-4 w-4" />}
            placeholder={`${t('topbar.commandPalette')}...`}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            className="border-transparent bg-transparent focus:border-transparent focus:ring-0"
          />
        </div>
        <div className="max-h-72 overflow-auto p-1.5 space-y-0.5">
          {filtered.length === 0 ? (
            <div className="py-8 text-center text-xs text-text-muted">No matching commands</div>
          ) : (
            filtered.map((cmd) => (
              <button
                key={cmd.id}
                type="button"
                onClick={() => {
                  cmd.run();
                  setOpen(false);
                  setQuery('');
                }}
                className="flex w-full items-center justify-between gap-2 rounded px-2.5 py-2 text-left text-xs text-text-secondary hover:bg-bg-hover hover:text-text-primary cursor-pointer"
              >
                <span className="inline-flex items-center gap-2 truncate">
                  {cmd.icon}
                  <span className="font-medium text-text-primary truncate">{cmd.label}</span>
                </span>
                <span className="font-mono text-[10px] text-text-muted">{cmd.group}</span>
              </button>
            ))
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
