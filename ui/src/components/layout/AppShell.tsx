import React, { createContext, useContext, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useLocation, useNavigate } from 'react-router-dom';
import { useQueryClient } from '@tanstack/react-query';
import {
  Activity,
  ChevronDown,
  ChevronUp,
  Cpu,
  Database,
  FileCode2,
  Folder,
  Grid2x2,
  History,
  Info,
  Layers,
  LayoutDashboard,
  ListChecks,
  Map as MapIcon,
  Moon,
  Palette,
  RotateCcw,
  ServerCog,
  Shield,
  ShieldAlert,
  ShieldCheck,
  Sun,
  Terminal,
  Upload,
  WifiOff,
} from 'lucide-react';
import {
  invalidateForCatalogEvent,
  useCatalogEventStream,
  type StyleConversionReport,
} from '@/api';
import { usePlatform, type NativeFileDropEvent } from '@/platform';
import { STUDIO_ROUTES, type RouteGroup, type StudioRouteId } from '@/router/routes';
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

const RAIL_ICONS: Partial<Record<StudioRouteId, React.ReactNode>> = {
  dashboard: <LayoutDashboard className="h-[17px] w-[17px]" />,
  map: <MapIcon className="h-[17px] w-[17px]" />,
  workspaces: <Folder className="h-[17px] w-[17px]" />,
  stores: <Database className="h-[17px] w-[17px]" />,
  layers: <Layers className="h-[17px] w-[17px]" />,
  styles: <Palette className="h-[17px] w-[17px]" />,
  'tile-cache': <Grid2x2 className="h-[17px] w-[17px]" />,
  import: <Upload className="h-[17px] w-[17px]" />,
  security: <Shield className="h-[17px] w-[17px]" />,
  acl: <ShieldCheck className="h-[17px] w-[17px]" />,
  services: <ServerCog className="h-[17px] w-[17px]" />,
  tasks: <ListChecks className="h-[17px] w-[17px]" />,
  observability: <Activity className="h-[17px] w-[17px]" />,
  demo: <FileCode2 className="h-[17px] w-[17px]" />,
  about: <Info className="h-[17px] w-[17px]" />,
};

