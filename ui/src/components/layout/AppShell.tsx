import React, { createContext, useContext, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useLocation, useNavigate } from 'react-router-dom';
import { useQueryClient } from '@tanstack/react-query';
import {
  Activity,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CloudUpload,
  Cpu,
  Database,
  FileCode2,
  Folder,
  FolderTree,
  Grid2x2,
  History,
  Layers,
  LayoutDashboard,
  ListChecks,
  Map as MapIcon,
  Moon,
  Palette,
  RefreshCw,
  RotateCcw,
  ServerCog,
  Shield,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Sun,
  Terminal,
  Upload,
} from 'lucide-react';
import {
  invalidateForCatalogEvent,
  useCatalogEventStream,
  type StyleConversionReport,
} from '@/api';
import { usePlatform, type NativeFileDropEvent } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import i18n from '@/i18n';
import { Badge, Button, SplitPane, Tooltip, cn } from '@/components/ui';
import { TopBar } from './TopBar';
import { CatalogSidebar } from './CatalogSidebar';
import { InspectorPanel, type InspectorSlotOverrides } from './InspectorPanel';
import { BottomDrawer } from './BottomDrawer';
import { RemoteInstanceModal } from './RemoteInstanceModal';
import { CommandPalette } from './CommandPalette';

const LoginChromeContext = createContext(false);

export function useHasShellLoginChrome(): boolean {
  return useContext(LoginChromeContext);
}

interface NavSubEntry {
  path: string;
  labelKey: string;
  tooltipKey: string;
}

interface NavItemConfig {
  id: string;
  path: string;
  labelKey: string;
  icon: React.ReactNode;
  subEntry?: NavSubEntry;
}

interface NavGroupConfig {
  id: string;
  labelKey: string;
  items: readonly NavItemConfig[];
}

const NAV_GROUPS: readonly NavGroupConfig[] = [
  {
    id: 'workbench',
    labelKey: 'shell.groups.workbench',
    items: [
      {
        id: 'dashboard',
        path: '/',
        labelKey: 'shell.nav.home',
        icon: <LayoutDashboard className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'import',
        path: '/import',
        labelKey: 'shell.nav.import',
        icon: <Upload className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'map',
        path: '/map',
        labelKey: 'shell.nav.map',
        icon: <MapIcon className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'styles',
        path: '/styles',
        labelKey: 'shell.nav.styles',
        icon: <Palette className="h-[18px] w-[18px] shrink-0" />,
      },
    ],
  },
  {
    id: 'spatial-data',
    labelKey: 'shell.groups.spatialData',
    items: [
      {
        id: 'workspaces',
        path: '/workspaces',
        labelKey: 'shell.nav.workspaces',
        icon: <Folder className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'stores',
        path: '/stores',
        labelKey: 'shell.nav.stores',
        icon: <Database className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'layers',
        path: '/layers',
        labelKey: 'shell.nav.layers',
        icon: <Layers className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'layer-groups',
        path: '/layer-groups',
        labelKey: 'shell.nav.layerGroups',
        icon: <FolderTree className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'resources',
        path: '/resources',
        labelKey: 'shell.nav.resources',
        icon: <Sparkles className="h-[18px] w-[18px] shrink-0" />,
      },
    ],
  },
  {
    id: 'services-ops',
    labelKey: 'shell.groups.servicesOps',
    items: [
      {
        id: 'tile-cache',
        path: '/tile-cache',
        labelKey: 'shell.nav.tileCache',
        icon: <Grid2x2 className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'tasks',
        path: '/tasks',
        labelKey: 'shell.nav.tasks',
        icon: <ListChecks className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'sync',
        path: '/sync',
        labelKey: 'shell.nav.sync',
        icon: <CloudUpload className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'migration',
        path: '/migration',
        labelKey: 'shell.nav.migration',
        icon: <RefreshCw className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'snapshots',
        path: '/snapshots',
        labelKey: 'shell.nav.snapshots',
        icon: <History className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'demo',
        path: '/demo',
        labelKey: 'shell.nav.demo',
        icon: <FileCode2 className="h-[18px] w-[18px] shrink-0" />,
      },
    ],
  },
  {
    id: 'governance',
    labelKey: 'shell.groups.governance',
    items: [
      {
        id: 'acl',
        path: '/acl',
        labelKey: 'shell.nav.acl',
        icon: <ShieldCheck className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'security',
        path: '/security',
        labelKey: 'shell.nav.security',
        icon: <Shield className="h-[18px] w-[18px] shrink-0" />,
      },
      {
        id: 'services',
        path: '/services',
        labelKey: 'shell.nav.servicesSettings',
        icon: <ServerCog className="h-[18px] w-[18px] shrink-0" />,
        subEntry: {
          path: '/settings',
          labelKey: 'shell.nav.settingsShort',
          tooltipKey: 'nav.settings',
        },
      },
      {
        id: 'observability',
        path: '/observability',
        labelKey: 'shell.nav.observabilityAbout',
        icon: <Activity className="h-[18px] w-[18px] shrink-0" />,
        subEntry: {
          path: '/about',
          labelKey: 'shell.nav.aboutShort',
          tooltipKey: 'nav.about',
        },
      },
    ],
  },
];

