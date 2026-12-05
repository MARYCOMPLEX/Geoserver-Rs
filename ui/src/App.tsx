import { useEffect } from 'react';
import { HashRouter, Navigate, Route, Routes } from 'react-router-dom';
import { QueryClientProvider } from '@tanstack/react-query';
import { queryClient } from '@/api/query';
import { PlatformProvider } from '@/platform';
import { AppShell } from '@/components/layout';
import { Toaster, TooltipProvider } from '@/components/ui';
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
            <Toaster />
          </HashRouter>
        </TooltipProvider>
      </QueryClientProvider>
    </PlatformProvider>
  );
}

export default App;