const RAIL_GROUP_ORDER: readonly { id: RouteGroup; labelKey: string }[] = [
  { id: 'studio', labelKey: 'navGroups.studio' },
  { id: 'catalog', labelKey: 'navGroups.catalog' },
  { id: 'operations', labelKey: 'navGroups.operations' },
  { id: 'admin', labelKey: 'navGroups.admin' },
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

  const groupedRailRoutes = useMemo(() => {
    const railRoutes = STUDIO_ROUTES.filter((r) => r.showInRail && r.id !== 'about');
    return RAIL_GROUP_ORDER.map((group) => ({
      ...group,
      routes: railRoutes.filter((r) => r.group === group.id),
    })).filter((g) => g.routes.length > 0);
  }, []);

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
          {/* Top-right floating theme + locale controls */}
          <div className="fixed right-4 top-4 z-30 flex items-center gap-2 rounded-full px-2 py-1.5 gs-glass-hud">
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
                  'inline-flex h-6 items-center gap-1 rounded-full px-2.5 text-[11px] font-medium transition-all cursor-pointer',
                  theme === 'dark'
                    ? 'bg-bg-elevated text-accent border border-accent/40 shadow-xs'
                    : 'text-text-muted hover:text-text-primary border border-transparent',
                )}
              >
                <Moon className="h-3 w-3" />
                <span>{t('theme.dark')}</span>
              </button>
              <button
                type="button"
                aria-pressed={theme === 'light'}
                onClick={() => setTheme('light')}
                className={cn(
                  'inline-flex h-6 items-center gap-1 rounded-full px-2.5 text-[11px] font-medium transition-all cursor-pointer',
                  theme === 'light'
                    ? 'bg-bg-surface text-accent border border-accent/40 shadow-xs'
                    : 'text-text-muted hover:text-text-primary border border-transparent',
                )}
              >
                <Sun
                  className={cn(
                    'h-3 w-3',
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
              className="inline-flex h-7 items-center gap-1 rounded-full border border-border-default bg-bg-panel px-2.5 text-[11px] font-mono hover:bg-bg-hover transition-colors cursor-pointer"
            >
              <span className={locale === 'zh-CN' ? 'font-semibold text-accent' : 'text-text-muted'}>
                中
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

  const sidecarTooltip = platform.isDesktop()
    ? connectionState === 'safe_mode'
      ? t('runtime.sidecarSafeMode')
      : localSession
        ? `${t('runtime.sidecarRunning')} (:${localSession.port} · PID ${localSession.pid})`
        : t('runtime.sidecarRunning')
    : t('runtime.webMode');

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-bg-canvas text-text-primary">
      {/* Top Bar */}
      <TopBar onSyncClick={onSyncClick} />

      {/* Main Workbench Area: Grouped Activity Rail + Resizable Left Sidebar + Center/Bottom + Resizable Right Inspector */}
      <div className="relative flex flex-1 overflow-hidden">
        {/* Studio 2.0 Grouped Activity Rail */}
        <nav
          aria-label="Primary Navigation"
          className="flex w-12 shrink-0 flex-col items-center justify-between border-r border-border-subtle bg-bg-surface py-2 select-none"
        >
          <div className="flex flex-col items-center w-full px-1.5 overflow-y-auto">
            {groupedRailRoutes.map((group, groupIdx) => (
              <div
                key={group.id}
                role="group"
                aria-label={t(group.labelKey)}
                className="flex flex-col items-center gap-1 w-full"
              >
                {groupIdx > 0 && (
                  <div className="my-1.5 h-px w-6 bg-border-subtle shrink-0" aria-hidden="true" />
                )}
                {group.routes.map((route) => {
                  const active = isRouteActive(route.path);
                  return (
                    <Tooltip
                      key={route.id}
                      content={`${t(group.labelKey)} · ${t(route.navKey)}`}
                      side="right"
                    >
                      <button
                        type="button"
                        onClick={() => navigate(route.path)}
                        aria-current={active ? 'page' : undefined}
                        className={cn(
                          'relative flex h-9 w-9 items-center justify-center rounded-lg border transition-all cursor-pointer',
                          active
                            ? 'bg-accent-soft text-accent border-accent/30 shadow-xs'
                            : 'border-transparent text-text-muted hover:bg-bg-hover hover:text-text-primary',
                        )}
                      >
                        {active && (
                          <span className="absolute -left-1.5 top-1.5 bottom-1.5 w-[3px] rounded-r-full bg-accent gs-glow-accent" />
                        )}
                        {RAIL_ICONS[route.id]}
                      </button>
                    </Tooltip>
                  );
                })}
              </div>
            ))}
          </div>

          {/* Bottom of Rail: Sidecar Status Micro-Badge + About */}
          <div className="flex flex-col items-center gap-1.5 pt-2 border-t border-border-subtle w-full px-1.5 shrink-0">
            <Tooltip content={sidecarTooltip} side="right">
              <button
                type="button"
                onClick={() => navigate('/observability')}
                aria-label={sidecarTooltip}
                className="relative flex h-8 w-8 items-center justify-center rounded-lg border border-border-subtle bg-bg-panel text-text-muted hover:bg-bg-hover hover:text-text-primary transition-colors cursor-pointer"
              >
                <Cpu className="h-3.5 w-3.5" />
                <span
                  className={cn(
                    'absolute right-1 top-1 h-2 w-2 rounded-full ring-2 ring-bg-surface',
                    connectionState === 'connected'
                      ? 'bg-status-ok'
                      : connectionState === 'safe_mode' || connectionState === 'reconnecting'
                        ? 'bg-status-warn'
                        : connectionState === 'connecting'
                          ? 'bg-status-info animate-pulse'
                          : 'bg-status-err',
                  )}
                />
              </button>
            </Tooltip>

            <Tooltip content={t('nav.about')} side="right">
              <button
                type="button"
                onClick={() => navigate('/about')}
                aria-current={isRouteActive('/about') ? 'page' : undefined}
                className={cn(
                  'relative flex h-8 w-8 items-center justify-center rounded-lg border transition-all cursor-pointer',
                  isRouteActive('/about')
                    ? 'bg-accent-soft text-accent border-accent/30'
                    : 'border-transparent text-text-muted hover:bg-bg-hover hover:text-text-primary',
                )}
              >
                {isRouteActive('/about') && (
                  <span className="absolute -left-1.5 top-1.5 bottom-1.5 w-[3px] rounded-r-full bg-accent gs-glow-accent" />
                )}
                {RAIL_ICONS.about}
              </button>
            </Tooltip>
          </div>
        </nav>

        {/* Three-Column + Collapsible Bottom Split Architecture */}
        <div className="flex-1 overflow-hidden">
          <SplitPane
            direction="horizontal"
            primary="first"
            size={sidebarWidth}
            defaultSize={268}
            minSize={200}
            maxSize={460}
            firstCollapsed={!sidebarOpen}
            onSizeChange={setSidebarWidth}
            first={<CatalogSidebar />}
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
                        {/* Figma Board 14: Sidecar Crash Circuit-Breaker Safe Mode Recovery Banner */}
                        {connectionState === 'safe_mode' && (
                          <div
                            role="alert"
                            className="shrink-0 border-b border-status-err/50 bg-status-err-soft px-4 py-3"
                          >
                            <div className="flex flex-wrap items-start justify-between gap-3">
                              <div className="flex items-start gap-3 min-w-0 flex-1">
                                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-status-err/40 bg-status-err/15 text-status-err">
                                  <ShieldAlert className="h-5 w-5" />
                                </div>
                                <div className="min-w-0 flex-1 space-y-1">
                                  <div className="flex flex-wrap items-center gap-2">
                                    <span className="text-[13px] font-semibold text-status-err">
                                      {t('safeMode.bannerTitle')}
                                    </span>
                                    <Badge variant="success" dot>
                                      {t('safeMode.uiAvailableBadge')}
                                    </Badge>
                                  </div>
                                  <p className="text-xs text-text-secondary leading-relaxed">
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
                    second={<BottomDrawer conversionReport={conversionReport} />}
                  />
                }
                second={<InspectorPanel overrides={inspectorOverrides} />}
              />
            }
          />
        </div>

        {/* Global File Drag-and-Drop Overlay */}
        {dragHovering && (
          <div className="pointer-events-none absolute inset-0 z-40 flex items-center justify-center bg-bg-canvas/85 backdrop-blur-xs">
            <div className="flex flex-col items-center gap-2.5 rounded-2xl border-2 border-dashed border-accent bg-bg-elevated px-10 py-8 text-center shadow-2xl gs-card-elevated">
              <div className="flex h-12 w-12 items-center justify-center rounded-xl bg-accent-soft text-accent">
                <Upload className="h-6 w-6" />
              </div>
              <div className="text-sm font-semibold text-text-primary">
                {t('sidebar.dropHintTitle')}
              </div>
              <p className="max-w-md text-xs text-text-muted">
                {platform.isDesktop()
                  ? t('sidebar.dropHintDesktop')
                  : t('sidebar.dropHintBrowser')}
              </p>
            </div>
          </div>
        )}
      </div>

      {/* Upgraded Studio 2.0 Bottom IDE Status Bar */}
      <footer className="flex h-7 shrink-0 items-center justify-between gap-3 border-t border-border-subtle bg-bg-surface px-3 text-[11px] text-text-muted select-none">
        <div className="flex items-center gap-2.5 min-w-0">
          <button
            type="button"
            onClick={() =>
              connectionState === 'auth_required'
                ? navigate('/login')
                : setRemoteModalOpen(true)
            }
            className="inline-flex items-center gap-1.5 rounded-md px-1.5 py-0.5 hover:bg-bg-hover transition-colors cursor-pointer shrink-0"
          >
            <span
              className={cn(
                'h-2 w-2 rounded-full',
                connectionState === 'connected'
                  ? 'bg-status-ok'
                  : connectionState === 'safe_mode' || connectionState === 'reconnecting'
                    ? 'bg-status-warn'
                    : connectionState === 'connecting'
                      ? 'bg-status-info animate-pulse'
                      : 'bg-status-err',
              )}
            />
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

          <span className="hidden sm:inline-flex items-center rounded-md border border-border-subtle bg-bg-panel px-1.5 py-0.5 font-mono text-[10px] text-text-secondary tabular-nums">
            rev:{catalogRevision}
          </span>

          {engineVersion && (
            <span className="hidden md:inline font-mono text-[10px] text-text-muted">
              v{engineVersion}
            </span>
          )}

          <Badge variant="success" dot className="hidden lg:inline-flex text-[10px] py-0">
            <WifiOff className="h-2.5 w-2.5" />
            <span>{t('runtime.offlineZeroCdn')}</span>
          </Badge>
        </div>

        <div className="flex items-center gap-2.5 font-mono tabular-nums shrink-0">
          <span className="hidden md:inline-flex items-center gap-1.5 text-[10.5px] text-text-secondary">
            <span className="rounded bg-bg-panel border border-border-subtle px-1.5 py-0.5 text-text-primary">
              {viewportStatus.crs}
            </span>
            <span>
              {viewportStatus.lng.toFixed(4)}, {viewportStatus.lat.toFixed(4)}
            </span>
          </span>

          <span className="hidden sm:inline text-[10.5px] text-text-muted">
            Z{viewportStatus.zoom.toFixed(1)} · 1:{viewportStatus.scaleDenominator.toLocaleString()}
          </span>

          {serverRasterFallback && (
            <Badge variant="warning" className="font-sans text-[10px] py-0">
              WMS Fallback
            </Badge>
          )}

          <button
            type="button"
            onClick={() => setBottomDrawerOpen(!bottomDrawerOpen)}
            className={cn(
              'inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-sans text-[11px] font-medium transition-colors cursor-pointer',
              bottomDrawerOpen
                ? 'bg-accent-soft text-accent'
                : 'text-text-secondary hover:bg-bg-hover hover:text-text-primary',
            )}
          >
            <Terminal className="h-3 w-3" />
            <span>{t('drawer.diagnosticsLabel')}</span>
            {bottomDrawerOpen ? (
              <ChevronDown className="h-3 w-3" />
            ) : (
              <ChevronUp className="h-3 w-3" />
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
