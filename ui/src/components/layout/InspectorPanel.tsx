import React, { Suspense, createContext, useContext } from 'react';
import { useTranslation } from 'react-i18next';
import { Code2, Copy, Info, Layers, Palette, Shield, X } from 'lucide-react';
import { apiClient } from '@/api/client';
import { usePlatform } from '@/platform';
import { useWorkbenchStore, type InspectorTab } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import { Badge, Button, Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui';

const LazyMonacoCodeEditor = React.lazy(() =>
  import('@/components/editor/MonacoCodeEditor').then((m) => ({ default: m.MonacoCodeEditor })),
);

export interface InspectorSlotOverrides {
  layer?: React.ReactNode;
  style?: React.ReactNode;
  code?: React.ReactNode;
  acl?: React.ReactNode;
  customPanel?: React.ReactNode;
}

const InspectorSlotContext = createContext<InspectorSlotOverrides>({});

export const InspectorSlotProvider = InspectorSlotContext.Provider;

export function useInspectorSlotOverrides(): InspectorSlotOverrides {
  return useContext(InspectorSlotContext);
}

export interface InspectorPanelProps {
  overrides?: InspectorSlotOverrides;
}

export function InspectorPanel({ overrides }: InspectorPanelProps) {
  const { t } = useTranslation();
  const platform = usePlatform();
  const contextOverrides = useInspectorSlotOverrides();
  const slots = { ...contextOverrides, ...overrides };

  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const inspectorTab = useWorkbenchStore((s) => s.inspectorTab);
  const setInspectorTab = useWorkbenchStore((s) => s.setInspectorTab);
  const setInspectorOpen = useWorkbenchStore((s) => s.setInspectorOpen);

  const copyUrl = async (label: string, url: string) => {
    await platform.copyToClipboard(url);
    toast.success(t('inspector.copied'), `${label}: ${url}`);
  };

  if (slots.customPanel) {
    return (
      <aside className="flex h-full w-full flex-col bg-bg-panel border-l border-border-subtle">
        {slots.customPanel}
      </aside>
    );
  }

  return (
    <aside className="flex h-full w-full flex-col bg-bg-panel border-l border-border-subtle">
      {/* Header */}
      <div className="flex items-center justify-between gap-2 px-3 py-2 border-b border-border-subtle">
        <div className="min-w-0 flex items-center gap-1.5">
          <span className="text-[11px] font-semibold uppercase tracking-wider text-text-muted truncate">
            {t('inspector.title')}
          </span>
          {selectedEntity && (
            <Badge variant="default" className="text-[10px] py-0 truncate max-w-[140px]">
              {selectedEntity.name}
            </Badge>
          )}
        </div>
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label={t('common.close')}
          onClick={() => setInspectorOpen(false)}
        >
          <X className="h-3.5 w-3.5" />
        </Button>
      </div>

      {/* Tabs */}
      <Tabs
        value={inspectorTab}
        onValueChange={(v) => setInspectorTab(v as InspectorTab)}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <TabsList className="shrink-0">
          <TabsTrigger value="layer">
            <Layers className="h-3 w-3" />
            <span>{t('inspector.tabLayer')}</span>
          </TabsTrigger>
          <TabsTrigger value="style">
            <Palette className="h-3 w-3" />
            <span>{t('inspector.tabStyle')}</span>
          </TabsTrigger>
          <TabsTrigger value="code">
            <Code2 className="h-3 w-3" />
            <span>{t('inspector.tabCode')}</span>
          </TabsTrigger>
          <TabsTrigger value="acl">
            <Shield className="h-3 w-3" />
            <span>{t('inspector.tabAcl')}</span>
          </TabsTrigger>
        </TabsList>

        <div className="flex-1 overflow-auto p-3">
          {!selectedEntity && !slots[inspectorTab] ? (
            <div className="flex h-full flex-col items-center justify-center text-center px-4 text-xs text-text-muted gap-2">
              <Info className="h-5 w-5 opacity-50" />
              <p>{t('inspector.noSelection')}</p>
            </div>
          ) : (
            <>
              <TabsContent value="layer" className="space-y-3">
                {slots.layer ??
                  (selectedEntity && (
                    <div className="space-y-3">
                      <div className="rounded-md border border-border-subtle bg-bg-surface p-2.5 space-y-1.5 text-xs">
                        <div className="flex items-center justify-between">
                          <span className="text-text-muted">Entity</span>
                          <Badge variant="secondary">{selectedEntity.kind}</Badge>
                        </div>
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-text-muted">Name</span>
                          <span className="font-mono text-text-primary truncate">
                            {selectedEntity.name}
                          </span>
                        </div>
                        {selectedEntity.workspaceName && (
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted">Workspace</span>
                            <span className="font-mono text-text-primary">
                              {selectedEntity.workspaceName}
                            </span>
                          </div>
                        )}
                      </div>

                      {(selectedEntity.kind === 'layer' || selectedEntity.kind === 'layerGroup') && (
                        <div className="space-y-1.5">
                          <div className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                            {t('inspector.copyServiceUrls')}
                          </div>
                          {[
                            {
                              label: 'WMS 1.3.0',
                              url: apiClient.ogc.wmsBaseUrl(selectedEntity.workspaceName),
                            },
                            {
                              label: 'WFS 2.0.0',
                              url: apiClient.ogc.wfsBaseUrl(selectedEntity.workspaceName),
                            },
                            {
                              label: 'WMTS 1.0.0',
                              url: apiClient.ogc.wmtsBaseUrl(selectedEntity.workspaceName),
                            },
                            {
                              label: 'MVT (.pbf)',
                              url: apiClient.ogc.mvtTileUrl(selectedEntity.name),
                            },
                            {
                              label: 'OGC API Features',
                              url: apiClient.ogc.ogcApiFeaturesUrl(selectedEntity.workspaceName),
                            },
                          ].map((item) => (
                            <button
                              key={item.label}
                              type="button"
                              onClick={() => void copyUrl(item.label, item.url)}
                              className="flex w-full items-center justify-between gap-2 rounded border border-border-subtle bg-bg-surface px-2.5 py-1.5 text-xs hover:bg-bg-hover cursor-pointer"
                            >
                              <span className="font-medium text-text-primary">{item.label}</span>
                              <Copy className="h-3 w-3 text-text-muted shrink-0" />
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  ))}
              </TabsContent>

              <TabsContent value="style" className="space-y-2">
                {slots.style ?? (
                  <div className="rounded-md border border-border-subtle bg-bg-surface p-3 text-xs text-text-muted leading-relaxed">
                    {t('inspector.authoritativePreviewNote')}
                  </div>
                )}
              </TabsContent>

              <TabsContent value="code" className="h-full min-h-[260px]">
                {slots.code ?? (
                  <Suspense
                    fallback={
                      <div className="p-3 text-xs text-text-muted">{t('common.loading')}</div>
                    }
                  >
                    <LazyMonacoCodeEditor
                      language="json"
                      readOnly
                      height={320}
                      value={JSON.stringify(selectedEntity ?? {}, null, 2)}
                    />
                  </Suspense>
                )}
              </TabsContent>

              <TabsContent value="acl" className="space-y-2">
                {slots.acl ?? (
                  <div className="rounded-md border border-border-subtle bg-bg-surface p-3 text-xs text-text-muted">
                    Row-level CQL2 filters, column allowlists, and polygon spatial fences apply
                    uniformly across WMS, WFS, WCS, WMTS, MVT, and OGC APIs.
                  </div>
                )}
              </TabsContent>
            </>
          )}
        </div>
      </Tabs>
    </aside>
  );
}
