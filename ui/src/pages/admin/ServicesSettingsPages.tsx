import { useEffect, useState } from 'react';
import { useSearchParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Building2,
  Cpu,
  Gauge,
  Globe,
  Laptop,
  Layers,
  LayoutGrid,
  Lock,
  Map,
  Network,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ServerCog,
  Settings,
  Share2,
  ShieldAlert,
  ShieldCheck,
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
  Textarea,
  cn,
} from '@/components/ui';
import { useStudioTr } from '@/pages/studio/studioUtils';
import { AdminPageHeader, CopyInlineButton, FieldLabel, RefreshButton, StatusPill } from './shared';

interface ServiceDescriptor {
  type: ServiceType;
  shortLabel: string;
  label: string;
  descEn: string;
  descZh: string;
  defaultQuotaHintEn: string;
  defaultQuotaHintZh: string;
  icon: typeof Globe;
}

const SERVICE_TYPES: ServiceDescriptor[] = [
  {
    type: 'WMS',
    shortLabel: 'WMS',
    label: 'WMS 1.1.1 / 1.3.0',
    descEn: 'Server-side map rendering, GetFeatureInfo queries, and GetLegendGraphic legends.',
    descZh: '服务端栅格出图、GetFeatureInfo 查询与 GetLegendGraphic 图例生成。',
    defaultQuotaHintEn: '4096px · 60s · 256MB',
    defaultQuotaHintZh: '4096px · 60s · 256MB',
    icon: Map,
  },
  {
    type: 'WFS',
    shortLabel: 'WFS',
    label: 'WFS 1.1.0 / 2.0.0',
    descEn: 'Streaming vector queries, GeoJSON/GML/CSV export, and WFS-T editing.',
    descZh: '流式矢量查询、GeoJSON/GML/CSV 导出与 WFS-T 事务编辑。',
    defaultQuotaHintEn: '100k features · Streaming',
    defaultQuotaHintZh: '100k 要素 · 流式输出',
    icon: Share2,
  },
  {
    type: 'WCS',
    shortLabel: 'WCS',
    label: 'WCS 2.0.1',
    descEn: 'Multi-band coverage subsetting, resampling, and GeoTIFF / COG output.',
    descZh: '多波段栅格覆盖裁剪、重采样缩放与 GeoTIFF / COG 输出。',
    defaultQuotaHintEn: '512MB max output',
    defaultQuotaHintZh: '512MB 输出上限',
    icon: Layers,
  },
  {
    type: 'WMTS',
    shortLabel: 'WMTS',
    label: 'WMTS / XYZ / TMS',
    descEn: 'High-concurrency raster and MVT vector tiles powered by L1 memory & L2 disk caches.',
    descZh: '由 L1 内存与 L2 磁盘驱动的高并发栅格与 MVT 矢量瓦片服务。',
    defaultQuotaHintEn: 'L1/L2 tile cache',
    defaultQuotaHintZh: 'L1/L2 瓦片缓存加速',
    icon: LayoutGrid,
  },
  {
    type: 'OGCAPI',
    shortLabel: 'OGC API',
    label: 'OGC API Suite',
    descEn: 'Modern REST/JSON suite: Features, Tiles, Maps, Styles, and Coverages.',
    descZh: '现代 REST/JSON 协议族：Features、Tiles、Maps、Styles 与 Coverages。',
    defaultQuotaHintEn: '100/page · Offline HTML',
    defaultQuotaHintZh: '每页 100 条 · 离线 HTML',
    icon: Globe,
  },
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

function summarizeServiceQuota(
  st: ServiceDescriptor,
  cfg: ServiceConfig | undefined,
  tr: (en: string, zh: string) => string,
): string {
  const defaultHint = tr(st.defaultQuotaHintEn, st.defaultQuotaHintZh);
  if (!cfg) return defaultHint;
  const parts: string[] = [];
  if (st.type === 'WFS' && cfg.max_features) {
    parts.push(
      tr(
        `${cfg.max_features.toLocaleString()} features`,
        `${cfg.max_features.toLocaleString()} 要素`,
      ),
    );
  }
  if (cfg.max_rendering_time_secs) {
    parts.push(tr(`${cfg.max_rendering_time_secs}s timeout`, `${cfg.max_rendering_time_secs}s 超时`));
  }
  if (cfg.max_rendering_memory_mb) {
    parts.push(`${cfg.max_rendering_memory_mb}MB`);
  }
  if (cfg.srs_allowlist && cfg.srs_allowlist.length > 0) {
    parts.push(`${cfg.srs_allowlist.length} SRS`);
  }
  return parts.length > 0 ? parts.join(' · ') : defaultHint;
}

export function ServicesPage() {
  const tr = useStudioTr();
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
  const serviceConfigs = servicesQuery.data ?? [];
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
        tr(`${saved.service_type} protocol settings saved`, `${saved.service_type} 协议配置已保存`),
        activeWsName
          ? tr(`Workspace override: ${activeWsName}`, `工作区覆写：${activeWsName}`)
          : tr('Global default configuration', '全局默认配置'),
      );
      void queryClient.invalidateQueries({
        queryKey: queryKeys.services(activeInstanceId, workspaceIdParam),
      });
    },
  });

  const quickToggleMutation = useMutation({
    mutationFn: ({ serviceType, enabled }: { serviceType: ServiceType; enabled: boolean }) => {
      const existing = serviceConfigs.find((s) => s.service_type === serviceType);
      const base = existing
        ? {
            ...existing,
            srs_allowlist: [...(existing.srs_allowlist ?? [])],
            settings: { ...(existing.settings ?? {}) },
          }
        : createDefaultServiceConfig(serviceType, workspaceIdParam);
      return apiClient.services.update(serviceType, { ...base, enabled }, workspaceIdParam);
    },
    onSuccess: (saved) => {
      if (saved.service_type === activeService) {
        setDraft((prev) => ({ ...prev, enabled: saved.enabled }));
      }
      toast.success(
        saved.enabled
          ? tr(`${saved.service_type} enabled`, `${saved.service_type} 已启用`)
          : tr(`${saved.service_type} disabled`, `${saved.service_type} 已停用`),
        activeWsName
          ? tr(`Workspace: ${activeWsName}`, `工作区：${activeWsName}`)
          : tr('Global default scope', '全局默认作用域'),
      );
      void queryClient.invalidateQueries({
        queryKey: queryKeys.services(activeInstanceId, workspaceIdParam),
      });
    },
  });

  const activeDescriptor =
    SERVICE_TYPES.find((s) => s.type === activeService) ?? SERVICE_TYPES[0]!;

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

  const enabledServiceCount = SERVICE_TYPES.filter((st) => {
    const cfg = serviceConfigs.find((c) => c.service_type === st.type);
    return cfg ? cfg.enabled : true;
  }).length;

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title={tr('Per-Workspace OGC Services', '分工作区 OGC 协议治理')}
        subtitle={tr(
          'Configure WMS, WFS, WCS, WMTS, and OGC API toggles, resource quotas, and SRS allowlists globally or per workspace.',
          '按全局默认或独立工作区虚拟服务精细管控 WMS、WFS、WCS、WMTS 与 OGC API 的启停、资源限额与坐标系白名单。',
        )}
        icon={<ServerCog className="h-5 w-5" />}
        badge={
          <div className="flex items-center gap-2">
            <Badge variant={workspaceIdParam ? 'warning' : 'default'} dot>
              {activeWsName
                ? tr(`Workspace override: ${activeWsName}`, `工作区覆写：${activeWsName}`)
                : tr('Global default scope', '全局默认作用域')}
            </Badge>
            <Badge variant="success">
              {tr(`${enabledServiceCount}/5 active`, `${enabledServiceCount}/5 协议在线`)}
            </Badge>
          </div>
        }
        actions={
          <>
            <div className="w-64">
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
                  { value: '__global__', label: tr('Global Default (Global)', '全局默认服务 (Global)') },
                  ...workspaces.map((w) => ({
                    value: w.id,
                    label: tr(`Workspace: ${w.name}`, `工作区：${w.name}`),
                    description: w.isolated
                      ? tr('Isolated virtual service', '隔离虚拟服务')
                      : tr('Shared workspace override', '共享工作区覆写'),
                  })),
                ]}
              />
            </div>
            <RefreshButton
              loading={servicesQuery.isFetching}
              onClick={() => void servicesQuery.refetch()}
              label={tr('Refresh', '刷新')}
            />
            <Button
              size="sm"
              variant="primary"
              loading={saveMutation.isPending}
              leftIcon={<Save className="h-4 w-4" />}
              onClick={() => saveMutation.mutate()}
            >
              {tr(`Save ${activeDescriptor.shortLabel}`, `保存 ${activeDescriptor.shortLabel}`)}
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-auto p-6">
        <div className="mx-auto max-w-7xl space-y-6">
          {/* Per-Workspace OGC Protocol Cards Grid (Figma Screen 12 Right) */}
          <section className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-semibold uppercase tracking-wider text-text-muted">
                {tr(
                  'OGC protocol switches & quota overview (click a card to edit policy)',
                  'OGC 协议开关与限额概览（点击卡片编辑详细策略）',
                )}
              </span>
              <span className="text-xs text-text-muted">
                {tr('Active scope:', '当前作用域：')}
                <strong className="font-mono text-text-primary ml-1">
                  {activeWsName ? `/geoserver/${activeWsName}/*` : '/geoserver/*'}
                </strong>
              </span>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-4">
              {SERVICE_TYPES.map((st) => {
                const cfg = serviceConfigs.find((c) => c.service_type === st.type);
                const isSelected = activeService === st.type;
                const isEnabled = isSelected ? draft.enabled : (cfg ? cfg.enabled : true);
                const isCite = isSelected ? draft.cite_compliant : Boolean(cfg?.cite_compliant);
                const Icon = st.icon;
                const quotaSummary = summarizeServiceQuota(st, isSelected ? draft : cfg, tr);

                return (
                  <div
                    key={st.type}
                    role="button"
                    tabIndex={0}
                    onClick={() => setActiveService(st.type)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        setActiveService(st.type);
                      }
                    }}
                    className={cn(
                      'group rounded-xl border p-4 transition-all cursor-pointer flex flex-col justify-between gap-3 text-left',
                      isSelected
                        ? 'border-accent bg-accent-soft/55 shadow-xs ring-1 ring-accent/30'
                        : 'border-border-subtle bg-bg-surface hover:border-border-default hover:bg-bg-hover/40',
                    )}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-center gap-2.5 min-w-0">
                        <div
                          className={cn(
                            'flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border',
                            isSelected
                              ? 'border-accent/40 bg-accent text-text-inverse'
                              : isEnabled
                                ? 'border-border-subtle bg-accent-soft text-accent'
                                : 'border-border-subtle bg-bg-panel text-text-muted',
                          )}
                        >
                          <Icon className="h-4 w-4" />
                        </div>
                        <div className="min-w-0">
                          <div className="text-sm font-semibold text-text-primary truncate">
                            {st.shortLabel}
                          </div>
                          <div className="text-xs text-text-muted truncate">{st.label}</div>
                        </div>
                      </div>

                      <div
                        onClick={(e) => e.stopPropagation()}
                        onKeyDown={(e) => e.stopPropagation()}
                        className="shrink-0"
                      >
                        <Switch
                          aria-label={tr(`Toggle ${st.type}`, `切换 ${st.type}`)}
                          checked={isEnabled}
                          disabled={quickToggleMutation.isPending}
                          onCheckedChange={(checked) =>
                            quickToggleMutation.mutate({ serviceType: st.type, enabled: checked })
                          }
                        />
                      </div>
                    </div>

                    <p className="text-xs leading-relaxed text-text-secondary line-clamp-2">
                      {tr(st.descEn, st.descZh)}
                    </p>

                    <div className="flex flex-wrap items-center justify-between gap-2 pt-2.5 border-t border-border-subtle/80">
                      <span className="font-mono text-xs text-text-muted truncate">
                        {quotaSummary}
                      </span>
                      <div className="flex items-center gap-1.5 shrink-0">
                        {isCite && <Badge variant="info">CITE</Badge>}
                        <Badge variant={isEnabled ? 'success' : 'secondary'} dot>
                          {isEnabled ? tr('Running', '运行中') : tr('Disabled', '已禁用')}
                        </Badge>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </section>

          {/* Active Protocol Endpoint & Status Strip */}
          <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-border-subtle bg-bg-surface px-5 py-3.5 text-sm">
            <div className="flex items-center gap-3 min-w-0 flex-wrap">
              <Badge variant="default" className="font-mono">
                {activeDescriptor.label}
              </Badge>
              <StatusPill
                enabled={draft.enabled}
                trueLabel={tr('Protocol Enabled', '协议已启用')}
                falseLabel={tr('Protocol Disabled', '协议已停用')}
              />
              <span className="text-text-muted truncate">
                {tr(activeDescriptor.descEn, activeDescriptor.descZh)}
              </span>
            </div>
            <div className="flex items-center gap-2 shrink-0">
              <code className="gs-code-surface rounded-lg border border-border-subtle px-3 py-1.5 font-mono text-xs text-accent">
                {endpointUrl}
              </code>
              <CopyInlineButton value={endpointUrl} size="icon-sm" />
            </div>
          </div>

          {/* Detailed Protocol Configuration Forms */}
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
            {/* Identification & Compliance */}
            <Card className="gs-card-elevated">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <ShieldCheck className="h-4 w-4 text-accent" />
                  {tr(
                    `Service Identity & Compliance (${activeDescriptor.shortLabel})`,
                    `服务标识与合规治理 (${activeDescriptor.shortLabel})`,
                  )}
                </CardTitle>
              </CardHeader>
              <CardContent className="space-y-4">
                <div className="space-y-3.5 rounded-xl border border-border-subtle bg-bg-panel/50 p-4">
                  <Switch
                    checked={draft.enabled}
                    onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                    label={tr(
                      `Enable ${activeDescriptor.shortLabel} endpoint`,
                      `启用 ${activeDescriptor.shortLabel} 服务端点`,
                    )}
                    description={tr(
                      'When disabled, all requests to this protocol immediately return 404 / ServiceDisabled.',
                      '停用后对该协议的所有请求将立即返回 404 / ServiceDisabled。',
                    )}
                  />
                  <div className="border-t border-border-subtle pt-3.5">
                    <Switch
                      checked={draft.cite_compliant}
                      onCheckedChange={(v) => setDraft({ ...draft, cite_compliant: v })}
                      label={tr('Strict OGC CITE compliance mode', '严格 OGC CITE 合规模式')}
                      description={tr(
                        'Enforces axis order (Lat/Lon), required parameters, and standard OWS exception XML Schema validation.',
                        '强制校验坐标轴顺序（Lat/Lon）、必填参数与标准 OWS 异常 XML Schema。',
                      )}
                    />
                  </div>
                </div>

                <div>
                  <FieldLabel>{tr('Capabilities Title', 'Capabilities 服务标题 (Title)')}</FieldLabel>
                  <Input
                    value={draft.title}
                    onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Service Abstract', '服务摘要说明 (Abstract)')}</FieldLabel>
                  <Textarea
                    value={draft.abstract_text ?? ''}
                    onChange={(e) => setDraft({ ...draft, abstract_text: e.target.value })}
                    placeholder={tr(
                      'Describe the published data scope, update cadence, and usage notes for this OGC service...',
                      '描述此 OGC 服务发布的数据范围、更新周期与使用约定...',
                    )}
                  />
                </div>
              </CardContent>
            </Card>

            {/* Limits & SRS Allowlist */}
            <Card className="gs-card-elevated">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <Gauge className="h-4 w-4 text-status-warn" />
                  {tr(
                    'Resource Quotas & SRS Allowlist',
                    '资源保护限额与坐标系白名单 (SRS Allowlist)',
                  )}
                </CardTitle>
              </CardHeader>
              <CardContent className="space-y-4">
                <div className="grid grid-cols-1 sm:grid-cols-3 gap-3.5">
                  <div>
                    <FieldLabel>{tr('Max Features', '最大要素数')}</FieldLabel>
                    <Input
                      type="number"
                      min={1}
                      value={draft.max_features ?? 100000}
                      onChange={(e) =>
                        setDraft({ ...draft, max_features: Number(e.target.value) || undefined })
                      }
                    />
                  </div>
                  <div>
                    <FieldLabel>{tr('Max Render Time (s)', '最大渲染耗时 (s)')}</FieldLabel>
                    <Input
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
                    <FieldLabel>{tr('Memory Limit / Req (MB)', '单请求内存上限 (MB)')}</FieldLabel>
                    <Input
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
                  <FieldLabel
                    hint={tr(
                      'Controls the CRS set advertised in GetCapabilities',
                      '控制 GetCapabilities 中对外宣告的坐标系集合',
                    )}
                  >
                    {tr('Allowed SRS List (SRS Allowlist)', '允许坐标系列表 (SRS Allowlist)')}
                  </FieldLabel>
                  <div className="flex items-center gap-2 mb-2.5">
                    <Input
                      className="font-mono"
                      placeholder={tr('e.g. EPSG:4490', '例如 EPSG:4490')}
                      value={srsInput}
                      onChange={(e) => setSrsInput(e.target.value)}
                    />
                    <Button
                      size="md"
                      variant="secondary"
                      leftIcon={<Plus className="h-4 w-4" />}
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
                      {tr('Add', '添加')}
                    </Button>
                  </div>

                  <div className="flex flex-wrap gap-1.5 mb-3">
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

                  <div className="flex flex-wrap gap-2 rounded-xl border border-border-subtle bg-bg-panel/50 p-3 min-h-[46px]">
                    {(draft.srs_allowlist ?? []).length === 0 ? (
                      <span className="text-xs text-text-muted">
                        {tr(
                          'Unrestricted (inherits 350+ built-in EPSG/CGCS2000 projections)',
                          '未限制（沿用系统内置 350+ EPSG/CGCS2000 坐标系）',
                        )}
                      </span>
                    ) : (
                      (draft.srs_allowlist ?? []).map((code) => (
                        <Badge key={code} variant="outline" className="font-mono gap-1.5">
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
                            aria-label={tr(`Remove ${code}`, `移除 ${code}`)}
                          >
                            ×
                          </button>
                        </Badge>
                      ))
                    )}
                  </div>
                </div>
              </CardContent>
            </Card>

            {/* Protocol-Specific Settings */}
            <Card className="gs-card-elevated lg:col-span-2">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <Sliders className="h-4 w-4 text-accent" />
                  {tr(
                    `${activeDescriptor.shortLabel} Protocol Engine Parameters`,
                    `${activeDescriptor.shortLabel} 协议专属引擎参数`,
                  )}
                </CardTitle>
              </CardHeader>
              <CardContent className="grid grid-cols-1 md:grid-cols-3 gap-5">
                {activeService === 'WMS' && (
                  <>
                    <div>
                      <FieldLabel>
                        {tr('Raster Interpolation', '栅格重采样插值 (Interpolation)')}
                      </FieldLabel>
                      <Select
                        value={String(draft.settings.interpolation ?? 'BILINEAR')}
                        onValueChange={(v) => setExtraSetting('interpolation', v)}
                        options={[
                          { value: 'NEAREST', label: tr('Nearest Neighbor', '最邻近 (Nearest Neighbor)') },
                          { value: 'BILINEAR', label: tr('Bilinear', '双线性 (Bilinear)') },
                          { value: 'BICUBIC', label: tr('Bicubic', '双三次 (Bicubic)') },
                        ]}
                      />
                    </div>
                    <div>
                      <FieldLabel>
                        {tr('GetMap Max Width / Height (px)', 'GetMap 最大宽/高 (px)')}
                      </FieldLabel>
                      <Input
                        type="number"
                        value={Number(draft.settings.max_dimension_px ?? 4096)}
                        onChange={(e) => setExtraSetting('max_dimension_px', Number(e.target.value))}
                      />
                    </div>
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={draft.settings.antialiasing !== false}
                        onCheckedChange={(v) => setExtraSetting('antialiasing', v)}
                        label={tr(
                          'Sub-pixel anti-aliasing (tiny-skia AA)',
                          '亚像素抗锯齿渲染 (tiny-skia AA)',
                        )}
                      />
                    </div>
                  </>
                )}

                {activeService === 'WFS' && (
                  <>
                    <div>
                      <FieldLabel>{tr('Service Level', '服务级别 (Service Level)')}</FieldLabel>
                      <Select
                        value={String(draft.settings.service_level ?? 'TRANSACTIONAL')}
                        onValueChange={(v) => setExtraSetting('service_level', v)}
                        options={[
                          { value: 'BASIC', label: tr('BASIC (Read-only queries)', 'BASIC (仅只读查询)') },
                          {
                            value: 'COMPLETE',
                            label: tr('COMPLETE (Stored queries)', 'COMPLETE (支持存储查询)'),
                          },
                          {
                            value: 'TRANSACTIONAL',
                            label: tr('TRANSACTIONAL (WFS-T writes)', 'TRANSACTIONAL (启用 WFS-T 写事务)'),
                          },
                        ]}
                      />
                    </div>
                    <div>
                      <FieldLabel>{tr('Default Output Format', '默认输出格式')}</FieldLabel>
                      <Select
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
                        label={tr(
                          'Zero-Buffer Streaming Export',
                          '零缓存流式导出 (Zero-Buffer Streaming)',
                        )}
                      />
                    </div>
                  </>
                )}

                {activeService === 'WCS' && (
                  <>
                    <div>
                      <FieldLabel>{tr('Overview Policy', '金字塔概览策略 (Overview Policy)')}</FieldLabel>
                      <Select
                        value={String(draft.settings.overview_policy ?? 'QUALITY')}
                        onValueChange={(v) => setExtraSetting('overview_policy', v)}
                        options={[
                          { value: 'QUALITY', label: tr('QUALITY (High fidelity)', 'QUALITY (高保真优先)') },
                          { value: 'SPEED', label: tr('SPEED (Fast overviews)', 'SPEED (快速概览优先)') },
                          { value: 'NONE', label: tr('NONE (Native resolution)', 'NONE (始终原始分辨率)') },
                        ]}
                      />
                    </div>
                    <div>
                      <FieldLabel>{tr('Max Output Size (MB)', '单次最大输出体积 (MB)')}</FieldLabel>
                      <Input
                        type="number"
                        value={Number(draft.settings.max_output_mb ?? 512)}
                        onChange={(e) => setExtraSetting('max_output_mb', Number(e.target.value))}
                      />
                    </div>
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={draft.settings.subsampling_enabled !== false}
                        onCheckedChange={(v) => setExtraSetting('subsampling_enabled', v)}
                        label={tr('Allow scaling & subsampling', '允许缩放与下采样裁剪')}
                      />
                    </div>
                  </>
                )}

                {activeService === 'WMTS' && (
                  <>
                    <div>
                      <FieldLabel>{tr('Default GridSet', '默认切片格网集 (Default GridSet)')}</FieldLabel>
                      <Select
                        value={String(draft.settings.default_gridset ?? 'WebMercatorQuad')}
                        onValueChange={(v) => setExtraSetting('default_gridset', v)}
                        options={[
                          { value: 'WebMercatorQuad', label: 'WebMercatorQuad (EPSG:3857)' },
                          { value: 'WorldCRS84Quad', label: 'WorldCRS84Quad (CRS:84)' },
                          {
                            value: 'CGCS2000_Tianditu',
                            label: tr('CGCS2000 Tianditu (EPSG:4490)', 'CGCS2000 天地图 (EPSG:4490)'),
                          },
                        ]}
                      />
                    </div>
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={draft.settings.direct_wms_integration !== false}
                        onCheckedChange={(v) => setExtraSetting('direct_wms_integration', v)}
                        label={tr(
                          'Direct WMS tiled=true cache integration',
                          'WMS tiled=true 瓦片缓存直连',
                        )}
                      />
                    </div>
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={draft.settings.empty_tile_optimization !== false}
                        onCheckedChange={(v) => setExtraSetting('empty_tile_optimization', v)}
                        label={tr('Empty-tile fast-path optimization', '空白瓦片快速路径优化')}
                      />
                    </div>
                  </>
                )}

                {activeService === 'OGCAPI' && (
                  <>
                    <div>
                      <FieldLabel>{tr('Default Page Limit', '默认分页条数 (Default Limit)')}</FieldLabel>
                      <Input
                        type="number"
                        value={Number(draft.settings.default_limit ?? 100)}
                        onChange={(e) => setExtraSetting('default_limit', Number(e.target.value))}
                      />
                    </div>
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={draft.settings.html_views_enabled !== false}
                        onCheckedChange={(v) => setExtraSetting('html_views_enabled', v)}
                        label={tr('Offline HTML views (MiniJinja)', '离线 HTML 浏览视图 (MiniJinja)')}
                      />
                    </div>
                    <div className="flex items-end pb-1">
                      <Switch
                        checked={draft.settings.processes_enabled !== false}
                        onCheckedChange={(v) => setExtraSetting('processes_enabled', v)}
                        label={tr(
                          'Enable OGC API Processes (async)',
                          '启用 OGC API Processes 异步处理',
                        )}
                      />
                    </div>
                  </>
                )}
              </CardContent>
            </Card>
          </div>
        </div>
      </div>
    </div>
  );
}