export interface AppShellProps {
  children: React.ReactNode;
  inspectorOverrides?: InspectorSlotOverrides;
  conversionReport?: StyleConversionReport | null;
  onFilesDropped?: (event: NativeFileDropEvent) => void;
  onSyncClick?: () => void;
}

export function AppShell({
  children,
  inspectorOverrides,
  conversionReport,
  onFilesDropped,
  onSyncClick,
}: AppShellProps) {
  const { t } = useTranslation();
  const location = useLocation();
  const navigate = useNavigate();
  const platform = usePlatform();
  const queryClient = useQueryClient();

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const localSession = useInstanceStore((s) => s.localSession);
  const connectionState = useInstanceStore((s) => s.connectionState);
  const connectionError = useInstanceStore((s) => s.connectionError);
  const catalogRevision = useInstanceStore((s) => s.catalogRevision);
  const engineVersion = useInstanceStore((s) => s.engineVersion);
  const setLocalSession = useInstanceStore((s) => s.setLocalSession);
  const setCatalogRevision = useInstanceStore((s) => s.setCatalogRevision);
  const setConnectionState = useInstanceStore((s) => s.setConnectionState);

  const theme = useWorkbenchStore((s) => s.theme);
  const setTheme = useWorkbenchStore((s) => s.setTheme);
  const locale = useWorkbenchStore((s) => s.locale);
  const setLocale = useWorkbenchStore((s) => s.setLocale);
  const navCollapsed = useWorkbenchStore((s) => s.navCollapsed);
  const setNavCollapsed = useWorkbenchStore((s) => s.setNavCollapsed);
  const sidebarOpen = useWorkbenchStore((s) => s.sidebarOpen);
  const sidebarWidth = useWorkbenchStore((s) => s.sidebarWidth);
  const setSidebarWidth = useWorkbenchStore((s) => s.setSidebarWidth);
  const inspectorOpen = useWorkbenchStore((s) => s.inspectorOpen);
  const inspectorWidth = useWorkbenchStore((s) => s.inspectorWidth);
  const setInspectorWidth = useWorkbenchStore((s) => s.setInspectorWidth);
  const bottomDrawerOpen = useWorkbenchStore((s) => s.bottomDrawerOpen);
  const bottomDrawerHeight = useWorkbenchStore((s) => s.bottomDrawerHeight);
  const setBottomDrawerHeight = useWorkbenchStore((s) => s.setBottomDrawerHeight);
  const setBottomDrawerOpen = useWorkbenchStore((s) => s.setBottomDrawerOpen);
  const setBottomDrawerTab = useWorkbenchStore((s) => s.setBottomDrawerTab);
  const viewportStatus = useWorkbenchStore((s) => s.viewportStatus);
  const serverRasterFallback = useWorkbenchStore((s) => s.serverRasterFallback);
  const setCommandPaletteOpen = useWorkbenchStore((s) => s.setCommandPaletteOpen);
  const setRemoteModalOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

  const [dragHovering, setDragHovering] = useState(false);
  const [restartingEngine, setRestartingEngine] = useState(false);

  const isLoginRoute =
    location.pathname === '/login' || location.pathname.startsWith('/login/');

  // Global Ctrl+K / Cmd+K shortcut for Command Palette (UI-14)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setCommandPaletteOpen(true);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [setCommandPaletteOpen]);

  // Desktop sidecar engine lifecycle auto-reconnect (DSK-32)
  useEffect(() => {
    return platform.onEngineEvent((ev) => {
      if (ev.type === 'ready' || ev.type === 'restarted') {
        if (ev.session) {
          setLocalSession(ev.session);
        }
        void queryClient.invalidateQueries({ queryKey: ['instance', 'local'] });
        if (ev.type === 'restarted') {
          toast.success(
            t('connection.engineRestarted'),
            ev.session ? `127.0.0.1:${ev.session.port}` : undefined,
          );
        }
      } else if (ev.type === 'safe_mode') {
        if (ev.session) setLocalSession(ev.session);
        setConnectionState('safe_mode', ev.message ?? null);
        toast.warning(t('connection.safeMode'), ev.message ?? t('connection.engineSafeModePrompt'));
      } else if (ev.type === 'crashed') {
        setConnectionState('reconnecting', ev.message ?? null);
        toast.error(
          t('connection.engineCrashed'),
          ev.exitCode !== undefined ? `exit code ${ev.exitCode}` : ev.message,
        );
      }
    });
  }, [platform, queryClient, setLocalSession, setConnectionState, t]);

  // Real-time Catalog SSE stream → automatic revision sync & query cache invalidation
  useCatalogEventStream((ev) => {
    setCatalogRevision(ev.revision);
    invalidateForCatalogEvent(queryClient, activeInstanceId, ev);
  }, connectionState === 'connected' || connectionState === 'safe_mode');

  // Native (Tauri zero-copy paths) + Browser file drag-and-drop hook
  useEffect(() => {
    if (isLoginRoute) return;

    const unlisten = platform.onFileDrop((ev) => {
      setDragHovering(false);
      if (onFilesDropped) {
        onFilesDropped(ev);
      } else {
        const count = ev.paths.length > 0 ? ev.paths.length : ev.files.length;
        toast.info(
          t('sidebar.dropHintTitle'),
          ev.paths.length > 0
            ? `Zero-copy local paths (${count}): ${ev.paths[0]}`
            : `Queued ${count} file(s) for upload`,
        );
        navigate('/import', { state: { droppedEvent: ev } });
      }
    });

    let dragDepth = 0;
    const onDragEnter = (e: DragEvent) => {
      if (e.dataTransfer?.types.includes('Files')) {
        dragDepth += 1;
        setDragHovering(true);
      }
    };
    const onDragLeave = () => {
      dragDepth = Math.max(0, dragDepth - 1);
      if (dragDepth === 0) setDragHovering(false);
    };
    const onDrop = () => {
      dragDepth = 0;
      setDragHovering(false);
    };

    window.addEventListener('dragenter', onDragEnter);
    window.addEventListener('dragleave', onDragLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      unlisten();
      window.removeEventListener('dragenter', onDragEnter);
      window.removeEventListener('dragleave', onDragLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, [platform, onFilesDropped, navigate, t, isLoginRoute]);

  const isRouteActive = (path: string) => {
    if (path === '/') return location.pathname === '/';
    return location.pathname === path || location.pathname.startsWith(`${path}/`);
  };

  const handleToggleLocale = () => {
    const next = locale === 'zh-CN' ? 'en-US' : 'zh-CN';
    setLocale(next);
    void i18n.changeLanguage(next);
  };

  const handleSafeModeRestart = async () => {
    setRestartingEngine(true);
    try {
      const next = await platform.restartLocalEngine({ safeMode: true });
      if (next) {
        setLocalSession(next);
        toast.success(t('connection.engineRestarted'), `127.0.0.1:${next.port}`);
      } else {
        toast.info(t('connection.restartEngine'), t('runtime.browser'));
      }
    } catch (err) {
      toast.error(
        t('connection.connectionFailed'),
        err instanceof Error ? err.message : undefined,
      );
    } finally {
      setRestartingEngine(false);
    }
  };

  // Distraction-free fullscreen layout for /login with floating theme + locale bar
  if (isLoginRoute) {
    return (
      <LoginChromeContext.Provider value={true}>
        <div className="relative flex h-screen w-screen flex-col overflow-hidden bg-bg-canvas text-text-primary">
          <div className="fixed right-5 top-5 z-30 flex items-center gap-2.5 rounded-full px-2 py-1.5 gs-glass-hud">
            <div
              role="group"
              aria-label={t('topbar.toggleTheme')}
              className="inline-flex items-center rounded-full border border-border-default bg-bg-panel p-0.5"
            >
              <button
                type="button"
                aria-pressed={theme === 'dark'}
                onClick={() => setTheme('dark')}
                className={cn(
                  'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-[13px] font-medium transition-all cursor-pointer',
                  theme === 'dark'
                    ? 'bg-bg-elevated text-accent border border-accent/40 shadow-xs'
                    : 'text-text-muted hover:text-text-primary border border-transparent',
                )}
              >
                <Moon className="h-3.5 w-3.5" />
                <span>{t('theme.dark')}</span>
              </button>
              <button
                type="button"
                aria-pressed={theme === 'light'}
                onClick={() => setTheme('light')}
                className={cn(
                  'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-[13px] font-medium transition-all cursor-pointer',
                  theme === 'light'
                    ? 'bg-bg-surface text-accent border border-accent/40 shadow-xs'
                    : 'text-text-muted hover:text-text-primary border border-transparent',
                )}
              >
                <Sun
                  className={cn(
                    'h-3.5 w-3.5',
                    theme === 'light' ? 'text-status-warn' : 'text-current',
                  )}
                />
                <span>{t('theme.light')}</span>
              </button>
            </div>

            <button
              type="button"
              onClick={handleToggleLocale}
              aria-label={t('topbar.toggleLanguage')}
              className="inline-flex h-8 items-center gap-1.5 rounded-full border border-border-default bg-bg-panel px-3 text-[13px] font-medium hover:bg-bg-hover transition-colors cursor-pointer"
            >
              <span className={locale === 'zh-CN' ? 'font-semibold text-accent' : 'text-text-muted'}>
                中文
              </span>
              <span className="text-text-subtle">/</span>
              <span className={locale === 'en-US' ? 'font-semibold text-accent' : 'text-text-muted'}>
                EN
              </span>
            </button>
          </div>

          <main className="flex-1 overflow-auto">{children}</main>

          <RemoteInstanceModal />
          <CommandPalette />
        </div>
      </LoginChromeContext.Provider>
    );
  }

  const statusDotClass =
    connectionState === 'connected'
      ? 'bg-status-ok'
      : connectionState === 'safe_mode' || connectionState === 'reconnecting'
        ? 'bg-status-warn'
        : connectionState === 'connecting'
          ? 'bg-status-info animate-pulse'
          : 'bg-status-err';

  const engineCardStatusText =
    connectionState === 'connected'
      ? activeInstanceId === 'local'
        ? t('shell.engineCardRunning')
        : t('shell.engineCardRemote')
      : connectionState === 'safe_mode'
        ? t('shell.engineCardSafeMode')
        : connectionState === 'connecting' || connectionState === 'reconnecting'
          ? t('shell.engineCardConnecting')
          : connectionState === 'auth_required'
            ? t('shell.engineCardAuthRequired')
            : t('shell.engineCardDisconnected');

  const engineMetaText =
    activeInstanceId === 'local' && localSession
      ? `127.0.0.1:${localSession.port}`
      : engineVersion
        ? `v${engineVersion}`
        : platform.isDesktop()
          ? t('runtime.desktop')
          : t('runtime.browser');

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-bg-canvas text-text-primary">
      {/* Clean 56px Top Bar */}
      <TopBar onSyncClick={onSyncClick} />

      {/* Main Workspace: Single Spacious Grouped Sidebar (236px / 68px) + Optional Drawers + Main Canvas */}
      <div className="relative flex flex-1 overflow-hidden">
        <aside
          aria-label="Primary Navigation"
          className={cn(
            'flex shrink-0 flex-col border-r border-border-subtle bg-bg-surface transition-[width] duration-200 ease-out select-none',
            navCollapsed ? 'w-[68px]' : 'w-[236px]',
          )}
        >
          {/* Grouped Navigation Menu */}
          <nav
            className={cn(
              'flex-1 overflow-y-auto py-2',
              navCollapsed ? 'px-2 space-y-1.5' : 'px-2.5 space-y-2',
            )}
          >
            {NAV_GROUPS.map((group, groupIdx) => (
              <div
                key={group.id}
                role="group"
                aria-label={t(group.labelKey)}
                className="w-full"
              >
                {navCollapsed ? (
                  groupIdx > 0 && (
                    <div
                      className="mx-auto mb-1.5 h-px w-8 bg-border-subtle"
                      aria-hidden="true"
                    />
                  )
                ) : (
                  <div className="text-xs font-semibold leading-4 text-text-muted px-3 mb-0.5 tracking-wide">
                    {t(group.labelKey)}
                  </div>
                )}

                <div className={cn('flex flex-col', navCollapsed ? 'items-center gap-0.5' : 'gap-0')}>
                  {group.items.map((item) => {
                    const primaryActive = isRouteActive(item.path);
                    const subActive = item.subEntry ? isRouteActive(item.subEntry.path) : false;
                    const anyActive = primaryActive || subActive;

                    if (navCollapsed) {
                      const collapsedTooltip = item.subEntry
                        ? `${t(item.labelKey)} · ${t(item.subEntry.tooltipKey)}`
                        : t(item.labelKey);

                      return (
                        <Tooltip key={item.id} content={collapsedTooltip} side="right">
                          <button
                            type="button"
                            onClick={() => navigate(item.path)}
                            aria-label={t(item.labelKey)}
                            aria-current={anyActive ? 'page' : undefined}
                            className={cn(
                              'relative flex h-8 w-10 items-center justify-center rounded-lg transition-colors cursor-pointer',
                              anyActive
                                ? 'bg-accent-soft text-accent font-medium'
                                : 'text-text-secondary hover:bg-bg-hover hover:text-text-primary',
                            )}
                          >
                            {anyActive && (
                              <span
                                aria-hidden="true"
                                className="absolute left-0 top-1.5 bottom-1.5 w-[3px] rounded-r-full bg-accent"
                              />
                            )}
                            {item.icon}
                          </button>
                        </Tooltip>
                      );
                    }

                    if (item.subEntry) {
                      const sub = item.subEntry;
                      return (
                        <div key={item.id} className="relative flex h-8 items-center gap-1">
                          {anyActive && (
                            <span
                              aria-hidden="true"
                              className="absolute left-0 top-1.5 bottom-1.5 w-[3px] rounded-r-full bg-accent z-10"
                            />
                          )}
                          <button
                            type="button"
                            onClick={() => navigate(item.path)}
                            aria-current={primaryActive ? 'page' : undefined}
                            className={cn(
                              'flex flex-1 min-w-0 h-8 items-center gap-2.5 rounded-lg px-3 text-[13.5px] transition-colors cursor-pointer',
                              primaryActive
                                ? 'bg-accent-soft text-accent font-medium'
                                : 'text-text-secondary hover:bg-bg-hover hover:text-text-primary',
                            )}
                          >
                            {item.icon}
                            <span className="truncate">{t(item.labelKey)}</span>
                          </button>
                          <Tooltip content={t(sub.tooltipKey)} side="right">
                            <button
                              type="button"
                              onClick={() => navigate(sub.path)}
                              aria-current={subActive ? 'page' : undefined}
                              className={cn(
                                'shrink-0 h-6 rounded-md border px-2 text-xs font-medium transition-colors cursor-pointer',
                                subActive
                                  ? 'border-accent/35 bg-accent-soft text-accent'
                                  : 'border-border-subtle bg-bg-panel text-text-muted hover:bg-bg-hover hover:text-text-primary',
                              )}
                            >
                              {t(sub.labelKey)}
                            </button>
                          </Tooltip>
                        </div>
                      );
                    }

                    return (
                      <button
                        key={item.id}
                        type="button"
                        onClick={() => navigate(item.path)}
                        aria-current={primaryActive ? 'page' : undefined}
                        className={cn(
                          'relative flex w-full h-8 items-center gap-2.5 rounded-lg px-3 text-[13.5px] transition-colors cursor-pointer',
                          primaryActive
                            ? 'bg-accent-soft text-accent font-medium'
                            : 'text-text-secondary hover:bg-bg-hover hover:text-text-primary',
                        )}
                      >
                        {primaryActive && (
                          <span
                            aria-hidden="true"
                            className="absolute left-0 top-1.5 bottom-1.5 w-[3px] rounded-r-full bg-accent"
                          />
                        )}
                        {item.icon}
                        <span className="truncate">{t(item.labelKey)}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            ))}
          </nav>

          {/* Bottom Engine Status Card + Collapse / Expand Toggle */}
          <div className="shrink-0 border-t border-border-subtle px-2.5 py-2">
            {navCollapsed ? (
              <div className="flex flex-col items-center gap-1.5">
                <Tooltip content={engineCardStatusText} side="right">
                  <button
                    type="button"
                    onClick={() => navigate('/observability')}
                    aria-label={engineCardStatusText}
                    className="relative flex h-8 w-8 items-center justify-center rounded-lg border border-border-subtle bg-bg-panel text-text-secondary hover:bg-bg-hover hover:text-text-primary transition-colors cursor-pointer"
                  >
                    <Cpu className="h-4 w-4" />
                    <span
                      className={cn(
                        'absolute right-1 top-1 h-2 w-2 rounded-full ring-2 ring-bg-surface',
                        statusDotClass,
                      )}
                    />
                  </button>
                </Tooltip>
                <Tooltip content={t('shell.expandNav')} side="right">
                  <button
                    type="button"
                    onClick={() => setNavCollapsed(false)}
                    aria-label={t('shell.expandNav')}
                    className="flex h-8 w-8 items-center justify-center rounded-lg border border-border-subtle bg-bg-panel text-text-secondary hover:bg-bg-hover hover:text-text-primary transition-colors cursor-pointer"
                  >
                    <ChevronRight className="h-4 w-4" />
                  </button>
                </Tooltip>
              </div>
            ) : (
              <div className="rounded-xl border border-border-subtle bg-bg-panel px-2.5 py-2 space-y-1.5">
                <button
                  type="button"
                  onClick={() => navigate('/observability')}
                  className="flex w-full items-center gap-2 text-left hover:opacity-90 transition-opacity cursor-pointer"
                >
                  <span className={cn('h-2 w-2 rounded-full shrink-0', statusDotClass)} />
                  <span className="text-xs leading-4 font-medium text-text-primary truncate">
                    {engineCardStatusText}
                  </span>
                </button>

                <div className="flex items-center justify-between gap-2">
                  <span className="font-mono text-xs leading-4 text-text-muted truncate tabular-nums">
                    {engineMetaText}
                  </span>
                  <button
                    type="button"
                    onClick={() => setNavCollapsed(true)}
                    aria-label={t('shell.collapseNav')}
                    className="inline-flex h-6 shrink-0 items-center gap-1 rounded-md border border-border-subtle bg-bg-surface px-2 text-xs font-medium text-text-secondary hover:bg-bg-hover hover:text-text-primary transition-colors cursor-pointer"
                  >
                    <ChevronLeft className="h-3.5 w-3.5" />
                    <span>{t('shell.collapseNav')}</span>
                  </button>
                </div>
              </div>
            )}
          </div>
        </aside>

        {/* Main Viewport with On-Demand CatalogSidebar (default closed), InspectorPanel (default closed), and BottomDrawer */}
        <div className="flex-1 min-w-0 overflow-hidden">
          <SplitPane
            direction="horizontal"
            primary="first"
            size={sidebarWidth}
            defaultSize={268}
            minSize={200}
            maxSize={460}
            firstCollapsed={!sidebarOpen}
            onSizeChange={setSidebarWidth}
            first={sidebarOpen ? <CatalogSidebar /> : null}
            second={
              <SplitPane
                direction="horizontal"
                primary="second"
                size={inspectorWidth}
                defaultSize={320}
                minSize={240}
                maxSize={540}
                secondCollapsed={!inspectorOpen}
                onSizeChange={setInspectorWidth}
                first={
                  <SplitPane
                    direction="vertical"
                    primary="second"
                    size={bottomDrawerHeight}
                    defaultSize={240}
                    minSize={140}
                    maxSize={520}
                    secondCollapsed={!bottomDrawerOpen}
                    onSizeChange={setBottomDrawerHeight}
                    first={
                      <main className="relative flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
                        {/* Sidecar Crash Circuit-Breaker Safe Mode Recovery Banner */}
                        {connectionState === 'safe_mode' && (
                          <div
                            role="alert"
                            className="shrink-0 border-b border-status-err/50 bg-status-err-soft px-5 py-3.5"
                          >
                            <div className="flex flex-wrap items-start justify-between gap-3">
                              <div className="flex items-start gap-3 min-w-0 flex-1">
                                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-status-err/40 bg-status-err/15 text-status-err">
                                  <ShieldAlert className="h-5 w-5" />
                                </div>
                                <div className="min-w-0 flex-1 space-y-1">
                                  <div className="flex flex-wrap items-center gap-2">
                                    <span className="text-sm font-semibold text-status-err">
                                      {t('safeMode.bannerTitle')}
                                    </span>
                                    <Badge variant="success" dot>
                                      {t('safeMode.uiAvailableBadge')}
                                    </Badge>
                                  </div>
                                  <p className="text-[13px] text-text-secondary leading-relaxed">
                                    {connectionError || t('safeMode.bannerDesc')}
                                  </p>
                                </div>
                              </div>

                              <div className="flex flex-wrap items-center gap-2 shrink-0">
                                <Button
                                  size="sm"
                                  variant="destructive"
                                  loading={restartingEngine}
                                  leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
                                  onClick={() => void handleSafeModeRestart()}
                                >
                                  {restartingEngine
                                    ? t('safeMode.restarting')
                                    : t('safeMode.restartAction')}
                                </Button>
                                <Button
                                  size="sm"
                                  variant="outline"
                                  leftIcon={<History className="h-3.5 w-3.5" />}
                                  className="bg-bg-surface/80"
                                  onClick={() => navigate('/snapshots')}
                                >
                                  {t('safeMode.rollbackAction')}
                                </Button>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  leftIcon={<Terminal className="h-3.5 w-3.5" />}
                                  onClick={() => {
                                    setBottomDrawerTab('logs');
                                    navigate('/observability');
                                  }}
                                >
                                  {t('safeMode.viewLogsAction')}
                                </Button>
                              </div>
                            </div>
                          </div>
                        )}

                        <div className="relative flex flex-1 flex-col overflow-hidden">
                          {children}
                        </div>
                      </main>
                    }
                    second={bottomDrawerOpen ? <BottomDrawer conversionReport={conversionReport} /> : null}
                  />
                }
                second={inspectorOpen ? <InspectorPanel overrides={inspectorOverrides} /> : null}
              />
            }
          />
        </div>

        {/* Global File Drag-and-Drop Overlay */}
        {dragHovering && (
          <div className="pointer-events-none absolute inset-0 z-40 flex items-center justify-center bg-bg-canvas/85 backdrop-blur-xs">
            <div className="flex flex-col items-center gap-3 rounded-2xl border-2 border-dashed border-accent bg-bg-elevated px-10 py-8 text-center shadow-2xl gs-card-elevated">
              <div className="flex h-14 w-14 items-center justify-center rounded-xl bg-accent-soft text-accent">
                <Upload className="h-7 w-7" />
              </div>
              <div className="text-base font-semibold text-text-primary">
                {t('sidebar.dropHintTitle')}
              </div>
              <p className="max-w-md text-sm text-text-secondary">
                {platform.isDesktop()
                  ? t('sidebar.dropHintDesktop')
                  : t('sidebar.dropHintBrowser')}
              </p>
            </div>
          </div>
        )}
      </div>

      {/* Minimal Clean Bottom Status Bar (h-7 text-xs) */}
      <footer className="flex h-7 shrink-0 items-center justify-between gap-4 border-t border-border-subtle bg-bg-surface px-4 text-xs text-text-muted select-none">
        <div className="flex items-center gap-3 min-w-0">
          <button
            type="button"
            onClick={() =>
              connectionState === 'auth_required'
                ? navigate('/login')
                : setRemoteModalOpen(true)
            }
            className="inline-flex items-center gap-1.5 rounded-md px-1.5 py-0.5 hover:bg-bg-hover transition-colors cursor-pointer shrink-0"
          >
            <span className={cn('h-2 w-2 rounded-full', statusDotClass)} />
            <span className="text-text-secondary font-medium">
              {connectionState === 'connected'
                ? t('connection.connected')
                : connectionState === 'safe_mode'
                  ? t('connection.safeMode')
                  : connectionState === 'reconnecting'
                    ? t('connection.reconnecting')
                    : connectionState === 'connecting'
                      ? t('connection.connecting')
                      : connectionState === 'auth_required'
                        ? t('connection.authRequired')
                        : t('connection.disconnected')}
            </span>
          </button>

          <span className="hidden sm:inline font-mono text-xs text-text-muted tabular-nums">
            rev:{catalogRevision}
          </span>

          {engineVersion && (
            <span className="hidden md:inline font-mono text-xs text-text-muted">
              v{engineVersion}
            </span>
          )}
        </div>

        <div className="flex items-center gap-3 font-mono tabular-nums shrink-0">
          <span className="hidden lg:inline-flex items-center gap-2 text-xs text-text-secondary">
            <span>{viewportStatus.crs}</span>
            <span>
              {viewportStatus.lng.toFixed(4)}, {viewportStatus.lat.toFixed(4)}
            </span>
            <span className="text-text-muted">Z{viewportStatus.zoom.toFixed(1)}</span>
          </span>

          {serverRasterFallback && (
            <Badge variant="warning" className="font-sans py-0">
              WMS Fallback
            </Badge>
          )}

          <button
            type="button"
            onClick={() => setBottomDrawerOpen(!bottomDrawerOpen)}
            className={cn(
              'inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-sans text-xs font-medium transition-colors cursor-pointer',
              bottomDrawerOpen
                ? 'bg-accent-soft text-accent'
                : 'text-text-secondary hover:bg-bg-hover hover:text-text-primary',
            )}
          >
            <Terminal className="h-3.5 w-3.5" />
            <span>{t('drawer.diagnosticsLabel')}</span>
            {bottomDrawerOpen ? (
              <ChevronDown className="h-3.5 w-3.5" />
            ) : (
              <ChevronUp className="h-3.5 w-3.5" />
            )}
          </button>
        </div>
      </footer>

      {/* Global Dialogs */}
      <RemoteInstanceModal />
      <CommandPalette />
    </div>
  );
}
