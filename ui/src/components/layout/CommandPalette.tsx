import React, { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import {
  Activity,
  CloudUpload,
  CornerDownLeft,
  Database,
  FileCode2,
  Folder,
  Globe,
  Grid2x2,
  History,
  Info,
  Layers,
  LayoutDashboard,
  ListChecks,
  Map as MapIcon,
  Moon,
  Palette,
  RefreshCw,
  Search,
  Server,
  ServerCog,
  Settings,
  Shield,
  ShieldCheck,
  Sparkles,
  Sun,
  Terminal,
  Upload,
} from 'lucide-react';
import { apiClient } from '@/api/client';
import { STUDIO_ROUTES, type StudioRouteId } from '@/router/routes';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import { SUPPORTED_LOCALES, getLocaleMeta } from '@/i18n/locales';
import { Badge, Dialog, DialogContent, Input, cn, type BadgeVariant } from '@/components/ui';

type CommandCategory = 'all' | 'layers' | 'styles' | 'cache' | 'sync' | 'nav' | 'action';

interface CommandItem {
  id: string;
  label: string;
  subtitle?: string;
  category: Exclude<CommandCategory, 'all'>;
  keywords: string;
  shortcut?: string;
  icon: React.ReactNode;
  run: () => void;
}

const ROUTE_CATEGORY_MAP: Partial<Record<StudioRouteId, Exclude<CommandCategory, 'all'>>> = {
  map: 'layers',
  workspaces: 'layers',
  stores: 'layers',
  layers: 'layers',
  'layer-groups': 'layers',
  import: 'layers',
  styles: 'styles',
  resources: 'styles',
  'tile-cache': 'cache',
  sync: 'sync',
  migration: 'sync',
  snapshots: 'sync',
  dashboard: 'nav',
  services: 'nav',
  settings: 'nav',
  security: 'nav',
  acl: 'nav',
  tasks: 'nav',
  observability: 'nav',
  demo: 'nav',
  about: 'nav',
};

const ROUTE_ICON_MAP: Partial<Record<StudioRouteId, React.ReactNode>> = {
  dashboard: <LayoutDashboard className="h-3.5 w-3.5 text-accent" />,
  map: <MapIcon className="h-3.5 w-3.5 text-status-ok" />,
  workspaces: <Folder className="h-3.5 w-3.5 text-status-warn" />,
  stores: <Database className="h-3.5 w-3.5 text-status-info" />,
  layers: <Layers className="h-3.5 w-3.5 text-status-ok" />,
  'layer-groups': <Layers className="h-3.5 w-3.5 text-accent" />,
  styles: <Palette className="h-3.5 w-3.5 text-status-sync" />,
  resources: <Sparkles className="h-3.5 w-3.5 text-status-sync" />,
  'tile-cache': <Grid2x2 className="h-3.5 w-3.5 text-status-info" />,
  import: <Upload className="h-3.5 w-3.5 text-accent" />,
  sync: <CloudUpload className="h-3.5 w-3.5 text-status-sync" />,
  migration: <RefreshCw className="h-3.5 w-3.5 text-status-warn" />,
  snapshots: <History className="h-3.5 w-3.5 text-status-sync" />,
  services: <ServerCog className="h-3.5 w-3.5 text-text-secondary" />,
  settings: <Settings className="h-3.5 w-3.5 text-text-secondary" />,
  security: <Shield className="h-3.5 w-3.5 text-status-info" />,
  acl: <ShieldCheck className="h-3.5 w-3.5 text-status-ok" />,
  tasks: <ListChecks className="h-3.5 w-3.5 text-accent" />,
  observability: <Activity className="h-3.5 w-3.5 text-status-ok" />,
  demo: <FileCode2 className="h-3.5 w-3.5 text-accent" />,
  about: <Info className="h-3.5 w-3.5 text-text-muted" />,
};

const CATEGORY_BADGE_VARIANT: Record<Exclude<CommandCategory, 'all'>, BadgeVariant> = {
  layers: 'success',
  styles: 'sync',
  cache: 'info',
  sync: 'sync',
  nav: 'default',
  action: 'warning',
};

const CATEGORY_TABS: readonly { id: CommandCategory; labelKey: string }[] = [
  { id: 'all', labelKey: 'commandPalette.catAll' },
  { id: 'layers', labelKey: 'commandPalette.catLayers' },
  { id: 'styles', labelKey: 'commandPalette.catStyles' },
  { id: 'cache', labelKey: 'commandPalette.catCache' },
  { id: 'sync', labelKey: 'commandPalette.catSync' },
  { id: 'nav', labelKey: 'commandPalette.catNav' },
  { id: 'action', labelKey: 'commandPalette.catAction' },
];

export function CommandPalette() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const open = useWorkbenchStore((s) => s.commandPaletteOpen);
  const setOpen = useWorkbenchStore((s) => s.setCommandPaletteOpen);
  const theme = useWorkbenchStore((s) => s.theme);
  const setTheme = useWorkbenchStore((s) => s.setTheme);
  const locale = useWorkbenchStore((s) => s.locale);
  const setLocale = useWorkbenchStore((s) => s.setLocale);
  const setRemoteModalOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);
  const setBottomDrawerOpen = useWorkbenchStore((s) => s.setBottomDrawerOpen);
  const bottomDrawerOpen = useWorkbenchStore((s) => s.bottomDrawerOpen);

  const [query, setQuery] = useState('');
  const [category, setCategory] = useState<CommandCategory>('all');
  const [activeIndex, setActiveIndex] = useState(0);

  const categoryLabel = (cat: Exclude<CommandCategory, 'all'>): string => {
    switch (cat) {
      case 'layers':
        return t('commandPalette.catLayers');
      case 'styles':
        return t('commandPalette.catStyles');
      case 'cache':
        return t('commandPalette.catCache');
      case 'sync':
        return t('commandPalette.catSync');
      case 'nav':
        return t('commandPalette.catNav');
      case 'action':
        return t('commandPalette.catAction');
    }
  };

  const commands = useMemo<CommandItem[]>(() => {
    const navCommands: CommandItem[] = STUDIO_ROUTES.filter((r) => r.id !== 'login').map((r) => {
      const cat = ROUTE_CATEGORY_MAP[r.id] ?? 'nav';
      return {
        id: `route:${r.id}`,
        label: t(r.navKey),
        subtitle: r.path,
        category: cat,
        keywords: `${r.id} ${r.path} ${r.group} ${cat} ${t(r.navKey)}`,
        icon: ROUTE_ICON_MAP[r.id] ?? <LayoutDashboard className="h-3.5 w-3.5 text-accent" />,
        run: () => navigate(r.path),
      };
    });

    const currentLocaleIdx = SUPPORTED_LOCALES.findIndex((item) => item.code === locale);
    const currentLocaleMeta = getLocaleMeta(locale);
    const nextLocaleMeta =
      SUPPORTED_LOCALES[(currentLocaleIdx + 1) % SUPPORTED_LOCALES.length] ??
      SUPPORTED_LOCALES[0]!;

    const actionCommands: CommandItem[] = [
      {
        id: 'action:remote',
        label: t('connection.connectRemote'),
        subtitle: t('remoteModal.title'),
        category: 'action',
        keywords: 'remote server connect profile cluster instance',
        icon: <Server className="h-3.5 w-3.5 text-status-info" />,
        run: () => setRemoteModalOpen(true),
      },
      {
        id: 'action:theme-dark',
        label: t('theme.switchToDark'),
        subtitle: theme === 'dark' ? t('topbar.activeBadge') : undefined,
        category: 'action',
        keywords: 'theme dark mode night 暗色 深色',
        icon: <Moon className="h-3.5 w-3.5 text-accent" />,
        run: () => setTheme('dark'),
      },
      {
        id: 'action:theme-light',
        label: t('theme.switchToLight'),
        subtitle: theme === 'light' ? t('topbar.activeBadge') : undefined,
        category: 'action',
        keywords: 'theme light mode day 亮色 浅色',
        icon: <Sun className="h-3.5 w-3.5 text-status-warn" />,
        run: () => setTheme('light'),
      },
      {
        id: 'action:locale',
        label: t('topbar.toggleLanguage'),
        subtitle: `${currentLocaleMeta.label} → ${nextLocaleMeta.label}`,
        category: 'action',
        keywords: `language locale i18n ${SUPPORTED_LOCALES.map((item) => `${item.code} ${item.label} ${item.englishName}`).join(' ')}`,
        icon: <Globe className="h-3.5 w-3.5 text-accent" />,
        run: () => setLocale(nextLocaleMeta.code),
      },
      {
        id: 'action:reload-catalog',
        label: t('topbar.reloadCatalog'),
        subtitle: '/api/v1/system/reload',
        category: 'action',
        keywords: 'reload catalog refresh cache 重载目录',
        icon: <RefreshCw className="h-3.5 w-3.5 text-status-ok" />,
        run: () => {
          void apiClient.system.reloadCatalog().then((res) => {
            toast.success(t('topbar.reloadCatalog'), `rev ${res.revision}`);
          });
        },
      },
      {
        id: 'action:drawer',
        label: t('topbar.toggleDrawer'),
        subtitle: t('drawer.diagnosticsLabel'),
        category: 'action',
        keywords: 'diagnostics logs attributes waterfall drawer 诊断台',
        icon: <Terminal className="h-3.5 w-3.5 text-text-secondary" />,
        run: () => setBottomDrawerOpen(!bottomDrawerOpen),
      },
    ];

    return [...navCommands, ...actionCommands];
  }, [
    t,
    navigate,
    setRemoteModalOpen,
    theme,
    setTheme,
    locale,
    setLocale,
    setBottomDrawerOpen,
    bottomDrawerOpen,
  ]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return commands.filter((c) => {
      if (category !== 'all' && c.category !== category) return false;
      if (!q) return true;
      return (
        c.label.toLowerCase().includes(q) ||
        c.keywords.toLowerCase().includes(q) ||
        (c.subtitle?.toLowerCase().includes(q) ?? false)
      );
    });
  }, [commands, query, category]);

  const safeActiveIndex = filtered.length === 0 ? 0 : Math.min(activeIndex, filtered.length - 1);

  const executeCommand = (cmd: CommandItem) => {
    cmd.run();
    setOpen(false);
    setQuery('');
    setCategory('all');
    setActiveIndex(0);
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (filtered.length === 0) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      setActiveIndex((prev) => (prev + 1) % filtered.length);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      setActiveIndex((prev) => (prev - 1 + filtered.length) % filtered.length);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const target = filtered[safeActiveIndex];
      if (target) executeCommand(target);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) {
          setQuery('');
          setCategory('all');
          setActiveIndex(0);
        }
      }}
    >
      <DialogContent
        size="md"
        hideCloseButton
        className="p-0 overflow-hidden top-[24%] rounded-2xl border-border-default shadow-2xl"
        onKeyDown={handleKeyDown}
      >
        {/* Search Input Header */}
        <div className="flex items-center gap-2 border-b border-border-subtle bg-bg-surface px-3.5 py-2.5">
          <Input
            autoFocus
            leftIcon={<Search className="h-4 w-4 text-accent" />}
            placeholder={t('commandPalette.placeholder')}
            value={query}
            clearable
            onClear={() => {
              setQuery('');
              setActiveIndex(0);
            }}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
            className="border-transparent bg-transparent focus:border-transparent focus:ring-0 text-[13px]"
          />
          <kbd className="shrink-0 rounded-md border border-border-default bg-bg-panel px-1.5 py-0.5 font-mono text-[10px] text-text-muted">
            ESC
          </kbd>
        </div>

        {/* Category Filter Pills */}
        <div className="flex items-center gap-1.5 overflow-x-auto border-b border-border-subtle bg-bg-panel/80 px-3.5 py-2">
          {CATEGORY_TABS.map((tab) => {
            const active = category === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                onClick={() => {
                  setCategory(tab.id);
                  setActiveIndex(0);
                }}
                className={cn(
                  'inline-flex items-center rounded-full border px-2.5 py-0.5 text-[11px] font-medium transition-colors whitespace-nowrap cursor-pointer',
                  active
                    ? 'border-accent/40 bg-accent-soft text-accent'
                    : 'border-border-subtle bg-bg-surface text-text-muted hover:text-text-primary hover:bg-bg-hover',
                )}
              >
                {t(tab.labelKey)}
              </button>
            );
          })}
        </div>

        {/* Command List */}
        <div className="max-h-80 overflow-auto p-2 space-y-0.5 bg-bg-elevated">
          {filtered.length === 0 ? (
            <div className="py-10 text-center text-xs text-text-muted">
              {t('commandPalette.empty')}
            </div>
          ) : (
            filtered.map((cmd, idx) => {
              const isActive = idx === safeActiveIndex;
              return (
                <button
                  key={cmd.id}
                  type="button"
                  onMouseEnter={() => setActiveIndex(idx)}
                  onClick={() => executeCommand(cmd)}
                  className={cn(
                    'flex w-full items-center justify-between gap-3 rounded-xl px-2.5 py-2 text-left text-xs transition-colors cursor-pointer border',
                    isActive
                      ? 'bg-accent-soft/80 border-accent/35 text-text-primary'
                      : 'border-transparent text-text-secondary hover:bg-bg-hover hover:text-text-primary',
                  )}
                >
                  <div className="flex items-center gap-2.5 min-w-0 flex-1">
                    <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-border-subtle bg-bg-surface">
                      {cmd.icon}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="font-medium text-text-primary truncate">{cmd.label}</div>
                      {cmd.subtitle && (
                        <div className="font-mono text-[10px] text-text-muted truncate">
                          {cmd.subtitle}
                        </div>
                      )}
                    </div>
                  </div>

                  <div className="flex items-center gap-2 shrink-0">
                    <Badge variant={CATEGORY_BADGE_VARIANT[cmd.category]} className="text-[10px]">
                      {categoryLabel(cmd.category)}
                    </Badge>
                    {isActive && (
                      <kbd className="inline-flex h-5 items-center rounded border border-accent/40 bg-bg-surface px-1 text-[10px] text-accent">
                        <CornerDownLeft className="h-3 w-3" />
                      </kbd>
                    )}
                  </div>
                </button>
              );
            })
          )}
        </div>

        {/* Keyboard Hints Footer */}
        <div className="flex items-center justify-between gap-2 border-t border-border-subtle bg-bg-panel/90 px-3.5 py-2 text-[11px] text-text-muted">
          <div className="flex items-center gap-3">
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border-default bg-bg-surface px-1 py-0.5 font-mono text-[10px]">
                ↑↓
              </kbd>
              <span>{t('commandPalette.hintNavigate')}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border-default bg-bg-surface px-1 py-0.5 font-mono text-[10px]">
                ↵
              </kbd>
              <span>{t('commandPalette.hintRun')}</span>
            </span>
            <span className="inline-flex items-center gap-1">
              <kbd className="rounded border border-border-default bg-bg-surface px-1 py-0.5 font-mono text-[10px]">
                Esc
              </kbd>
              <span>{t('commandPalette.hintClose')}</span>
            </span>
          </div>
          <span className="font-mono text-[10.5px] tabular-nums">{filtered.length}</span>
        </div>
      </DialogContent>
    </Dialog>
  );
}
