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
import { AdminPageHeader, CopyInlineButton, FieldLabel, RefreshButton, StatusPill } from './shared';

interface ServiceDescriptor {
  type: ServiceType;
  shortLabel: string;
  label: string;
  desc: string;
  defaultQuotaHint: string;
  icon: typeof Globe;
}

const SERVICE_TYPES: ServiceDescriptor[] = [
  {
    type: 'WMS',
    shortLabel: 'WMS',
    label: 'WMS 1.1.1 / 1.3.0',
    desc: '服务端栅格出图、GetFeatureInfo 查询与 GetLegendGraphic 图例生成。',
    defaultQuotaHint: '4096px · 60s · 256MB',
    icon: Map,
  },
  {
    type: 'WFS',
    shortLabel: 'WFS',
    label: 'WFS 1.1.0 / 2.0.0',
    desc: '流式矢量查询、GeoJSON/GML/CSV 导出与 WFS-T 事务编辑。',
    defaultQuotaHint: '100k 要素 · 流式输出',
    icon: Share2,
  },
  {
    type: 'WCS',
    shortLabel: 'WCS',
    label: 'WCS 2.0.1',
    desc: '多波段栅格覆盖裁剪、重采样缩放与 GeoTIFF / COG 输出。',
    defaultQuotaHint: '512MB 输出上限',
    icon: Layers,
  },
  {
    type: 'WMTS',
    shortLabel: 'WMTS',
    label: 'WMTS / XYZ / TMS',
    desc: '由 L1 内存与 L2 磁盘驱动的高并发栅格与 MVT 矢量瓦片服务。',
    defaultQuotaHint: 'L1/L2 瓦片缓存加速',
    icon: LayoutGrid,
  },
  {
    type: 'OGCAPI',
    shortLabel: 'OGC API',
    label: 'OGC API Suite',
    desc: '现代 REST/JSON 协议族：Features、Tiles、Maps、Styles 与 Coverages。',
    defaultQuotaHint: '每页 100 条 · 离线 HTML',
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

function summarizeServiceQuota(st: ServiceDescriptor, cfg?: ServiceConfig): string {
  if (!cfg) return st.defaultQuotaHint;
  const parts: string[] = [];
  if (st.type === 'WFS' && cfg.max_features) {
    parts.push(`${cfg.max_features.toLocaleString()} 要素`);
  }
  if (cfg.max_rendering_time_secs) {
    parts.push(`${cfg.max_rendering_time_secs}s 超时`);
  }
  if (cfg.max_rendering_memory_mb) {
    parts.push(`${cfg.max_rendering_memory_mb}MB`);
  }
  if (cfg.srs_allowlist && cfg.srs_allowlist.length > 0) {
    parts.push(`${cfg.srs_allowlist.length} SRS`);
  }
  return parts.length > 0 ? parts.join(' · ') : st.defaultQuotaHint;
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
        `${saved.service_type} 协议配置已保存`,
        activeWsName ? `工作区覆写：${activeWsName}` : '全局默认配置',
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
        `${saved.service_type} 已${saved.enabled ? '启用' : '停用'}`,
        activeWsName ? `工作区：${activeWsName}` : '全局默认作用域',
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
        title="分工作区 OGC 协议治理"
        subtitle="按全局默认或独立工作区虚拟服务精细管控 WMS、WFS、WCS、WMTS 与 OGC API 的启停、资源限额与坐标系白名单。"
        icon={<ServerCog className="h-4 w-4" />}
        badge={
          <div className="flex items-center gap-1.5">
            <Badge variant={workspaceIdParam ? 'warning' : 'default'} dot>
              {activeWsName ? `工作区覆写：${activeWsName}` : '全局默认作用域'}
            </Badge>
            <Badge variant="success">{enabledServiceCount}/5 协议在线</Badge>
          </div>
        }
        actions={
          <>
            <div className="w-60">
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
                  { value: '__global__', label: '全局默认服务 (Global)' },
                  ...workspaces.map((w) => ({
                    value: w.id,
                    label: `工作区：${w.name}`,
                    description: w.isolated ? '隔离虚拟服务' : '共享工作区覆写',
                  })),
                ]}
              />
            </div>
            <RefreshButton
              loading={servicesQuery.isFetching}
              onClick={() => void servicesQuery.refetch()}
              label="刷新"
            />
            <Button
              size="sm"
              variant="primary"
              loading={saveMutation.isPending}
              leftIcon={<Save className="h-3.5 w-3.5" />}
              onClick={() => saveMutation.mutate()}
            >
              保存 {activeDescriptor.shortLabel}
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-auto p-4 space-y-4">
        {/* Per-Workspace OGC Protocol Cards Grid (Figma Screen 12 Right) */}
        <section className="space-y-2">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
              OGC 协议开关与限额概览（点击卡片编辑详细策略）
            </span>
            <span className="text-[11px] text-text-muted">
              当前作用域：
              <strong className="font-mono text-text-primary ml-1">
                {activeWsName ? `/geoserver/${activeWsName}/*` : '/geoserver/*'}
              </strong>
            </span>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-3">
            {SERVICE_TYPES.map((st) => {
              const cfg = serviceConfigs.find((c) => c.service_type === st.type);
              const isSelected = activeService === st.type;
              const isEnabled = isSelected ? draft.enabled : (cfg ? cfg.enabled : true);
              const isCite = isSelected ? draft.cite_compliant : Boolean(cfg?.cite_compliant);
              const Icon = st.icon;
              const quotaSummary = summarizeServiceQuota(st, isSelected ? draft : cfg);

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
                    'group rounded-xl border p-3.5 transition-all cursor-pointer flex flex-col justify-between gap-2.5 text-left',
                    isSelected
                      ? 'border-accent bg-accent-soft/55 shadow-xs ring-1 ring-accent/30'
                      : 'border-border-subtle bg-bg-surface hover:border-border-default hover:bg-bg-hover/40',
                  )}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-center gap-2 min-w-0">
                      <div
                        className={cn(
                          'flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border',
                          isSelected
                            ? 'border-accent/40 bg-accent text-text-inverse'
                            : isEnabled
                              ? 'border-border-subtle bg-accent-soft text-accent'
                              : 'border-border-subtle bg-bg-panel text-text-muted',
                        )}
                      >
                        <Icon className="h-3.5 w-3.5" />
                      </div>
                      <div className="min-w-0">
                        <div className="text-xs font-semibold text-text-primary truncate">
                          {st.shortLabel}
                        </div>
                        <div className="text-[10px] text-text-muted truncate">{st.label}</div>
                      </div>
                    </div>

                    <div
                      onClick={(e) => e.stopPropagation()}
                      onKeyDown={(e) => e.stopPropagation()}
                      className="shrink-0"
                    >
                      <Switch
                        aria-label={`Toggle ${st.type}`}
                        checked={isEnabled}
                        disabled={quickToggleMutation.isPending}
                        onCheckedChange={(checked) =>
                          quickToggleMutation.mutate({ serviceType: st.type, enabled: checked })
                        }
                      />
                    </div>
                  </div>

                  <p className="text-[11px] leading-relaxed text-text-secondary line-clamp-2">
                    {st.desc}
                  </p>

                  <div className="flex flex-wrap items-center justify-between gap-1.5 pt-2 border-t border-border-subtle/80">
                    <span className="font-mono text-[10px] text-text-muted truncate">
                      {quotaSummary}
                    </span>
                    <div className="flex items-center gap-1 shrink-0">
                      {isCite && (
                        <Badge variant="info" className="text-[9px]">
                          CITE
                        </Badge>
                      )}
                      <Badge variant={isEnabled ? 'success' : 'secondary'} dot className="text-[9px]">
                        {isEnabled ? '运行中' : '已禁用'}
                      </Badge>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </section>

        {/* Active Protocol Endpoint & Status Strip */}
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border-subtle bg-bg-surface px-4 py-3 text-xs">
          <div className="flex items-center gap-2.5 min-w-0">
            <Badge variant="default" className="font-mono">
              {activeDescriptor.label}
            </Badge>
            <StatusPill enabled={draft.enabled} trueLabel="协议已启用" falseLabel="协议已停用" />
            <span className="text-text-muted truncate">{activeDescriptor.desc}</span>
          </div>
          <div className="flex items-center gap-1.5 shrink-0">
            <code className="gs-code-surface rounded-lg border border-border-subtle px-2.5 py-1 font-mono text-[11px] text-accent">
              {endpointUrl}
            </code>
            <CopyInlineButton value={endpointUrl} size="icon-sm" />
          </div>
        </div>

        {/* Detailed Protocol Configuration Forms */}
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          {/* Identification & Compliance */}
          <Card className="gs-card-elevated">
            <CardHeader className="py-3">
              <CardTitle className="flex items-center gap-2 text-xs">
                <ShieldCheck className="h-3.5 w-3.5 text-accent" />
                服务标识与合规治理 ({activeDescriptor.shortLabel})
              </CardTitle>
            </CardHeader>
            <CardContent className="space-y-3.5">
              <div className="space-y-3 rounded-xl border border-border-subtle bg-bg-panel/50 p-3.5">
                <Switch
                  checked={draft.enabled}
                  onCheckedChange={(v) => setDraft({ ...draft, enabled: v })}
                  label={`启用 ${activeDescriptor.shortLabel} 服务端点`}
                  description="停用后对该协议的所有请求将立即返回 404 / ServiceDisabled。"
                />
                <div className="border-t border-border-subtle pt-3">
                  <Switch
                    checked={draft.cite_compliant}
                    onCheckedChange={(v) => setDraft({ ...draft, cite_compliant: v })}
                    label="严格 OGC CITE 合规模式"
                    description="强制校验坐标轴顺序（Lat/Lon）、必填参数与标准 OWS 异常 XML Schema。"
                  />
                </div>
              </div>

              <div>
                <FieldLabel>Capabilities 服务标题 (Title)</FieldLabel>
                <Input
                  value={draft.title}
                  onChange={(e) => setDraft({ ...draft, title: e.target.value })}
                />
              </div>
              <div>
                <FieldLabel>服务摘要说明 (Abstract)</FieldLabel>
                <Textarea
                  value={draft.abstract_text ?? ''}
                  onChange={(e) => setDraft({ ...draft, abstract_text: e.target.value })}
                  placeholder="描述此 OGC 服务发布的数据范围、更新周期与使用约定..."
                />
              </div>
            </CardContent>
          </Card>

          {/* Limits & SRS Allowlist */}
          <Card className="gs-card-elevated">
            <CardHeader className="py-3">
              <CardTitle className="flex items-center gap-2 text-xs">
                <Gauge className="h-3.5 w-3.5 text-status-warn" />
                资源保护限额与坐标系白名单 (SRS Allowlist)
              </CardTitle>
            </CardHeader>
            <CardContent className="space-y-3.5">
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5">
                <div>
                  <FieldLabel>最大要素数</FieldLabel>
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
                  <FieldLabel>最大渲染耗时 (s)</FieldLabel>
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
                  <FieldLabel>单请求内存上限 (MB)</FieldLabel>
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
                <FieldLabel hint="控制 GetCapabilities 中对外宣告的坐标系集合">
                  允许坐标系列表 (SRS Allowlist)
                </FieldLabel>
                <div className="flex items-center gap-1.5 mb-2">
                  <Input
                    inputSize="sm"
                    className="font-mono"
                    placeholder="例如 EPSG:4490"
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
                    添加
                  </Button>
                </div>

                <div className="flex flex-wrap gap-1 mb-2.5">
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

                <div className="flex flex-wrap gap-1.5 rounded-lg border border-border-subtle bg-bg-panel/50 p-2.5 min-h-[42px]">
                  {(draft.srs_allowlist ?? []).length === 0 ? (
                    <span className="text-[11px] text-text-muted">未限制（沿用系统内置 350+ EPSG/CGCS2000 坐标系）</span>
                  ) : (
                    (draft.srs_allowlist ?? []).map((code) => (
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
                          aria-label={`Remove ${code}`}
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
            <CardHeader className="py-3">
              <CardTitle className="flex items-center gap-2 text-xs">
                <Sliders className="h-3.5 w-3.5 text-accent" />
                {activeDescriptor.shortLabel} 协议专属引擎参数
              </CardTitle>
            </CardHeader>
            <CardContent className="grid grid-cols-1 md:grid-cols-3 gap-4">
              {activeService === 'WMS' && (
                <>
                  <div>
                    <FieldLabel>栅格重采样插值 (Interpolation)</FieldLabel>
                    <Select
                      size="sm"
                      value={String(draft.settings.interpolation ?? 'BILINEAR')}
                      onValueChange={(v) => setExtraSetting('interpolation', v)}
                      options={[
                        { value: 'NEAREST', label: '最邻近 (Nearest Neighbor)' },
                        { value: 'BILINEAR', label: '双线性 (Bilinear)' },
                        { value: 'BICUBIC', label: '双三次 (Bicubic)' },
                      ]}
                    />
                  </div>
                  <div>
                    <FieldLabel>GetMap 最大宽/高 (px)</FieldLabel>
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
                      label="亚像素抗锯齿渲染 (tiny-skia AA)"
                    />
                  </div>
                </>
              )}

              {activeService === 'WFS' && (
                <>
                  <div>
                    <FieldLabel>服务级别 (Service Level)</FieldLabel>
                    <Select
                      size="sm"
                      value={String(draft.settings.service_level ?? 'TRANSACTIONAL')}
                      onValueChange={(v) => setExtraSetting('service_level', v)}
                      options={[
                        { value: 'BASIC', label: 'BASIC (仅只读查询)' },
                        { value: 'COMPLETE', label: 'COMPLETE (支持存储查询)' },
                        { value: 'TRANSACTIONAL', label: 'TRANSACTIONAL (启用 WFS-T 写事务)' },
                      ]}
                    />
                  </div>
                  <div>
                    <FieldLabel>默认输出格式</FieldLabel>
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
                      label="零缓存流式导出 (Zero-Buffer Streaming)"
                    />
                  </div>
                </>
              )}

              {activeService === 'WCS' && (
                <>
                  <div>
                    <FieldLabel>金字塔概览策略 (Overview Policy)</FieldLabel>
                    <Select
                      size="sm"
                      value={String(draft.settings.overview_policy ?? 'QUALITY')}
                      onValueChange={(v) => setExtraSetting('overview_policy', v)}
                      options={[
                        { value: 'QUALITY', label: 'QUALITY (高保真优先)' },
                        { value: 'SPEED', label: 'SPEED (快速概览优先)' },
                        { value: 'NONE', label: 'NONE (始终原始分辨率)' },
                      ]}
                    />
                  </div>
                  <div>
                    <FieldLabel>单次最大输出体积 (MB)</FieldLabel>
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
                      label="允许缩放与下采样裁剪"
                    />
                  </div>
                </>
              )}

              {activeService === 'WMTS' && (
                <>
                  <div>
                    <FieldLabel>默认切片格网集 (Default GridSet)</FieldLabel>
                    <Select
                      size="sm"
                      value={String(draft.settings.default_gridset ?? 'WebMercatorQuad')}
                      onValueChange={(v) => setExtraSetting('default_gridset', v)}
                      options={[
                        { value: 'WebMercatorQuad', label: 'WebMercatorQuad (EPSG:3857)' },
                        { value: 'WorldCRS84Quad', label: 'WorldCRS84Quad (CRS:84)' },
                        { value: 'CGCS2000_Tianditu', label: 'CGCS2000 天地图 (EPSG:4490)' },
                      ]}
                    />
                  </div>
                  <div className="flex items-end pb-1">
                    <Switch
                      checked={draft.settings.direct_wms_integration !== false}
                      onCheckedChange={(v) => setExtraSetting('direct_wms_integration', v)}
                      label="WMS tiled=true 瓦片缓存直连"
                    />
                  </div>
                  <div className="flex items-end pb-1">
                    <Switch
                      checked={draft.settings.empty_tile_optimization !== false}
                      onCheckedChange={(v) => setExtraSetting('empty_tile_optimization', v)}
                      label="空白瓦片快速路径优化"
                    />
                  </div>
                </>
              )}

              {activeService === 'OGCAPI' && (
                <>
                  <div>
                    <FieldLabel>默认分页条数 (Default Limit)</FieldLabel>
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
                      label="离线 HTML 浏览视图 (MiniJinja)"
                    />
                  </div>
                  <div className="flex items-end pb-1">
                    <Switch
                      checked={draft.settings.processes_enabled !== false}
                      onCheckedChange={(v) => setExtraSetting('processes_enabled', v)}
                      label="启用 OGC API Processes 异步处理"
                    />
                  </div>
                </>
              )}
            </CardContent>
          </Card>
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
      toast.success('全局运行设置已保存');
      void queryClient.invalidateQueries({ queryKey: queryKeys.settings(activeInstanceId) });
    },
  });

  const reloadCatalogMutation = useMutation({
    mutationFn: () => apiClient.system.reloadCatalog(),
    onSuccess: (res) => {
      toast.success('Catalog 目录已热重载', `当前修订版：rev #${res.revision}`);
      void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
    },
  });

  const resetCachesMutation = useMutation({
    mutationFn: () => apiClient.system.resetCaches(),
    onSuccess: () => {
      toast.success('资源与 L1 内存缓存已清空');
    },
  });

  const handleToggleKeepRunning = async (enabled: boolean) => {
    setDesktopUpdating(true);
    try {
      await platform.setKeepRunningOnClose(enabled);
      setTrayStatus((prev) => ({ ...prev, keepRunningOnClose: enabled }));
      toast.success(
        enabled ? '已开启关闭窗口后台驻留' : '已关闭后台驻留',
        enabled
          ? '关闭 Studio 窗口后本地 gs-server 引擎将继续服务 QGIS 等客户端 (DSK-26)。'
          : '关闭桌面窗口时将自动安全停止本地引擎。',
      );
    } catch (err) {
      toast.error('桌面托盘设置更新失败', err instanceof Error ? err.message : undefined);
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
        enabled ? '桌面局域网共享已启用' : '桌面局域网共享已关闭',
        enabled
          ? `监听地址 ${lanBindAddress}，已强制启用零信任鉴权保护 (DSK-11)。`
          : '已恢复仅限本机回环地址 127.0.0.1 访问。',
      );
    } catch (err) {
      toast.error('局域网共享更新失败', err instanceof Error ? err.message : undefined);
    } finally {
      setDesktopUpdating(false);
    }
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="全局运行设置与系统治理"
        subtitle="模块化管理内置 Rustls TLS、可信反向代理白名单、QoS 并发护栏、桌面 Sidecar 局域网共享及全局输出规范。"
        icon={<Settings className="h-4 w-4" />}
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
              leftIcon={<RefreshCw className="h-3.5 w-3.5" />}
              onClick={() => reloadCatalogMutation.mutate()}
            >
              热重载目录
            </Button>
            <Button
              size="sm"
              variant="outline"
              loading={resetCachesMutation.isPending}
              leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
              onClick={() => resetCachesMutation.mutate()}
            >
              清空 L1 缓存
            </Button>
            <Button
              size="sm"
              variant="primary"
              loading={saveMutation.isPending}
              leftIcon={<Save className="h-3.5 w-3.5" />}
              onClick={() => saveMutation.mutate()}
            >
              保存全局设置
            </Button>
          </>
        }
      />

      <div className="flex-1 overflow-auto p-4">
        <div className="mx-auto max-w-7xl space-y-4">
          {/* Core 2x2 Modular Operations Grid (Figma Screen 12 Bottom) */}
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
            {/* Module 1: TLS (rustls) */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader className="py-3">
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-status-ok-soft text-status-ok">
                    <Lock className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle className="text-xs">TLS 内置加密传输 (rustls)</CardTitle>
                    <p className="text-[11px] text-text-muted">纯 Rust 内存安全 HTTPS 终结 · 零 OpenSSL 依赖</p>
                  </div>
                </div>
                <div className="flex items-center gap-1.5 shrink-0">
                  <Badge variant="outline" className="font-mono text-[10px]">
                    CFG-12
                  </Badge>
                  <StatusPill enabled={tlsEnabled} trueLabel="HTTPS 启用" falseLabel="仅 HTTP" />
                </div>
              </CardHeader>
              <CardContent className="space-y-3.5 flex-1">
                <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-3.5">
                  <Switch
                    checked={tlsEnabled}
                    onCheckedChange={setTlsEnabled}
                    label="启用内置 Rustls TLS 监听器"
                    description="在 gs-server 进程内直接终结 TLS 1.3 / 1.2 连接，无需外置反向代理即可安全部署。"
                  />
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <div>
                    <FieldLabel>证书链 PEM 路径</FieldLabel>
                    <Input
                      inputSize="sm"
                      disabled={!tlsEnabled}
                      className="font-mono"
                      placeholder="/etc/geoserver-rs/tls/fullchain.pem"
                      value={tlsCertPath}
                      onChange={(e) => setTlsCertPath(e.target.value)}
                    />
                  </div>
                  <div>
                    <FieldLabel>私钥 PEM 路径</FieldLabel>
                    <Input
                      inputSize="sm"
                      disabled={!tlsEnabled}
                      className="font-mono"
                      placeholder="/etc/geoserver-rs/tls/privkey.pem"
                      value={tlsKeyPath}
                      onChange={(e) => setTlsKeyPath(e.target.value)}
                    />
                  </div>
                </div>

                <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3">
                  <Switch
                    checked={tlsAutoReload}
                    disabled={!tlsEnabled}
                    onCheckedChange={setTlsAutoReload}
                    label="证书文件变更时免重启热重载 (Hot Cert Reload)"
                    description="配合 ACME / 内网 PKI 自动轮换证书，零连接中断平滑切换。"
                  />
                </div>
              </CardContent>
            </Card>

            {/* Module 2: Trusted Proxies & Reverse Proxy */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader className="py-3">
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
                    <Network className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle className="text-xs">Trusted Proxies 与反向代理重写</CardTitle>
                    <p className="text-[11px] text-text-muted">严格限制可信网段传入 Forwarded / X-Forwarded-*</p>
                  </div>
                </div>
                <Badge variant="default" className="font-mono text-[10px]">
                  {trustedProxies.length} CIDRs · CFG-08
                </Badge>
              </CardHeader>
              <CardContent className="space-y-3.5 flex-1">
                <div>
                  <FieldLabel hint="用于重写 GetCapabilities 与 OGC API 外部访问链接">
                    Proxy Base URL
                  </FieldLabel>
                  <Input
                    className="font-mono text-xs"
                    placeholder="https://gis.internal.example/geoserver"
                    value={draft.proxy_base_url ?? ''}
                    onChange={(e) => setDraft({ ...draft, proxy_base_url: e.target.value })}
                  />
                </div>

                <div>
                  <FieldLabel hint="仅以下 CIDR 网段允许注入客户端真实 IP 与协议头">
                    可信代理网段白名单 (Trusted Proxies)
                  </FieldLabel>
                  <div className="flex items-center gap-1.5 mb-2">
                    <Input
                      inputSize="sm"
                      className="font-mono"
                      placeholder="例如 172.16.0.0/12"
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
                      添加
                    </Button>
                  </div>
                  <div className="flex flex-wrap gap-1.5 rounded-lg border border-border-subtle bg-bg-panel/45 p-2.5 min-h-[40px]">
                    {trustedProxies.map((cidr) => (
                      <Badge key={cidr} variant="outline" className="font-mono gap-1.5">
                        {cidr}
                        <button
                          type="button"
                          onClick={() => setTrustedProxies(trustedProxies.filter((p) => p !== cidr))}
                          className="hover:text-status-err cursor-pointer"
                          aria-label={`Remove ${cidr}`}
                        >
                          <Trash2 className="h-2.5 w-2.5" />
                        </button>
                      </Badge>
                    ))}
                  </div>
                </div>

                <div className="rounded-xl border border-status-ok/30 bg-status-ok-soft p-2.5 text-[11px] text-text-secondary space-y-1">
                  <div className="flex items-center gap-1.5 font-semibold text-status-ok">
                    <ShieldCheck className="h-3.5 w-3.5 shrink-0" />
                    Web 安全加固已开启 (B3 / SEC-01..04)
                  </div>
                  <p className="leading-relaxed">
                    控制面管理接口默认禁用 CORS 并强制校验 Host/Origin；OGC 端点强制启用 Host 白名单防御 DNS Rebinding。
                  </p>
                </div>
              </CardContent>
            </Card>

            {/* Module 3: QoS Concurrency Guardrails & Audit Retention */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader className="py-3">
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-status-info-soft text-status-info">
                    <Cpu className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle className="text-xs">QoS 并发护栏与审计保留</CardTitle>
                    <p className="text-[11px] text-text-muted">令牌桶限流、渲染池并发隔离与 429/503 背压保护</p>
                  </div>
                </div>
                <Badge variant={draft.rate_limit_enabled ? 'success' : 'warning'} dot>
                  {draft.rate_limit_enabled ? 'QOS 护栏生效' : '限流未启用'}
                </Badge>
              </CardHeader>
              <CardContent className="space-y-3.5 flex-1">
                <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-3.5">
                  <Switch
                    checked={draft.rate_limit_enabled}
                    onCheckedChange={(v) => setDraft({ ...draft, rate_limit_enabled: v })}
                    label="启用令牌桶限流与隔离并发池 (QOS-01..04)"
                    description="为 render、wfs-export、wcs 与 process 独立分配并发槽位，超载时返回标准 429 / 503。"
                  />
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                  <div>
                    <FieldLabel hint="全局渲染信号量上限">最大并发渲染数</FieldLabel>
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
                    <FieldLabel hint="审计日志自动归档周期">审计日志保留天数</FieldLabel>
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

                <div className="flex flex-wrap items-center gap-1.5 rounded-xl border border-border-subtle bg-bg-panel/40 px-3 py-2.5 text-[11px] text-text-muted">
                  <span className="mr-1 font-medium text-text-secondary">受保护隔离池：</span>
                  <Badge variant="info" className="font-mono text-[10px]">
                    render ({draft.max_concurrent_renders})
                  </Badge>
                  <Badge variant="outline" className="font-mono text-[10px]">
                    wfs-export
                  </Badge>
                  <Badge variant="outline" className="font-mono text-[10px]">
                    wcs-raster
                  </Badge>
                  <Badge variant="outline" className="font-mono text-[10px]">
                    ogc-process
                  </Badge>
                </div>
              </CardContent>
            </Card>

            {/* Module 4: Desktop Runtime, Tray & LAN Sharing */}
            <Card className="gs-card-elevated flex flex-col">
              <CardHeader className="py-3">
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-status-sync-soft text-status-sync">
                    <Laptop className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <CardTitle className="text-xs">桌面运行与局域网共享</CardTitle>
                    <p className="text-[11px] text-text-muted">Tauri Sidecar 托盘驻留、局域网安全暴露与故障恢复</p>
                  </div>
                </div>
                <Badge variant={platform.isDesktop() ? 'success' : 'secondary'} dot>
                  {platform.isDesktop() ? 'Tauri Desktop 运行时' : 'Web 浏览器控制台'}
                </Badge>
              </CardHeader>
              <CardContent className="space-y-3.5 flex-1">
                {!platform.isDesktop() && (
                  <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-2.5 text-[11px] text-text-muted">
                    当前运行于 Web 浏览器模式；在 Tauri 桌面工作站客户端中将自动激活本地 Sidecar 托盘驻留与一键局域网共享开关。
                  </div>
                )}

                <div className="space-y-3 rounded-xl border border-border-subtle bg-bg-panel/50 p-3.5">
                  <Switch
                    checked={trayStatus.keepRunningOnClose}
                    disabled={!platform.isDesktop() || desktopUpdating}
                    onCheckedChange={(v) => void handleToggleKeepRunning(v)}
                    label="关闭窗口后保持本地引擎后台运行 (DSK-26)"
                    description="最小化至系统托盘并维持本地 OGC 服务在线，方便 QGIS 持续连接；下次启动自动通过锁文件重新接管。"
                  />

                  <div className="border-t border-border-subtle pt-3 space-y-2.5">
                    <Switch
                      checked={trayStatus.lanSharingEnabled}
                      disabled={!platform.isDesktop() || desktopUpdating}
                      onCheckedChange={(v) => void handleToggleLanShare(v)}
                      label="开启桌面局域网共享 (绑定 0.0.0.0 · DSK-11)"
                      description="向局域网内协作成员共享本地地图服务，强制开启鉴权且禁止匿名管理访问。"
                    />

                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 pt-1">
                      <div>
                        <FieldLabel>局域网监听地址</FieldLabel>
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
                          label="自动签发自签名 TLS (CFG-13)"
                        />
                      </div>
                    </div>

                    {trayStatus.lanSharingEnabled && (
                      <div className="flex items-start gap-2 rounded-lg border border-status-warn/45 bg-status-warn-soft p-2.5 text-[11px] text-status-warn">
                        <ShieldAlert className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                        <span>
                          局域网共享已在 <code className="font-mono">{lanBindAddress}</code> 激活。请为协作成员签发受控 API Key，切勿直接共享个人会话令牌。
                        </span>
                      </div>
                    )}
                  </div>
                </div>

                {platform.isDesktop() && (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border-subtle bg-bg-panel/40 px-3 py-2 text-xs">
                    <span className="text-text-muted font-mono text-[11px] truncate">
                      {localSession
                        ? `PID ${localSession.pid} · 127.0.0.1:${localSession.port} · ${localSession.dataDir}`
                        : '由 Tauri 本地守护进程托管'}
                    </span>
                    <div className="flex items-center gap-1.5 shrink-0">
                      <Button
                        size="xs"
                        variant="outline"
                        onClick={() => void platform.restartLocalEngine({ safeMode: true })}
                      >
                        安全模式重启
                      </Button>
                      <Button
                        size="xs"
                        variant="secondary"
                        onClick={() => void platform.restartLocalEngine({ safeMode: false })}
                      >
                        重启引擎
                      </Button>
                    </div>
                  </div>
                )}
              </CardContent>
            </Card>
          </div>

          {/* Global Contact & Output Formatting Strip Card */}
          <Card className="gs-card-elevated">
            <CardHeader className="py-3">
              <div className="flex items-center gap-2">
                <Building2 className="h-4 w-4 text-accent" />
                <CardTitle className="text-xs">服务端联络元数据与全局输出规范</CardTitle>
              </div>
              <Badge variant="outline" className="font-mono text-[10px]">
                {draft.charset} · {draft.num_decimals} decimals
              </Badge>
            </CardHeader>
            <CardContent className="space-y-4">
              <div className="grid grid-cols-1 md:grid-cols-3 gap-3.5">
                <div>
                  <FieldLabel>运维组织 / 单位 (Organization)</FieldLabel>
                  <Input
                    value={draft.contact_organization ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_organization: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>联系人 (Contact Person)</FieldLabel>
                  <Input
                    value={draft.contact_person ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_person: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>联系邮箱 (Contact Email)</FieldLabel>
                  <Input
                    type="email"
                    placeholder="gis-ops@internal.example"
                    value={draft.contact_email ?? ''}
                    onChange={(e) => setDraft({ ...draft, contact_email: e.target.value })}
                  />
                </div>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-4 gap-3.5 items-end">
                <div>
                  <FieldLabel>字符集编码 (Charset)</FieldLabel>
                  <Input
                    className="font-mono"
                    value={draft.charset}
                    onChange={(e) => setDraft({ ...draft, charset: e.target.value })}
                  />
                </div>
                <div>
                  <FieldLabel>坐标输出小数位数</FieldLabel>
                  <Input
                    type="number"
                    min={0}
                    max={15}
                    value={draft.num_decimals}
                    onChange={(e) => setDraft({ ...draft, num_decimals: Number(e.target.value) })}
                  />
                </div>
                <div>
                  <FieldLabel>默认语言 (Default Language)</FieldLabel>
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
                <div className="rounded-lg border border-border-subtle bg-bg-panel/45 px-3 py-2">
                  <Switch
                    checked={draft.verbose_exceptions}
                    onCheckedChange={(v) => setDraft({ ...draft, verbose_exceptions: v })}
                    label="详细 OGC 异常堆栈"
                    description="生产加固环境建议关闭"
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
