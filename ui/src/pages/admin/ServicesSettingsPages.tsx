import { useEffect, useState } from 'react';
import { useSearchParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Globe,
  HardDrive,
  Laptop,
  Lock,
  Network,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ServerCog,
  Settings,
  ShieldAlert,
  Sliders,
  Trash2,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type GlobalSettings,
  type ServiceConfig,
  type ServiceType,
} from '@/api';
import { usePlatform, type TrayEngineStatus } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  Input,
  Select,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Textarea,
} from '@/components/ui';
import { AdminPageHeader, CopyInlineButton, FieldLabel, RefreshButton, StatusPill } from './shared';

const SERVICE_TYPES: Array<{ type: ServiceType; label: string; desc: string }> = [
  { type: 'WMS', label: 'WMS 1.1.1 / 1.3.0', desc: 'Web Map Service rendering, GetFeatureInfo & GetLegendGraphic.' },
  { type: 'WFS', label: 'WFS 1.1.0 / 2.0.0', desc: 'Streaming vector queries, GML/GeoJSON/CSV export & WFS-T transactions.' },
  { type: 'WCS', label: 'WCS 2.0.1', desc: 'Multi-band raster coverage subsetting, scaling & COG output.' },
  { type: 'WMTS', label: 'WMTS / XYZ / TMS', desc: 'Tiled raster & MVT vector tile delivery backed by L1/L2 cache.' },
  { type: 'OGCAPI', label: 'OGC API Suite', desc: 'Features, Tiles, Maps, Styles, Coverages & Processes REST/JSON APIs.' },
];

const PRESET_SRS = ['EPSG:4326', 'EPSG:3857', 'EPSG:4490', 'EPSG:4525', 'EPSG:4547', 'CRS:84'];

function createDefaultServiceConfig(serviceType: ServiceType, workspaceId?: string): ServiceConfig {
  return {
    workspace_id: workspaceId ?? null,
    service_type: serviceType,
    enabled: true,
    title: `GeoServer-RS ${serviceType} Service`,
    abstract_text: '',
    cite_compliant: false,
    max_features: serviceType === 'WFS' ? 100000 : undefined,
    max_rendering_time_secs: 60,
    max_rendering_memory_mb: 256,
    srs_allowlist: ['EPSG:4326', 'EPSG:3857', 'EPSG:4490'],
    settings: {},
  };
}