/* -------------------------------------------------------------------------- */
/* Global Settings Page (2x2 Modular Cards: TLS / Proxies / QoS / Desktop)    */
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
  const tr = useStudioTr();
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
      toast.success(tr('Global settings saved', '全局运行设置已保存'));
      void queryClient.invalidateQueries({ queryKey: queryKeys.settings(activeInstanceId) });
    },
  });

  const reloadCatalogMutation = useMutation({
    mutationFn: () => apiClient.system.reloadCatalog(),
    onSuccess: (res) => {
      toast.success(
        tr('Catalog hot-reloaded', 'Catalog 目录已热重载'),
        tr(`Current revision: rev #${res.revision}`, `当前修订版：rev #${res.revision}`),
      );
      void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
    },
  });

  const resetCachesMutation = useMutation({
    mutationFn: () => apiClient.system.resetCaches(),
    onSuccess: () => {
      toast.success(tr('Resource & L1 memory caches cleared', '资源与 L1 内存缓存已清空'));
    },
  });

  const handleToggleKeepRunning = async (enabled: boolean) => {
    setDesktopUpdating(true);
    try {
      await platform.setKeepRunningOnClose(enabled);
      setTrayStatus((prev) => ({ ...prev, keepRunningOnClose: enabled }));
      toast.success(
        enabled
          ? tr('Background keep-running enabled', '已开启关闭窗口后台驻留')
          : tr('Background keep-running disabled', '已关闭后台驻留'),
        enabled
          ? tr(
              'Local gs-server keeps serving QGIS and clients after closing Studio (DSK-26).',
              '关闭 Studio 窗口后本地 gs-server 引擎将继续服务 QGIS 等客户端 (DSK-26)。',
            )
          : tr(
              'Local engine will shut down safely when closing the desktop window.',
              '关闭桌面窗口时将自动安全停止本地引擎。',
            ),
      );
    } catch (err) {
      toast.error(
        tr('Failed to update desktop tray setting', '桌面托盘设置更新失败'),
        err instanceof Error ? err.message : undefined,
      );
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
        enabled
          ? tr('Desktop LAN sharing enabled', '桌面局域网共享已启用')
          : tr('Desktop LAN sharing disabled', '桌面局域网共享已关闭'),
        enabled
          ? tr(
              `Listening on ${lanBindAddress} with mandatory zero-trust authentication (DSK-11).`,
              `监听地址 ${lanBindAddress}，已强制启用零信任鉴权保护 (DSK-11)。`,
            )
          : tr(
              'Restored loopback-only access on 127.0.0.1.',
              '已恢复仅限本机回环地址 127.0.0.1 访问。',
            ),
      );
    } catch (err) {
      toast.error(
        tr('Failed to update LAN sharing', '局域网共享更新失败'),
        err instanceof Error ? err.message : undefined,
      );
    } finally {
      setDesktopUpdating(false);
    }
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title={tr('Global Settings & Governance', '全局运行设置与系统治理')}
        subtitle={tr(
          'Manage built-in Rustls TLS, trusted reverse proxies, QoS guardrails, desktop LAN sharing, and global output defaults.',
          '模块化管理内置 Rustls TLS、可信反向代理白名单、QoS 并发护栏、桌面 Sidecar 局域网共享及全局输出规范。',
        )}
        icon={<Settings className="h-5 w-5" />}
        badge={
          <Badge variant={platform.isDesktop() ? 'sync' : 'default'} dot>
            {platform.isDesktop() ? 'Desktop Workstation' : 'Headless Server'}
          </Badge>
        }
        actions={
          <>
            <Button
              size="sm"
              variant="outline"
              loading={reloadCatalogMutation.isPending}
              leftIcon={<RefreshCw className="h-4 w-4" />}
              onClick={() => reloadCatalogMutation.mutate()}
            >
              {tr('Reload Catalog', '热重载目录')}
            </Button>
            <Button
              size="sm"
              variant="outline"
              loading={resetCachesMutation.isPending}
              leftIcon={<RotateCcw className="h-4 w-4" />}
              onClick={() => resetCachesMutation.mutate()}
            >
              {tr('Clear L1 Cache', '清空 L1 缓存')}
            </Button>
            <Button
              size="sm"
              variant="primary"
              loading={saveMutation.isPending}
              leftIcon={<Save className="h-4 w-4" />}
              onClick={() => saveMutation.mutate()}
            >
              {tr('Save Settings', '保存全局设置')}
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-auto p-6">
        <div className="mx-auto max-w-7xl space-y-6">
          {/* Core 2x2 Modular Operations Grid (Figma Screen 12 Bottom) */}
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
            {/* Module 1: TLS (rustls) */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader>
                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-status-ok-soft text-status-ok">
                    <Lock className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle>
                      {tr('Built-in TLS Encryption (rustls)', 'TLS 内置加密传输 (rustls)')}
                    </CardTitle>
                    <p className="text-xs text-text-muted mt-0.5">
                      {tr(
                        'Memory-safe pure Rust HTTPS termination · Zero OpenSSL deps',
                        '纯 Rust 内存安全 HTTPS 终结 · 零 OpenSSL 依赖',
                      )}
                    </p>
                  </div>
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  <Badge variant="outline" className="font-mono">
                    CFG-12
                  </Badge>
                  <StatusPill
                    enabled={tlsEnabled}
                    trueLabel={tr('HTTPS Active', 'HTTPS 启用')}
                    falseLabel={tr('HTTP Only', '仅 HTTP')}
                  />
                </div>
              </CardHeader>
              <CardContent className="space-y-4 flex-1">
                <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-4">
                  <Switch
                    checked={tlsEnabled}
                    onCheckedChange={setTlsEnabled}
                    label={tr('Enable built-in Rustls TLS listener', '启用内置 Rustls TLS 监听器')}
                    description={tr(
                      'Terminates TLS 1.3 / 1.2 directly inside gs-server for secure deployment without an external reverse proxy.',
                      '在 gs-server 进程内直接终结 TLS 1.3 / 1.2 连接，无需外置反向代理即可安全部署。',
                    )}
                  />
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div>
                    <FieldLabel>{tr('Certificate Chain PEM Path', '证书链 PEM 路径')}</FieldLabel>
                    <Input
                      disabled={!tlsEnabled}
                      className="font-mono"
                      placeholder="/etc/geoserver-rs/tls/fullchain.pem"
                      value={tlsCertPath}
                      onChange={(e) => setTlsCertPath(e.target.value)}
                    />
                  </div>
                  <div>
                    <FieldLabel>{tr('Private Key PEM Path', '私钥 PEM 路径')}</FieldLabel>
                    <Input
                      disabled={!tlsEnabled}
                      className="font-mono"
                      placeholder="/etc/geoserver-rs/tls/privkey.pem"
                      value={tlsKeyPath}
                      onChange={(e) => setTlsKeyPath(e.target.value)}
                    />
                  </div>
                </div>

                <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-4">
                  <Switch
                    checked={tlsAutoReload}
                    disabled={!tlsEnabled}
                    onCheckedChange={setTlsAutoReload}
                    label={tr(
                      'Hot certificate reload on file change',
                      '证书文件变更时免重启热重载 (Hot Cert Reload)',
                    )}
                    description={tr(
                      'Seamlessly rotates certificates with ACME / internal PKI with zero dropped connections.',
                      '配合 ACME / 内网 PKI 自动轮换证书，零连接中断平滑切换。',
                    )}
                  />
                </div>
              </CardContent>
            </Card>

            {/* Module 2: Trusted Proxies & Reverse Proxy */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader>
                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent-soft text-accent">
                    <Network className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle>
                      {tr('Trusted Proxies & URL Rewrite', 'Trusted Proxies 与反向代理重写')}
                    </CardTitle>
                    <p className="text-xs text-text-muted mt-0.5">
                      {tr(
                        'Restrict Forwarded / X-Forwarded-* headers to trusted CIDRs',
                        '严格限制可信网段传入 Forwarded / X-Forwarded-*',
                      )}
                    </p>
                  </div>
                </div>
                <Badge variant="default" className="font-mono shrink-0">
                  {trustedProxies.length} CIDRs · CFG-08
                </Badge>
              </CardHeader>
              <CardContent className="space-y-4 flex-1">
                <div>
                  <FieldLabel
                    hint={tr(
                      'Rewrites external links in GetCapabilities & OGC API',
                      '用于重写 GetCapabilities 与 OGC API 外部访问链接',
                    )}
                  >
                    Proxy Base URL
                  </FieldLabel>
                  <Input
                    className="font-mono"
                    placeholder="https://gis.internal.example/geoserver"
                    value={draft.proxy_base_url ?? ''}
                    onChange={(e) => setDraft({ ...draft, proxy_base_url: e.target.value })}
                  />
                </div>

                <div>
                  <FieldLabel
                    hint={tr(
                      'Only these CIDRs may supply client IP & forwarded headers',
                      '仅以下 CIDR 网段允许注入客户端真实 IP 与协议头',
                    )}
                  >
                    {tr('Trusted Proxies Allowlist', '可信代理网段白名单 (Trusted Proxies)')}
                  </FieldLabel>
                  <div className="flex items-center gap-2 mb-2.5">
                    <Input
                      className="font-mono"
                      placeholder={tr('e.g. 172.16.0.0/12', '例如 172.16.0.0/12')}
                      value={newProxy}
                      onChange={(e) => setNewProxy(e.target.value)}
                    />
                    <Button
                      size="md"
                      variant="secondary"
                      leftIcon={<Plus className="h-4 w-4" />}
                      onClick={() => {
                        const val = newProxy.trim();
                        if (val && !trustedProxies.includes(val)) {
                          setTrustedProxies([...trustedProxies, val]);
                        }
                        setNewProxy('');
                      }}
                    >
                      {tr('Add', '添加')}
                    </Button>
                  </div>
                  <div className="flex flex-wrap gap-2 rounded-xl border border-border-subtle bg-bg-panel/45 p-3 min-h-[46px]">
                    {trustedProxies.map((cidr) => (
                      <Badge key={cidr} variant="outline" className="font-mono gap-1.5">
                        {cidr}
                        <button
                          type="button"
                          onClick={() => setTrustedProxies(trustedProxies.filter((p) => p !== cidr))}
                          className="hover:text-status-err cursor-pointer"
                          aria-label={tr(`Remove ${cidr}`, `移除 ${cidr}`)}
                        >
                          <Trash2 className="h-3 w-3" />
                        </button>
                      </Badge>
                    ))}
                  </div>
                </div>

                <div className="rounded-xl border border-status-ok/30 bg-status-ok-soft p-3.5 text-xs text-text-secondary space-y-1.5">
                  <div className="flex items-center gap-1.5 font-semibold text-status-ok">
                    <ShieldCheck className="h-4 w-4 shrink-0" />
                    {tr(
                      'Web security hardening active (B3 / SEC-01..04)',
                      'Web 安全加固已开启 (B3 / SEC-01..04)',
                    )}
                  </div>
                  <p className="leading-relaxed">
                    {tr(
                      'Control-plane admin APIs disable CORS by default and enforce Host/Origin validation; OGC endpoints enforce Host allowlisting against DNS rebinding.',
                      '控制面管理接口默认禁用 CORS 并强制校验 Host/Origin；OGC 端点强制启用 Host 白名单防御 DNS Rebinding。',
                    )}
                  </p>
                </div>
              </CardContent>
            </Card>

            {/* Module 3: QoS Concurrency Guardrails & Audit Retention */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader>
                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-status-info-soft text-status-info">
                    <Cpu className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle>
                      {tr('QoS Guardrails & Audit Retention', 'QoS 并发护栏与审计保留')}
                    </CardTitle>
                    <p className="text-xs text-text-muted mt-0.5">
                      {tr(
                        'Token-bucket rate limiting, isolated render pools & 429/503 backpressure',
                        '令牌桶限流、渲染池并发隔离与 429/503 背压保护',
                      )}
                    </p>
                  </div>
                </div>
                <Badge variant={draft.rate_limit_enabled ? 'success' : 'warning'} dot className="shrink-0">
                  {draft.rate_limit_enabled
                    ? tr('QoS Active', 'QOS 护栏生效')
                    : tr('Rate Limit Off', '限流未启用')}
                </Badge>
              </CardHeader>
              <CardContent className="space-y-4 flex-1">
                <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-4">
                  <Switch
                    checked={draft.rate_limit_enabled}
                    onCheckedChange={(v) => setDraft({ ...draft, rate_limit_enabled: v })}
                    label={tr(
                      'Enable token-bucket rate limit & isolated pools (QOS-01..04)',
                      '启用令牌桶限流与隔离并发池 (QOS-01..04)',
                    )}
                    description={tr(
                      'Allocates dedicated concurrency slots for render, wfs-export, wcs, and process; returns standard 429 / 503 on overload.',
                      '为 render、wfs-export、wcs 与 process 独立分配并发槽位，超载时返回标准 429 / 503。',
                    )}
                  />
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div>
                    <FieldLabel hint={tr('Global render semaphore cap', '全局渲染信号量上限')}>
                      {tr('Max Concurrent Renders', '最大并发渲染数')}
                    </FieldLabel>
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
                    <FieldLabel hint={tr('Audit log auto-archive cycle', '审计日志自动归档周期')}>
                      {tr('Audit Retention (Days)', '审计日志保留天数')}
                    </FieldLabel>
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

                <div className="flex flex-wrap items-center gap-2 rounded-xl border border-border-subtle bg-bg-panel/40 px-4 py-3 text-xs text-text-muted">
                  <span className="font-medium text-text-secondary">
                    {tr('Protected pools:', '受保护隔离池：')}
                  </span>
                  <Badge variant="info" className="font-mono">
                    render ({draft.max_concurrent_renders})
                  </Badge>
                  <Badge variant="outline" className="font-mono">
                    wfs-export
                  </Badge>
                  <Badge variant="outline" className="font-mono">
                    wcs-raster
                  </Badge>
                  <Badge variant="outline" className="font-mono">
                    ogc-process
                  </Badge>
                </div>
              </CardContent>
            </Card>

            {/* Module 4: Desktop Runtime, Tray & LAN Sharing */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader>
                <div className="flex items-center gap-3 min-w-0">
                  <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-status-sync-soft text-status-sync">
                    <Laptop className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle>
                      {tr('Desktop Runtime & LAN Sharing', '桌面运行与局域网共享')}
                    </CardTitle>
                    <p className="text-xs text-text-muted mt-0.5">
                      {tr(
                        'Tauri Sidecar tray persistence, secure LAN exposure & recovery',
                        'Tauri Sidecar 托盘驻留、局域网安全暴露与故障恢复',
                      )}
                    </p>
                  </div>
                </div>
                <Badge variant={platform.isDesktop() ? 'success' : 'secondary'} dot className="shrink-0">
                  {platform.isDesktop()
                    ? tr('Tauri Desktop Runtime', 'Tauri Desktop 运行时')
                    : tr('Web Console Mode', 'Web 浏览器控制台')}
                </Badge>
              </CardHeader>
              <CardContent className="space-y-4 flex-1">
                {!platform.isDesktop() && (
                  <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-3.5 text-xs text-text-muted leading-relaxed">
                    {tr(
                      'Running in Web browser mode; local Sidecar tray persistence and one-click LAN sharing unlock automatically in the Tauri Desktop Workstation app.',
                      '当前运行于 Web 浏览器模式；在 Tauri 桌面工作站客户端中将自动激活本地 Sidecar 托盘驻留与一键局域网共享开关。',
                    )}
                  </div>
                )}

                <div className="space-y-3.5 rounded-xl border border-border-subtle bg-bg-panel/50 p-4">
                  <Switch
                    checked={trayStatus.keepRunningOnClose}
                    disabled={!platform.isDesktop() || desktopUpdating}
                    onCheckedChange={(v) => void handleToggleKeepRunning(v)}
                    label={tr(
                      'Keep local engine running on close (DSK-26)',
                      '关闭窗口后保持本地引擎后台运行 (DSK-26)',
                    )}
                    description={tr(
                      'Minimizes to system tray and keeps local OGC services online for QGIS; automatically reattaches via lockfile on next launch.',
                      '最小化至系统托盘并维持本地 OGC 服务在线，方便 QGIS 持续连接；下次启动自动通过锁文件重新接管。',
                    )}
                  />

                  <div className="border-t border-border-subtle pt-3.5 space-y-3">
                    <Switch
                      checked={trayStatus.lanSharingEnabled}
                      disabled={!platform.isDesktop() || desktopUpdating}
                      onCheckedChange={(v) => void handleToggleLanShare(v)}
                      label={tr(
                        'Enable desktop LAN sharing (bind 0.0.0.0 · DSK-11)',
                        '开启桌面局域网共享 (绑定 0.0.0.0 · DSK-11)',
                      )}
                      description={tr(
                        'Shares local map services with LAN collaborators while enforcing authentication and blocking anonymous admin access.',
                        '向局域网内协作成员共享本地地图服务，强制开启鉴权且禁止匿名管理访问。',
                      )}
                    />

                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5 pt-1">
                      <div>
                        <FieldLabel>{tr('LAN Bind Address', '局域网监听地址')}</FieldLabel>
                        <Input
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
                          label={tr(
                            'Auto-issue self-signed TLS (CFG-13)',
                            '自动签发自签名 TLS (CFG-13)',
                          )}
                        />
                      </div>
                    </div>

                    {trayStatus.lanSharingEnabled && (
                      <div className="flex items-start gap-2 rounded-xl border border-status-warn/45 bg-status-warn-soft p-3 text-xs text-status-warn leading-relaxed">
                        <ShieldAlert className="h-4 w-4 shrink-0 mt-0.5" />
                        <span>
                          {tr('LAN sharing is active on ', '局域网共享已在 ')}
                          <code className="font-mono">{lanBindAddress}</code>
                          {tr(
                            '. Issue scoped API keys for collaborators — never share personal session tokens.',
                            ' 激活。请为协作成员签发受控 API Key，切勿直接共享个人会话令牌。',
                          )}
                        </span>
                      </div>
                    )}
                  </div>
                </div>

                {platform.isDesktop() && (
                  <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-border-subtle bg-bg-panel/40 px-4 py-3 text-xs">
                    <span className="text-text-muted font-mono truncate">
                      {localSession
                        ? `PID ${localSession.pid} · 127.0.0.1:${localSession.port} · ${localSession.dataDir}`
                        : tr('Managed by local Tauri daemon', '由 Tauri 本地守护进程托管')}
                    </span>
                    <div className="flex items-center gap-2 shrink-0">
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => void platform.restartLocalEngine({ safeMode: true })}
                      >
                        {tr('Safe-Mode Restart', '安全模式重启')}
                      </Button>
                      <Button
                        size="sm"
                        variant="secondary"
                        onClick={() => void platform.restartLocalEngine({ safeMode: false })}
                      >
                        {tr('Restart Engine', '重启引擎')}
                      </Button>
                    </div>
                  </div>
                )}
              </CardContent>
            </Card>
          </div>

          {/* Global Contact & Output Formatting Strip Card */}
          <Card className="gs-card-elevated">
            <CardHeader>
              <div className="flex items-center gap-2.5">
                <Building2 className="h-4 w-4 text-accent" />
                <CardTitle>
                  {tr('Service Contact Metadata & Output Defaults', '服务端联络元数据与全局输出规范')}
                </CardTitle>
              </div>
              <Badge variant="outline" className="font-mono">
                {draft.charset} · {draft.num_decimals} decimals
              </Badge>
            </CardHeader>
            <CardContent className="space-y-5">
              <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                <div>
                  <FieldLabel>{tr('Organization', '运维组织 / 单位 (Organization)')}</FieldLabel>
                  <Input
                    value={draft.contact_organization ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_organization: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Contact Person', '联系人 (Contact Person)')}</FieldLabel>
                  <Input
                    value={draft.contact_person ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_person: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Contact Email', '联系邮箱 (Contact Email)')}</FieldLabel>
                  <Input
                    type="email"
                    placeholder="gis-ops@internal.example"
                    value={draft.contact_email ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_email: e.target.value })}
                  />
                </div>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-4 gap-4 items-end">
                <div>
                  <FieldLabel>{tr('Charset', '字符集编码 (Charset)')}</FieldLabel>
                  <Input
                    className="font-mono"
                    value={draft.charset}
                    onChange={(e) => setDraft({ ...draft, charset: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Coordinate Decimals', '坐标输出小数位数')}</FieldLabel>
                  <Input
                    type="number"
                    min={0}
                    max={15}
                    value={draft.num_decimals}
                    onChange={(e) => setDraft({ ...draft, num_decimals: Number(e.target.value) })}
                  />
                </div>
                <div>
                  <FieldLabel>{tr('Default Language', '默认语言 (Default Language)')}</FieldLabel>
                  <Select
                    value={draft.default_language}
                    onValueChange={(v) =>
                      setDraft({ ...draft, default_language: v as GlobalSettings['default_language'] })
                    }
                    options={[
                      { value: 'zh-CN', label: tr('Simplified Chinese (zh-CN)', '简体中文 (zh-CN)') },
                      { value: 'en-US', label: 'English (en-US)' },
                    ]}
                  />
                </div>
                <div className="rounded-xl border border-border-subtle bg-bg-panel/45 px-3.5 py-2.5">
                  <Switch
                    checked={draft.verbose_exceptions}
                    onCheckedChange={(v) => setDraft({ ...draft, verbose_exceptions: v })}
                    label={tr('Verbose OGC exception traces', '详细 OGC 异常堆栈')}
                    description={tr('Recommended off in hardened production', '生产加固环境建议关闭')}
                  />
                </div>
              </div>
            </CardContent>
          </Card>
        </div>
      </div>
    </div>
  );
}
