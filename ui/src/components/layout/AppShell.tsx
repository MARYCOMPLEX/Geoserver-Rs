import React, { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useLocation, useNavigate } from 'react-router-dom';
import { useQueryClient } from '@tanstack/react-query';
import {
  Activity,
  Database,
  FileCode2,
  Folder,
  Grid2x2,
  Info,
  Layers,
  LayoutDashboard,
  ListChecks,
  Map as MapIcon,
  Palette,
  ServerCog,
  Shield,
  ShieldCheck,
  Upload,
  WifiOff,
} from 'lucide-react';
import {
  invalidateForCatalogEvent,
  useCatalogEventStream,
  type StyleConversionReport,
} from '@/api';
import { usePlatform, type NativeFileDropEvent } from '@/platform';
import { STUDIO_ROUTES, type StudioRouteId } from '@/router/routes';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import { Badge, SplitPane, Tooltip, cn } from '@/components/ui';
import { TopBar } from './TopBar';
import { CatalogSidebar } from './CatalogSidebar';
import { InspectorPanel, type InspectorSlotOverrides } from './InspectorPanel';
import { BottomDrawer } from './BottomDrawer';
import { RemoteInstanceModal } from './RemoteInstanceModal';
import { CommandPalette } from './CommandPalette';

const RAIL_ICONS: Partial<Record<StudioRouteId, React.ReactNode>> = {
  dashboard: <LayoutDashboard className="h-4 w-4" />,
  map: <MapIcon className="h-4 w-4" />,
  workspaces: <Folder className="h-4 w-4" />,
  stores: <Database className="h-4 w-4" />,
  layers: <Layers className="h-4 w-4" />,
  styles: <Palette className="h-4 w-4" />,
  'tile-cache': <Grid2x2 className="h-4 w-4" />,
  import: <Upload className="h-4 w-4" />,
  security: <Shield className="h-4 w-4" />,
  acl: <ShieldCheck className="h-4 w-4" />,
  services: <ServerCog className="h-4 w-4" />,
  tasks: <ListChecks className="h-4 w-4" />,
  observability: <Activity className="h-4 w-4" />,
  demo: <FileCode2 className="h-4 w-4" />,
  about: <Info className="h-4 w-4" />,
};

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
  const connectionState = useInstanceStore((s) => s.connectionState);
  const catalogRevision = useInstanceStore((s) => s.catalogRevision);
  const engineVersion = useInstanceStore((s) => s.engineVersion);
  const setLocalSession = useInstanceStore((s) => s.setLocalSession);
  const setCatalogRevision = useInstanceStore((s) => s.setCatalogRevision);
  const setConnectionState = useInstanceStore((s) => s.setConnectionState);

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
  const viewportStatus = useWorkbenchStore((s) => s.viewportStatus);
  const serverRasterFallback = useWorkbenchStore((s) => s.serverRasterFallback);
  const setCommandPaletteOpen = useWorkbenchStore((s) => s.setCommandPaletteOpen);

  const [dragHovering, setDragHovering] = useState(false);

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
  }, [platform, onFilesDropped, navigate, t]);

  const railRoutes = STUDIO_ROUTES.filter((r) => r.showInRail);

  const isRouteActive = (path: string) => {
    if (path === '/') return location.pathname === '/';
    return location.pathname === path || location.pathname.startsWith(`${path}/`);
  };

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-bg-canvas text-text-primary">
      {/* Top Bar */}
      <TopBar onSyncClick={onSyncClick} />

      {/* Main Workbench Area: Activity Rail + Resizable Left Sidebar + Center/Bottom + Resizable Right Inspector */}
      <div className="relative flex flex-1 overflow-hidden">
        {/* VS Code-style Activity Rail */}
        <nav
          aria-label="Primary Navigation"
          className="flex w-11 shrink-0 flex-col items-center justify-between border-r border-border-subtle bg-bg-surface py-1.5 select-none"
        >
          <div className="flex flex-col items-center gap-0.5 w-full px-1">
            {railRoutes
              .filter((r) => r.id !== 'about')
              .map((route) => {
                const active = isRouteActive(route.path);
                return (
                  <Tooltip key={route.id} content={t(route.navKey)} side="right">
                    <button
                      type="button"
                      onClick={() => navigate(route.path)}
                      aria-current={active ? 'page' : undefined}
                      className={cn(
                        'relative flex h-8 w-8 items-center justify-center rounded-md transition-colors cursor-pointer',
                        active
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:bg-bg-hover hover:text-text-primary',
                      )}
                    >
                      {active && (
                        <span className="absolute -left-1 top-1.5 bottom-1.5 w-[2.5px] rounded-r bg-accent" />
                      )}
                      {RAIL_ICONS[route.id]}
                    </button>
                  </Tooltip>
                );
              })}
          </div>

          <div className="flex flex-col items-center gap-1 px-1">
            <Tooltip content={t('nav.about')} side="right">
              <button
                type="button"
                onClick={() => navigate('/about')}
                className={cn(
                  'flex h-8 w-8 items-center justify-center rounded-md transition-colors cursor-pointer',
                  isRouteActive('/about')
                    ? 'bg-accent-soft text-accent'
                    : 'text-text-muted hover:bg-bg-hover hover:text-text-primary',
                )}
              >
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
                        {children}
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
            <div className="flex flex-col items-center gap-2 rounded-xl border-2 border-dashed border-accent bg-bg-elevated px-10 py-8 text-center shadow-2xl">
              <Upload className="h-9 w-9 text-accent" />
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

      {/* Bottom IDE Status Bar */}
      <footer className="flex h-6 shrink-0 items-center justify-between gap-3 border-t border-border-subtle bg-bg-surface px-2.5 text-[11px] text-text-muted select-none">
        <div className="flex items-center gap-3 min-w-0">
          <span className="inline-flex items-center gap-1.5 shrink-0">
            <span
              className={cn(
                'h-2 w-2 rounded-full',
                connectionState === 'connected'
                  ? 'bg-status-ok'
                  : connectionState === 'safe_mode'
                    ? 'bg-status-warn'
                    : 'bg-status-err',
              )}
            />
            <span className="text-text-secondary font-medium">
              {connectionState === 'connected'
                ? t('connection.connected')
                : connectionState === 'safe_mode'
                  ? t('connection.safeMode')
                  : connectionState === 'auth_required'
                    ? t('connection.authRequired')
                    : t('connection.disconnected')}
            </span>
          </span>

          <span className="hidden sm:inline font-mono tabular-nums">
            rev:{catalogRevision}
          </span>

          {engineVersion && (
            <span className="hidden md:inline font-mono">v{engineVersion}</span>
          )}

          <Badge variant="outline" className="text-[10px] py-0 hidden lg:inline-flex">
            <WifiOff className="h-2.5 w-2.5 text-status-ok" />
            <span>{t('runtime.offlineReady')}</span>
          </Badge>
        </div>

        <div className="flex items-center gap-3 font-mono tabular-nums shrink-0">
          <span className="hidden md:inline">
            {viewportStatus.crs} | {viewportStatus.lng.toFixed(4)}, {viewportStatus.lat.toFixed(4)}
          </span>
          <span className="hidden sm:inline">
            Z{viewportStatus.zoom.toFixed(1)} · 1:{viewportStatus.scaleDenominator.toLocaleString()}
          </span>
          {serverRasterFallback && (
            <span className="text-status-warn font-sans">WMS Fallback</span>
          )}
          <button
            type="button"
            onClick={() => setBottomDrawerOpen(!bottomDrawerOpen)}
            className="font-sans text-text-secondary hover:text-accent cursor-pointer"
          >
            {bottomDrawerOpen ? '▼ Diagnostics' : '▲ Diagnostics'}
          </button>
        </div>
      </footer>

      {/* Global Dialogs */}
      <RemoteInstanceModal />
      <CommandPalette />
    </div>
  );
}