export function ServicesPage() {
  const [searchParams, setSearchParams] = useSearchParams();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const initialWs = searchParams.get('workspace') ?? '__global__';
  const [workspaceScope, setWorkspaceScope] = useState<string>(initialWs);
  const [activeService, setActiveService] = useState<ServiceType>('WMS');
  const [draft, setDraft] = useState<ServiceConfig>(() => createDefaultServiceConfig('WMS'));
  const [srsInput, setSrsInput] = useState('');

  useEffect(() => {
    const paramWs = searchParams.get('workspace') ?? '__global__';
    setWorkspaceScope(paramWs);
  }, [searchParams]);

  const workspaceIdParam = workspaceScope === '__global__' ? undefined : workspaceScope;

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const servicesQuery = useQuery({
    queryKey: queryKeys.services(activeInstanceId, workspaceIdParam),
    queryFn: () => apiClient.services.list(workspaceIdParam),
    retry: false,
  });

  const workspaces = workspacesQuery.data?.items ?? [];
  const activeWsName = workspaces.find((w) => w.id === workspaceIdParam)?.name;

  useEffect(() => {
    const list = servicesQuery.data ?? [];
    const match = list.find((s) => s.service_type === activeService);
    setDraft(
      match
        ? {
            ...match,
            srs_allowlist: [...(match.srs_allowlist ?? [])],
            settings: { ...(match.settings ?? {}) },
          }
        : createDefaultServiceConfig(activeService, workspaceIdParam),
    );
  }, [servicesQuery.data, activeService, workspaceIdParam]);

  const saveMutation = useMutation({
    mutationFn: () => apiClient.services.update(activeService, draft, workspaceIdParam),
    onSuccess: (saved) => {
      toast.success(
        `${saved.service_type} configuration saved`,
        activeWsName ? `Workspace override: ${activeWsName}` : 'Global default',
      );
      void queryClient.invalidateQueries({
        queryKey: queryKeys.services(activeInstanceId, workspaceIdParam),
      });
    },
  });

  const endpointUrl =
    activeService === 'WMS'
      ? apiClient.ogc.wmsBaseUrl(activeWsName)
      : activeService === 'WFS'
        ? apiClient.ogc.wfsBaseUrl(activeWsName)
        : activeService === 'WCS'
          ? apiClient.ogc.wcsBaseUrl(activeWsName)
          : activeService === 'WMTS'
            ? apiClient.ogc.wmtsBaseUrl(activeWsName)
            : apiClient.ogc.ogcApiFeaturesUrl(activeWsName);

  const setExtraSetting = (key: string, value: unknown) => {
    setDraft((prev) => ({ ...prev, settings: { ...prev.settings, [key]: value } }));
  };

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="OGC Services Configuration"
        subtitle="Configure global defaults or per-workspace virtual service overrides for WMS, WFS, WCS, WMTS, and OGC API."
        icon={<ServerCog className="h-4 w-4" />}
        badge={
          <Badge variant={workspaceIdParam ? 'warning' : 'default'}>
            {activeWsName ? `Workspace: ${activeWsName}` : 'Global Scope'}
          </Badge>
        }
        actions={
          <>
            <div className="w-56">
              <Select
                size="sm"
                value={workspaceScope}
                onValueChange={(v) => {
                  setWorkspaceScope(v);
                  if (v === '__global__') {
                    setSearchParams({});
                  } else {
                    setSearchParams({ workspace: v });
                  }
                }}
                options={[
                  { value: '__global__', label: 'Global Service Defaults' },
                  ...workspaces.map((w) => ({
                    value: w.id,
                    label: `Workspace: ${w.name}`,
                    description: w.isolated ? 'Isolated virtual service' : undefined,
                  })),
                ]}
              />
            </div>
            <RefreshButton
              loading={servicesQuery.isFetching}
              onClick={() => void servicesQuery.refetch()}
            />
            <Button
              size="sm"
              variant="primary"
              loading={saveMutation.isPending}
              leftIcon={<Save className="h-3.5 w-3.5" />}
              onClick={() => saveMutation.mutate()}
            >
              Save {activeService}
            </Button>
          </>
        }
      />

      <Tabs
        value={activeService}
        onValueChange={(v) => setActiveService(v as ServiceType)}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <TabsList className="shrink-0">
          {SERVICE_TYPES.map((st) => {
            const cfg = servicesQuery.data?.find((c) => c.service_type === st.type);
            return (
              <TabsTrigger key={st.type} value={st.type}>
                <Globe className="h-3.5 w-3.5" />
                <span>{st.label}</span>
                {cfg && (
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${cfg.enabled ? 'bg-status-ok' : 'bg-text-muted'}`}
                  />
                )}
              </TabsTrigger>
            );
          })}
        </TabsList>

        {SERVICE_TYPES.map((st) => (
          <TabsContent key={st.type} value={st.type} className="flex-1 overflow-auto p-4 space-y-4">
            {/* Endpoint & Status Banner */}
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border-subtle bg-bg-surface px-3.5 py-2.5 text-xs">
              <div className="flex items-center gap-2 min-w-0">
                <StatusPill enabled={draft.enabled} />
                <span className="text-text-muted">{st.desc}</span>
              </div>
              <div className="flex items-center gap-1.5">
                <code className="rounded bg-bg-input px-2 py-0.5 font-mono text-[11px] text-accent">
                  {endpointUrl}
                </code>
                <CopyInlineButton value={endpointUrl} size="icon-sm" />
              </div>
            </div>

            <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
              {/* Identification & Compliance */}
              <Card>
                <CardHeader className="py-2.5">
                  <CardTitle className="text-xs">Service Identification &amp; Governance</CardTitle>
                </CardHeader>
                <CardContent className="space-y-3">
                  <div className="space-y-2.5 rounded-md border border-border-subtle bg-bg-panel/40 p-3">
                    <Switch
                      checked={draft.enabled}
                      onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                      label={`Enable ${st.type} Endpoint`}
                      description="Disable to immediately return 404/ServiceDisabled for this protocol."
                    />
                    <div className="border-t border-border-subtle pt-2.5">
                      <Switch
                        checked={draft.cite_compliant}
                        onCheckedChange={(v) => setDraft({ ...draft, cite_compliant: v })}
                        label="Strict OGC CITE Compliance Mode"
                        description="Enforces strict axis order, parameter validation, and OWS exception schemas."
                      />
                    </div>
                  </div>

                  <div>
                    <FieldLabel>Capabilities Title</FieldLabel>
                    <Input
                      value={draft.title}
                      onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                    />
                  </div>
                  <div>
                    <FieldLabel>Abstract</FieldLabel>
                    <Textarea
                      value={draft.abstract_text ?? ''}
                      onChange={(e) => setDraft({ ...draft, abstract_text: e.target.value })}
                    />
                  </div>
                </CardContent>
              </Card>

              {/* Limits & SRS Allowlist */}
              <Card>
                <CardHeader className="py-2.5">
                  <CardTitle className="text-xs">Resource Limits &amp; SRS Allowlist</CardTitle>
                </CardHeader>
                <CardContent className="space-y-3">
                  <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
                    <div>
                      <FieldLabel>Max Features</FieldLabel>
                      <Input
                        inputSize="sm"
                        type="number"
                        min={1}
                        value={draft.max_features ?? 100000}
                        onChange={(e) =>
                          setDraft({ ...draft, max_features: Number(e.target.value) || undefined })
                        }
                      />
                    </div>
                    <div>
                      <FieldLabel>Max Render Time (s)</FieldLabel>
                      <Input
                        inputSize="sm"
                        type="number"
                        min={1}
                        value={draft.max_rendering_time_secs ?? 60}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            max_rendering_time_secs: Number(e.target.value) || undefined,
                          })
                        }
                      />
                    </div>
                    <div>
                      <FieldLabel>Max Memory (MB)</FieldLabel>
                      <Input
                        inputSize="sm"
                        type="number"
                        min={16}
                        value={draft.max_rendering_memory_mb ?? 256}
                        onChange={(e) =>
                          setDraft({
                            ...draft,
                            max_rendering_memory_mb: Number(e.target.value) || undefined,
                          })
                        }
                      />
                    </div>
                  </div>

                  <div>
                    <FieldLabel hint="Limits advertised CRSs in GetCapabilities">
                      Allowed SRS List
                    </FieldLabel>
                    <div className="flex items-center gap-1.5 mb-2">
                      <Input
                        inputSize="sm"
                        className="font-mono"
                        placeholder="e.g. EPSG:4490"
                        value={srsInput}
                        onChange={(e) => setSrsInput(e.target.value)}
                      />
                      <Button
                        size="sm"
                        variant="secondary"
                        leftIcon={<Plus className="h-3 w-3" />}
                        onClick={() => {
                          const code = srsInput.trim().toUpperCase();
                          if (!code) return;
                          const cur = draft.srs_allowlist ?? [];
                          if (!cur.includes(code)) {
                            setDraft({ ...draft, srs_allowlist: [...cur, code] });
                          }
                          setSrsInput('');
                        }}
                      >
                        Add
                      </Button>
                    </div>
                    <div className="flex flex-wrap gap-1 mb-2">
                      {PRESET_SRS.map((code) => {
                        const included = (draft.srs_allowlist ?? []).includes(code);
                        return (
                          <Button
                            key={code}
                            size="xs"
                            variant={included ? 'subtle' : 'ghost'}
                            onClick={() => {
                              const cur = draft.srs_allowlist ?? [];
                              setDraft({
                                ...draft,
                                srs_allowlist: included
                                  ? cur.filter((c) => c !== code)
                                  : [...cur, code],
                              });
                            }}
                          >
                            {included ? '✓ ' : '+ '}
                            {code}
                          </Button>
                        );
                      })}
                    </div>
                    <div className="flex flex-wrap gap-1.5 rounded border border-border-subtle bg-bg-panel/40 p-2">
                      {(draft.srs_allowlist ?? []).map((code) => (
                        <Badge key={code} variant="outline" className="font-mono gap-1">
                          {code}
                          <button
                            type="button"
                            onClick={() =>
                              setDraft({
                                ...draft,
                                srs_allowlist: (draft.srs_allowlist ?? []).filter((c) => c !== code),
                              })
                            }
                            className="hover:text-status-err cursor-pointer"
                          >
                            ×
                          </button>
                        </Badge>
                      ))}
                    </div>
                  </div>
                </CardContent>
              </Card>

              {/* Protocol-Specific Settings */}
              <Card className="lg:col-span-2">
                <CardHeader className="py-2.5">
                  <CardTitle className="flex items-center gap-1.5 text-xs">
                    <Sliders className="h-3.5 w-3.5 text-accent" />
                    {st.type} Protocol-Specific Options
                  </CardTitle>
                </CardHeader>
                <CardContent className="grid grid-cols-1 md:grid-cols-3 gap-3">
                  {st.type === 'WMS' && (
                    <>
                      <div>
                        <FieldLabel>Raster Interpolation</FieldLabel>
                        <Select
                          size="sm"
                          value={String(draft.settings.interpolation ?? 'BILINEAR')}
                          onValueChange={(v) => setExtraSetting('interpolation', v)}
                          options={[
                            { value: 'NEAREST', label: 'Nearest Neighbor' },
                            { value: 'BILINEAR', label: 'Bilinear' },
                            { value: 'BICUBIC', label: 'Bicubic' },
                          ]}
                        />
                      </div>
                      <div>
                        <FieldLabel>Max GetMap Width/Height (px)</FieldLabel>
                        <Input
                          inputSize="sm"
                          type="number"
                          value={Number(draft.settings.max_dimension_px ?? 4096)}
                          onChange={(e) => setExtraSetting('max_dimension_px', Number(e.target.value))}
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={draft.settings.antialiasing !== false}
                          onCheckedChange={(v) => setExtraSetting('antialiasing', v)}
                          label="Subpixel Anti-Aliasing"
                        />
                      </div>
                    </>
                  )}

                  {st.type === 'WFS' && (
                    <>
                      <div>
                        <FieldLabel>Service Level</FieldLabel>
                        <Select
                          size="sm"
                          value={String(draft.settings.service_level ?? 'TRANSACTIONAL')}
                          onValueChange={(v) => setExtraSetting('service_level', v)}
                          options={[
                            { value: 'BASIC', label: 'BASIC (Read-only)' },
                            { value: 'COMPLETE', label: 'COMPLETE (Stored Queries)' },
                            { value: 'TRANSACTIONAL', label: 'TRANSACTIONAL (WFS-T Enabled)' },
                          ]}
                        />
                      </div>
                      <div>
                        <FieldLabel>Default Output Format</FieldLabel>
                        <Select
                          size="sm"
                          value={String(draft.settings.default_format ?? 'application/geo+json')}
                          onValueChange={(v) => setExtraSetting('default_format', v)}
                          options={[
                            { value: 'application/geo+json', label: 'GeoJSON (application/geo+json)' },
                            { value: 'application/gml+xml; version=3.2', label: 'GML 3.2' },
                            { value: 'text/csv', label: 'CSV' },
                            { value: 'application/flatgeobuf', label: 'FlatGeobuf' },
                          ]}
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={draft.settings.streaming_output !== false}
                          onCheckedChange={(v) => setExtraSetting('streaming_output', v)}
                          label="Zero-Buffer Streaming Export"
                        />
                      </div>
                    </>
                  )}

                  {st.type === 'WCS' && (
                    <>
                      <div>
                        <FieldLabel>Overview Policy</FieldLabel>
                        <Select
                          size="sm"
                          value={String(draft.settings.overview_policy ?? 'QUALITY')}
                          onValueChange={(v) => setExtraSetting('overview_policy', v)}
                          options={[
                            { value: 'QUALITY', label: 'QUALITY (High Fidelity)' },
                            { value: 'SPEED', label: 'SPEED (Fast Overview)' },
                            { value: 'NONE', label: 'NONE (Native Resolution)' },
                          ]}
                        />
                      </div>
                      <div>
                        <FieldLabel>Max Output Size (MB)</FieldLabel>
                        <Input
                          inputSize="sm"
                          type="number"
                          value={Number(draft.settings.max_output_mb ?? 512)}
                          onChange={(e) => setExtraSetting('max_output_mb', Number(e.target.value))}
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={draft.settings.subsampling_enabled !== false}
                          onCheckedChange={(v) => setExtraSetting('subsampling_enabled', v)}
                          label="Allow Scaling & Subsampling"
                        />
                      </div>
                    </>
                  )}

                  {st.type === 'WMTS' && (
                    <>
                      <div>
                        <FieldLabel>Default GridSet</FieldLabel>
                        <Select
                          size="sm"
                          value={String(draft.settings.default_gridset ?? 'WebMercatorQuad')}
                          onValueChange={(v) => setExtraSetting('default_gridset', v)}
                          options={[
                            { value: 'WebMercatorQuad', label: 'WebMercatorQuad (EPSG:3857)' },
                            { value: 'WorldCRS84Quad', label: 'WorldCRS84Quad (CRS:84)' },
                            { value: 'CGCS2000_Tianditu', label: 'CGCS2000 Tianditu (EPSG:4490)' },
                          ]}
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={draft.settings.direct_wms_integration !== false}
                          onCheckedChange={(v) => setExtraSetting('direct_wms_integration', v)}
                          label="WMS tiled=true Cache Integration"
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={draft.settings.empty_tile_optimization !== false}
                          onCheckedChange={(v) => setExtraSetting('empty_tile_optimization', v)}
                          label="Empty Tile Fast-Path"
                        />
                      </div>
                    </>
                  )}

                  {st.type === 'OGCAPI' && (
                    <>
                      <div>
                        <FieldLabel>Default Page Limit</FieldLabel>
                        <Input
                          inputSize="sm"
                          type="number"
                          value={Number(draft.settings.default_limit ?? 100)}
                          onChange={(e) => setExtraSetting('default_limit', Number(e.target.value))}
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={draft.settings.html_views_enabled !== false}
                          onCheckedChange={(v) => setExtraSetting('html_views_enabled', v)}
                          label="Offline HTML Views (MiniJinja)"
                        />
                      </div>
                      <div className="flex items-end pb-1">
                        <Switch
                          checked={draft.settings.processes_enabled !== false}
                          onCheckedChange={(v) => setExtraSetting('processes_enabled', v)}
                          label="OGC API Processes Execution"
                        />
                      </div>
                    </>
                  )}
                </CardContent>
              </Card>
            </div>
          </TabsContent>
        ))}
      </Tabs>
    </div>
  );
}

/* -------------------------------------------------------------------------- */
/* Global Settings Page (incl. Proxy, TLS, QoS & Desktop Workstation Options) */
/* -------------------------------------------------------------------------- */

const DEFAULT_GLOBAL_SETTINGS: GlobalSettings = {
  proxy_base_url: '',
  contact_organization: 'GeoServer-RS Operations',
  contact_person: '',
  contact_email: '',
  charset: 'UTF-8',
  num_decimals: 6,
  verbose_exceptions: false,
  default_language: 'zh-CN',
  audit_retention_days: 90,
  rate_limit_enabled: true,
  max_concurrent_renders: 16,
};

export function SettingsPage() {
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const localSession = useInstanceStore((s) => s.localSession);

  const [draft, setDraft] = useState<GlobalSettings>(DEFAULT_GLOBAL_SETTINGS);
  const [trustedProxies, setTrustedProxies] = useState<string[]>(['127.0.0.1/32', '10.0.0.0/8']);
  const [newProxy, setNewProxy] = useState('');
  const [tlsEnabled, setTlsEnabled] = useState(false);
  const [tlsCertPath, setTlsCertPath] = useState('');
  const [tlsKeyPath, setTlsKeyPath] = useState('');
  const [tlsAutoReload, setTlsAutoReload] = useState(true);

  // Desktop shell tray / LAN sharing / keep-running state
  const [trayStatus, setTrayStatus] = useState<TrayEngineStatus>({
    supported: platform.isDesktop(),
    running: true,
    keepRunningOnClose: Boolean(localSession?.keepRunningOnClose),
    lanSharingEnabled: Boolean(localSession?.lanSharingEnabled),
    lanBindAddress: '0.0.0.0',
  });
  const [lanBindAddress, setLanBindAddress] = useState('0.0.0.0');
  const [lanSelfSignedTls, setLanSelfSignedTls] = useState(true);
  const [desktopUpdating, setDesktopUpdating] = useState(false);

  const settingsQuery = useQuery({
    queryKey: queryKeys.settings(activeInstanceId),
    queryFn: () => apiClient.settings.get(),
    retry: false,
  });

  useEffect(() => {
    if (settingsQuery.data) {
      setDraft({ ...DEFAULT_GLOBAL_SETTINGS, ...settingsQuery.data });
    }
  }, [settingsQuery.data]);

  useEffect(() => {
    let active = true;
    void platform.getTrayStatus().then((st) => {
      if (!active) return;
      setTrayStatus(st);
      if (st.lanBindAddress) setLanBindAddress(st.lanBindAddress);
    });
    return () => {
      active = false;
    };
  }, [platform]);

  const saveMutation = useMutation({
    mutationFn: () => apiClient.settings.update(draft),
    onSuccess: (updated) => {
      setDraft(updated);
      toast.success('Global settings saved');
      void queryClient.invalidateQueries({ queryKey: queryKeys.settings(activeInstanceId) });
    },
  });

  const reloadCatalogMutation = useMutation({
    mutationFn: () => apiClient.system.reloadCatalog(),
    onSuccess: (res) => {
      toast.success('Catalog reloaded', `Current revision: ${res.revision}`);
      void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
    },
  });

  const resetCachesMutation = useMutation({
    mutationFn: () => apiClient.system.resetCaches(),
    onSuccess: () => {
      toast.success('Resource & L1 caches cleared');
    },
  });

  const handleToggleKeepRunning = async (enabled: boolean) => {
    setDesktopUpdating(true);
    try {
      await platform.setKeepRunningOnClose(enabled);
      setTrayStatus((prev) => ({ ...prev, keepRunningOnClose: enabled }));
      toast.success(
        enabled ? 'Background engine enabled' : 'Background engine disabled',
        enabled
          ? 'Local gs-server engine will stay alive after closing the Studio window (DSK-26).'
          : 'Local engine will shut down cleanly with the desktop window.',
      );
    } catch (err) {
      toast.error('Failed to update desktop setting', err instanceof Error ? err.message : undefined);
    } finally {
      setDesktopUpdating(false);
    }
  };

  const handleToggleLanShare = async (enabled: boolean) => {
    setDesktopUpdating(true);
    try {
      await platform.setLanSharing({
        enabled,
        bindAddress: lanBindAddress.trim() || '0.0.0.0',
        enableTls: lanSelfSignedTls,
      });
      setTrayStatus((prev) => ({
        ...prev,
        lanSharingEnabled: enabled,
        lanBindAddress: lanBindAddress.trim() || '0.0.0.0',
      }));
      toast.success(
        enabled ? 'Desktop LAN sharing enabled' : 'Desktop LAN sharing disabled',
        enabled
          ? `Listening on ${lanBindAddress} with mandatory authentication enforced (DSK-11).`
          : 'Reverted to loopback 127.0.0.1 only.',
      );
    } catch (err) {
      toast.error('Failed to update LAN sharing', err instanceof Error ? err.message : undefined);
    } finally {
      setDesktopUpdating(false);
    }
  };

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Global Settings & Governance"
        subtitle="Contact info, reverse proxy & trusted proxies, TLS certificate reload, QoS limits, and Desktop sidecar lifecycle controls."
        icon={<Settings className="h-4 w-4" />}
        actions={
          <>
            <Button
              size="sm"
              variant="outline"
              loading={reloadCatalogMutation.isPending}
              leftIcon={<RefreshCw className="h-3.5 w-3.5" />}
              onClick={() => reloadCatalogMutation.mutate()}
            >
              Reload Catalog
            </Button>
            <Button
              size="sm"
              variant="outline"
              loading={resetCachesMutation.isPending}
              leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
              onClick={() => resetCachesMutation.mutate()}
            >
              Reset Caches
            </Button>
            <Button
              size="sm"
              variant="primary"
              loading={saveMutation.isPending}
              leftIcon={<Save className="h-3.5 w-3.5" />}
              onClick={() => saveMutation.mutate()}
            >
              Save Settings
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-auto p-4">
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 max-w-6xl">
          {/* Contact & Formatting */}
          <Card>
            <CardHeader className="py-2.5">
              <CardTitle className="text-xs">Contact &amp; Output Formatting</CardTitle>
            </CardHeader>
            <CardContent className="space-y-3">
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <div>
                  <FieldLabel>Organization</FieldLabel>
                  <Input
                    value={draft.contact_organization ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_organization: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>Contact Person</FieldLabel>
                  <Input
                    value={draft.contact_person ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_person: e.target.value })}
                  />
                </div>
              </div>
              <div>
                <FieldLabel>Contact Email</FieldLabel>
                <Input
                  type="email"
                  placeholder="gis-ops@internal.example"
                  value={draft.contact_email ?? ''}
                  onChange={(e) => setDraft({ ...draft, contact_email: e.target.value })}
                />
              </div>
              <div className="grid grid-cols-3 gap-2.5">
                <div>
                  <FieldLabel>Charset</FieldLabel>
                  <Input
                    className="font-mono"
                    value={draft.charset}
                    onChange={(e) => setDraft({ ...draft, charset: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>Coord Decimals</FieldLabel>
                  <Input
                    type="number"
                    min={0}
                    max={15}
                    value={draft.num_decimals}
                    onChange={(e) => setDraft({ ...draft, num_decimals: Number(e.target.value) })}
                  />
                </div>
                <div>
                  <FieldLabel>Default Language</FieldLabel>
                  <Select
                    value={draft.default_language}
                    onValueChange={(v) =>
                      setDraft({ ...draft, default_language: v as GlobalSettings['default_language'] })
                    }
                    options={[
                      { value: 'zh-CN', label: '简体中文 (zh-CN)' },
                      { value: 'en-US', label: 'English (en-US)' },
                    ]}
                  />
                </div>
              </div>
              <div className="rounded-md border border-border-subtle bg-bg-panel/40 p-3">
                <Switch
                  checked={draft.verbose_exceptions}
                  onCheckedChange={(v) => setDraft({ ...draft, verbose_exceptions: v })}
                  label="Verbose OGC Exceptions"
                  description="Include detailed diagnostic messages in OWS exception XML (disable in hardened production)."
                />
              </div>
            </CardContent>
          </Card>

          {/* Reverse Proxy, Trusted Proxies & TLS */}
          <Card>
            <CardHeader className="py-2.5">
              <CardTitle className="flex items-center gap-1.5 text-xs">
                <Network className="h-3.5 w-3.5 text-accent" />
                Reverse Proxy, Trusted Proxies &amp; Built-In TLS
              </CardTitle>
            </CardHeader>
            <CardContent className="space-y-3">
              <div>
                <FieldLabel hint="Rewrites Capabilities & OGC API links">Proxy Base URL</FieldLabel>
                <Input
                  className="font-mono text-xs"
                  placeholder="https://gis.internal.example/geoserver"
                  value={draft.proxy_base_url ?? ''}
                  onChange={(e) => setDraft({ ...draft, proxy_base_url: e.target.value })}
                />
              </div>

              <div>
                <FieldLabel hint="Only these CIDRs may supply Forwarded / X-Forwarded-* headers (CFG-08)">
                  Trusted Proxies
                </FieldLabel>
                <div className="flex items-center gap-1.5 mb-2">
                  <Input
                    inputSize="sm"
                    className="font-mono"
                    placeholder="e.g. 172.16.0.0/12"
                    value={newProxy}
                    onChange={(e) => setNewProxy(e.target.value)}
                  />
                  <Button
                    size="sm"
                    variant="secondary"
                    leftIcon={<Plus className="h-3 w-3" />}
                    onClick={() => {
                      const val = newProxy.trim();
                      if (val && !trustedProxies.includes(val)) {
                        setTrustedProxies([...trustedProxies, val]);
                      }
                      setNewProxy('');
                    }}
                  >
                    Add
                  </Button>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {trustedProxies.map((cidr) => (
                    <Badge key={cidr} variant="outline" className="font-mono gap-1">
                      {cidr}
                      <button
                        type="button"
                        onClick={() => setTrustedProxies(trustedProxies.filter((p) => p !== cidr))}
                        className="hover:text-status-err cursor-pointer"
                      >
                        <Trash2 className="h-2.5 w-2.5" />
                      </button>
                    </Badge>
                  ))}
                </div>
              </div>

              <div className="space-y-2.5 rounded-md border border-border-subtle bg-bg-panel/40 p-3">
                <Switch
                  checked={tlsEnabled}
                  onCheckedChange={setTlsEnabled}
                  label="Built-In Rustls TLS Listener"
                  description="Terminate HTTPS directly inside gs-server without external OpenSSL libraries (CFG-12)."
                />
                {tlsEnabled && (
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 pt-2 border-t border-border-subtle">
                    <div>
                      <FieldLabel>Certificate PEM Path</FieldLabel>
                      <Input
                        inputSize="sm"
                        className="font-mono"
                        placeholder="/etc/geoserver-rs/tls/fullchain.pem"
                        value={tlsCertPath}
                        onChange={(e) => setTlsCertPath(e.target.value)}
                      />
                    </div>
                    <div>
                      <FieldLabel>Private Key PEM Path</FieldLabel>
                      <Input
                        inputSize="sm"
                        className="font-mono"
                        placeholder="/etc/geoserver-rs/tls/privkey.pem"
                        value={tlsKeyPath}
                        onChange={(e) => setTlsKeyPath(e.target.value)}
                      />
                    </div>
                    <div className="sm:col-span-2">
                      <Switch
                        checked={tlsAutoReload}
                        onCheckedChange={setTlsAutoReload}
                        label="Auto-Reload Certificate on File Change"
                      />
                    </div>
                  </div>
                )}
              </div>
            </CardContent>
          </Card>

          {/* QoS Limits & Audit Retention */}
          <Card>
            <CardHeader className="py-2.5">
              <CardTitle className="flex items-center gap-1.5 text-xs">
                <HardDrive className="h-3.5 w-3.5 text-status-info" />
                QoS Resource Governance &amp; Audit Retention
              </CardTitle>
            </CardHeader>
            <CardContent className="space-y-3">
              <div className="rounded-md border border-border-subtle bg-bg-panel/40 p-3">
                <Switch
                  checked={draft.rate_limit_enabled}
                  onCheckedChange={(v) => setDraft({ ...draft, rate_limit_enabled: v })}
                  label="Enable Token-Bucket Rate Limiting & Concurrency Pools"
                  description="Protects render, wfs-export, wcs, and process pools with 429/503 backpressure (QOS-01..04)."
                />
              </div>
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <FieldLabel>Max Concurrent Renders</FieldLabel>
                  <Input
                    type="number"
                    min={1}
                    max={512}
                    value={draft.max_concurrent_renders}
                    onChange={(e) =>
                      setDraft({ ...draft, max_concurrent_renders: Number(e.target.value) })
                    }
                  />
                </div>
                <div>
                  <FieldLabel>Audit Log Retention (days)</FieldLabel>
                  <Input
                    type="number"
                    min={1}
                    max={3650}
                    value={draft.audit_retention_days}
                    onChange={(e) =>
                      setDraft({ ...draft, audit_retention_days: Number(e.target.value) })
                    }
                  />
                </div>
              </div>
              <div className="rounded border border-border-subtle bg-bg-panel/30 p-2.5 text-[11px] text-text-muted space-y-1">
                <div className="flex items-center gap-1.5 font-medium text-text-secondary">
                  <Lock className="h-3 w-3 text-status-ok" />
                  Web Security Hardening Active (B3 / SEC-01..04)
                </div>
                <p>
                  Management API enforces strict Host &amp; Origin validation with CORS disabled; OGC endpoints enforce Host allowlist against DNS rebinding.
                </p>
              </div>
            </CardContent>
          </Card>

          {/* Desktop Sidecar: LAN Share & Keep-Running-On-Close (DSK-11 / DSK-26) */}
          <Card>
            <CardHeader className="py-2.5">
              <CardTitle className="flex items-center gap-1.5 text-xs">
                <Laptop className="h-3.5 w-3.5 text-accent" />
                Desktop Workstation Engine Controls
              </CardTitle>
              <Badge variant={platform.isDesktop() ? 'success' : 'secondary'}>
                {platform.isDesktop() ? 'Tauri Desktop Runtime' : 'Browser Web Console'}
              </Badge>
            </CardHeader>
            <CardContent className="space-y-3">
              {!platform.isDesktop() && (
                <div className="rounded-md border border-border-subtle bg-bg-panel/60 p-2.5 text-[11px] text-text-muted">
                  Connected via Web Browser console. Desktop-only sidecar toggles (LAN Share &amp; Keep Running on Close) activate automatically inside the Tauri Desktop Workstation app.
                </div>
              )}

              <div className="space-y-3 rounded-md border border-border-subtle bg-bg-panel/40 p-3">
                <Switch
                  checked={trayStatus.keepRunningOnClose}
                  disabled={!platform.isDesktop() || desktopUpdating}
                  onCheckedChange={(v) => void handleToggleKeepRunning(v)}
                  label="Keep Local Engine Running After Closing Window (DSK-26)"
                  description="Detaches gs-server sidecar so QGIS/clients stay connected; next desktop launch re-attaches via data-dir lockfile."
                />

                <div className="border-t border-border-subtle pt-3 space-y-2.5">
                  <Switch
                    checked={trayStatus.lanSharingEnabled}
                    disabled={!platform.isDesktop() || desktopUpdating}
                    onCheckedChange={(v) => void handleToggleLanShare(v)}
                    label="Desktop LAN Sharing (Bind 0.0.0.0)"
                    description="Expose local GIS services to teammates on your LAN. Enforces mandatory authentication (DSK-11)."
                  />

                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 pt-1">
                    <div>
                      <FieldLabel>LAN Bind Address</FieldLabel>
                      <Input
                        inputSize="sm"
                        className="font-mono"
                        disabled={!platform.isDesktop() || desktopUpdating}
                        value={lanBindAddress}
                        onChange={(e) => setLanBindAddress(e.target.value)}
                      />
                    </div>
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={lanSelfSignedTls}
                        disabled={!platform.isDesktop() || desktopUpdating}
                        onCheckedChange={setLanSelfSignedTls}
                        label="Auto Self-Signed TLS (CFG-13)"
                      />
                    </div>
                  </div>

                  {trayStatus.lanSharingEnabled && (
                    <div className="flex items-start gap-2 rounded border border-status-warn/40 bg-status-warn/10 p-2 text-[11px] text-status-warn">
                      <ShieldAlert className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                      <span>
                        LAN sharing active on <code className="font-mono">{lanBindAddress}</code>. Anonymous admin access is strictly blocked; share scoped API keys instead of your session token.
                      </span>
                    </div>
                  )}
                </div>
              </div>

              {platform.isDesktop() && (
                <div className="flex items-center justify-between pt-1 text-xs">
                  <span className="text-text-muted font-mono">
                    {localSession
                      ? `PID ${localSession.pid} · 127.0.0.1:${localSession.port} · ${localSession.dataDir}`
                      : 'Engine managed by Tauri supervisor'}
                  </span>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="xs"
                      variant="outline"
                      onClick={() => void platform.restartLocalEngine({ safeMode: true })}
                    >
                      Safe Mode
                    </Button>
                    <Button
                      size="xs"
                      variant="secondary"
                      onClick={() => void platform.restartLocalEngine({ safeMode: false })}
                    >
                      Restart Engine
                    </Button>
                  </div>
                </div>
              )}
            </CardContent>
          </Card>
        </div>
      </div>
    </div>
  );
}
