import React, { Suspense, createContext, useContext } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import {
  Code2,
  Copy,
  ExternalLink,
  Info,
  Layers,
  Map as MapIcon,
  Palette,
  Shield,
  SlidersHorizontal,
  X,
} from 'lucide-react';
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
  const navigate = useNavigate();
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

  const openEntityDetail = () => {
    if (!selectedEntity) return;
    if (selectedEntity.kind === 'layer') {
      navigate(`/layers/${encodeURIComponent(selectedEntity.id)}`);
    } else if (selectedEntity.kind === 'layerGroup') {
      navigate(`/layer-groups/${encodeURIComponent(selectedEntity.id)}`);
    } else if (selectedEntity.kind === 'style') {
      navigate(`/styles/${encodeURIComponent(selectedEntity.id)}`);
    } else if (selectedEntity.kind === 'store') {
      navigate(`/stores/${encodeURIComponent(selectedEntity.id)}`);
    } else if (selectedEntity.kind === 'workspace') {
      navigate(`/workspaces/${encodeURIComponent(selectedEntity.id)}`);
    } else if (selectedEntity.kind === 'aclRule') {
      navigate('/acl');
    }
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
      {/* Studio 2.0 Header */}
      <div className="flex items-center justify-between gap-2 px-3 py-2.5 border-b border-border-subtle bg-bg-surface/70">
        <div className="min-w-0 flex items-center gap-2">
          <SlidersHorizontal className="h-3.5 w-3.5 text-accent shrink-0" />
          <span className="text-[11px] font-semibold uppercase tracking-wider text-text-secondary truncate">
            {t('inspector.title')}
          </span>
          {selectedEntity && (
            <Badge variant="default" className="text-[10px] py-0 truncate max-w-[130px]">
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
        <div className="shrink-0 px-2.5 py-2 border-b border-border-subtle bg-bg-panel">
          <TabsList variant="segmented" className="grid w-full grid-cols-4">
            <TabsTrigger variant="segmented" value="layer" className="px-1.5 text-[11px]">
              <Layers className="h-3 w-3 shrink-0" />
              <span className="truncate">{t('inspector.tabLayer')}</span>
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="style" className="px-1.5 text-[11px]">
              <Palette className="h-3 w-3 shrink-0" />
              <span className="truncate">{t('inspector.tabStyle')}</span>
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="code" className="px-1.5 text-[11px]">
              <Code2 className="h-3 w-3 shrink-0" />
              <span className="truncate">{t('inspector.tabCode')}</span>
            </TabsTrigger>
            <TabsTrigger variant="segmented" value="acl" className="px-1.5 text-[11px]">
              <Shield className="h-3 w-3 shrink-0" />
              <span className="truncate">{t('inspector.tabAcl')}</span>
            </TabsTrigger>
          </TabsList>
        </div>

        <div className="flex-1 overflow-auto p-3">
          {!selectedEntity && !slots[inspectorTab] ? (
            <div className="flex h-full flex-col items-center justify-center text-center px-5 gap-3">
              <div className="flex h-11 w-11 items-center justify-center rounded-xl border border-border-subtle bg-bg-surface text-accent shadow-xs">
                <Info className="h-5 w-5" />
              </div>
              <p className="text-xs text-text-muted leading-relaxed max-w-[240px]">
                {t('inspector.noSelection')}
              </p>
            </div>
          ) : (
            <>
              <TabsContent value="layer" className="space-y-3">
                {slots.layer ??
                  (selectedEntity && (
                    <div className="space-y-3">
                      <div className="rounded-xl border border-border-subtle bg-bg-surface p-3 shadow-xs space-y-2 text-xs">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-text-muted">{t('inspector.entityKind')}</span>
                          <Badge variant="default">{selectedEntity.kind}</Badge>
                        </div>
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-text-muted shrink-0">{t('inspector.entityName')}</span>
                          <span className="font-mono text-text-primary truncate font-medium">
                            {selectedEntity.name}
                          </span>
                        </div>
                        {selectedEntity.workspaceName && (
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-text-muted shrink-0">
                              {t('inspector.entityWorkspace')}
                            </span>
                            <span className="font-mono text-text-secondary truncate">
                              {selectedEntity.workspaceName}
                            </span>
                          </div>
                        )}
                      </div>

                      {/* Quick Actions */}
                      <div className="flex items-center gap-2">
                        {(selectedEntity.kind === 'layer' ||
                          selectedEntity.kind === 'layerGroup') && (
                          <Button
                            size="sm"
                            variant="primary"
                            leftIcon={<MapIcon className="h-3.5 w-3.5" />}
                            className="flex-1"
                            onClick={() =>
                              navigate(`/map?layer=${encodeURIComponent(selectedEntity.name)}`)
                            }
                          >
                            {t('inspector.openInMap')}
                          </Button>
                        )}
                        <Button
                          size="sm"
                          variant="outline"
                          leftIcon={<ExternalLink className="h-3.5 w-3.5" />}
                          className="flex-1"
                          onClick={openEntityDetail}
                        >
                          {t('inspector.openEditor')}
                        </Button>
                      </div>

                      {(selectedEntity.kind === 'layer' ||
                        selectedEntity.kind === 'layerGroup') && (
                        <div className="space-y-2">
                          <div className="text-[11px] font-semibold uppercase tracking-wider text-text-muted px-0.5">
                            {t('inspector.copyServiceUrls')}
                          </div>
                          <div className="space-y-1.5">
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
                                className="group flex w-full items-center justify-between gap-2 rounded-lg border border-border-subtle bg-bg-surface px-3 py-2 text-left hover:border-accent/40 hover:bg-bg-hover transition-colors cursor-pointer"
                              >
                                <div className="min-w-0 flex-1">
                                  <div className="text-xs font-medium text-text-primary">
                                    {item.label}
                                  </div>
                                  <div className="font-mono text-[10px] text-text-muted truncate">
                                    {item.url}
                                  </div>
                                </div>
                                <Copy className="h-3.5 w-3.5 text-text-muted group-hover:text-accent shrink-0 transition-colors" />
                              </button>
                            ))}
                          </div>
                        </div>
                      )}
                    </div>
                  ))}
              </TabsContent>

              <TabsContent value="style" className="space-y-2.5">
                {slots.style ?? (
                  <div className="rounded-xl border border-border-subtle bg-bg-surface p-3.5 shadow-xs flex items-start gap-2.5 text-xs text-text-secondary leading-relaxed">
                    <Palette className="h-4 w-4 text-status-sync shrink-0 mt-0.5" />
                    <span>{t('inspector.authoritativePreviewNote')}</span>
                  </div>
                )}
              </TabsContent>

              <TabsContent value="code" className="h-full min-h-[260px]">
                {slots.code ?? (
                  <div className="rounded-xl overflow-hidden border border-border-subtle bg-bg-surface shadow-xs">
                    <Suspense
                      fallback={
                        <div className="p-4 text-xs text-text-muted">{t('common.loading')}</div>
                      }
                    >
                      <LazyMonacoCodeEditor
                        language="json"
                        readOnly
                        height={320}
                        value={JSON.stringify(selectedEntity ?? {}, null, 2)}
                      />
                    </Suspense>
                  </div>
                )}
              </TabsContent>

              <TabsContent value="acl" className="space-y-2.5">
                {slots.acl ?? (
                  <div className="rounded-xl border border-border-subtle bg-bg-surface p-3.5 shadow-xs flex items-start gap-2.5 text-xs text-text-secondary leading-relaxed">
                    <Shield className="h-4 w-4 text-status-info shrink-0 mt-0.5" />
                    <span>{t('inspector.aclDefaultNote')}</span>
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
