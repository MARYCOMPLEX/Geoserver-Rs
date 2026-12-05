import React from 'react';
import { useTranslation } from 'react-i18next';
import { Layers, Sparkles } from 'lucide-react';
import { Badge, Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui';
import type { StudioRouteId } from './routes';

export type PageComponent = React.ComponentType;

const registeredPages: Partial<Record<StudioRouteId, PageComponent>> = {};

/**
 * Register one or more Studio/Admin page components against canonical route IDs.
 * Designed so parallel Studio and Admin page workers can plug in cleanly via
 * `ui/src/pages/studio/index.ts` and `ui/src/pages/admin/index.ts`.
 */
export function registerPages(pages: Partial<Record<StudioRouteId, PageComponent>>): void {
  Object.assign(registeredPages, pages);
}

export function getRegisteredPage(id: StudioRouteId): PageComponent | undefined {
  return registeredPages[id];
}

export function DefaultSlotPage({ routeId, navKey }: { routeId: StudioRouteId; navKey: string }) {
  const { t } = useTranslation();
  return (
    <div className="flex h-full w-full items-center justify-center p-6 overflow-auto">
      <Card className="max-w-lg w-full">
        <CardHeader>
          <div className="flex items-center gap-2">
            <Layers className="h-4 w-4 text-accent" />
            <CardTitle>{t(navKey)}</CardTitle>
          </div>
          <Badge variant="default">
            <Sparkles className="h-3 w-3" />
            <span>{routeId}</span>
          </Badge>
        </CardHeader>
        <CardContent className="space-y-2">
          <CardDescription>{t('common.pageNotMountedDesc')}</CardDescription>
          <div className="rounded bg-bg-panel border border-border-subtle px-3 py-2 font-mono text-[11px] text-text-muted">
            registerPages({'{'} '{routeId}': YourPageComponent {'}'})
          </div>
        </CardContent>
      </Card>
    </div>
  );
}
