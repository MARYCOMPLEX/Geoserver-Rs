import { useEffect } from 'react';
import { HashRouter, Navigate, Route, Routes } from 'react-router-dom';
import { QueryClientProvider } from '@tanstack/react-query';
import { Loader2, RefreshCw } from 'lucide-react';
import { queryClient } from '@/api/query';
import { PlatformProvider, usePlatform } from '@/platform';
import { AppShell } from '@/components/layout';
import { Button, Toaster, TooltipProvider } from '@/components/ui';
import { DefaultSlotPage, getRegisteredPage } from '@/router/registry';
import { STUDIO_ROUTES } from '@/router/routes';
import { useInstanceStore } from '@/store/instanceStore';
import { applyThemeToDocument, useWorkbenchStore } from '@/store/workbenchStore';
import { registerStudioPages } from '@/pages/studio';
import { registerAdminPages } from '@/pages/admin';

// Mount default + parallel worker page registrations
registerStudioPages();
registerAdminPages();

function RouteSlotRenderer({ routeId, navKey }: { routeId: (typeof STUDIO_ROUTES)[number]['id']; navKey: string }) {
  const Page = getRegisteredPage(routeId);
  if (Page) {
    return <Page />;
  }
  return <DefaultSlotPage routeId={routeId} navKey={navKey} />;
}

function StudioBootGate() {
  const platform = usePlatform();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const localSession = useInstanceStore((s) => s.localSession);
  const initialized = useInstanceStore((s) => s.initialized);
  const connectionState = useInstanceStore((s) => s.connectionState);
  const bootstrap = useInstanceStore((s) => s.bootstrap);
  const setLocalSession = useInstanceStore((s) => s.setLocalSession);

  // Listen for `engine:ready` / `engine:restarted` even during initial desktop splash
  useEffect(() => {
    if (!platform.isDesktop()) return;
    return platform.onEngineEvent((ev) => {
      if ((ev.type === 'ready' || ev.type === 'restarted' || ev.type === 'safe_mode') && ev.session) {
        setLocalSession(ev.session);
      }
    });
  }, [platform, setLocalSession]);

  // Wait for local sidecar handshake in Tauri desktop mode before mounting API-backed views
  const waitingForLocalSidecar =
    platform.isDesktop() && activeInstanceId === 'local' && !localSession;

  if (waitingForLocalSidecar) {
    const failed = initialized && connectionState === 'disconnected';
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center gap-4 bg-bg-canvas text-text-primary p-6">
        <div className="flex h-12 w-12 items-center justify-center rounded-xl bg-accent text-text-inverse font-bold text-lg gs-glow-accent">
          GS
        </div>
        <div className="text-center space-y-1">
          <h1 className="text-base font-semibold tracking-tight text-text-primary">
            GeoServer-RS Studio
          </h1>
          <p className="text-xs text-text-muted">
            {failed
              ? '本地空间引擎未响应，请点击下方按钮重试启动或查看日志。'
              : '正在启动本地纯 Rust 空间引擎（gs-server 独立子进程）...'}
          </p>
        </div>
        {failed ? (
          <Button
            variant="primary"
            size="sm"
            leftIcon={<RefreshCw className="h-3.5 w-3.5" />}
            onClick={() => {
              void platform.restartLocalEngine({ safeMode: false }).then((sess) => {
                if (sess) setLocalSession(sess);
                else void bootstrap();
              });
            }}
          >
            重新启动本地引擎
          </Button>
        ) : (
          <div className="inline-flex items-center gap-2 rounded-full border border-border-subtle bg-bg-surface px-3.5 py-1.5 text-xs text-text-secondary">
            <Loader2 className="h-3.5 w-3.5 animate-spin text-accent" />
            <span>建立安全会话通道中</span>
          </div>
        )}
      </div>
    );
  }

  return (
    <AppShell>
      <Routes>
        {STUDIO_ROUTES.map((route) => {
          const routePath = route.wildcard ? `${route.path}/*` : route.path;
          return (
            <Route
              key={route.id}
              path={routePath}
              element={<RouteSlotRenderer routeId={route.id} navKey={route.navKey} />}
            />
          );
        })}
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </AppShell>
  );
}

export function App() {
  const theme = useWorkbenchStore((s) => s.theme);
  const bootstrap = useInstanceStore((s) => s.bootstrap);

  useEffect(() => {
    applyThemeToDocument(theme);
  }, [theme]);

  useEffect(() => {
    void bootstrap();
  }, [bootstrap]);

  return (
    <PlatformProvider>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider delayDuration={250}>
          <HashRouter>
            <StudioBootGate />
            <Toaster />
          </HashRouter>
        </TooltipProvider>
      </QueryClientProvider>
    </PlatformProvider>
  );
}

export default App;
