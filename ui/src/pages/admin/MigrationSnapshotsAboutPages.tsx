import { useEffect, useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowRightLeft,
  Check,
  CheckCircle2,
  Clock,
  Code2,
  Cpu,
  Database,
  Download,
  Eye,
  FileCode2,
  Folder,
  FolderOpen,
  History,
  Info,
  KeyRound,
  Layers,
  Lock,
  Palette,
  Play,
  Plus,
  RotateCcw,
  Scale,
  Search,
  ShieldCheck,
  Trash2,
  Upload,
  XCircle,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type MigrationReport,
  type ModuleStatus,
  type SnapshotImportReport,
} from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  DataTable,
  Input,
  Select,
  StatCard,
  Switch,
  cn,
  formatBytes,
  type ColumnDef,
} from '@/components/ui';
import { MonacoCodeEditor } from '@/components/editor';
import {
  AdminPageHeader,
  FieldLabel,
  RefreshButton,
  StatusPill,
  formatTimestamp,
  formatUptime,
} from './shared';

/* ========================================================================== */
/* 1. Legacy GeoServer data_dir Migration Wizard (migration)                  */
/* ========================================================================== */

interface PathRemapRow {
  from: string;
  to: string;
}

const MIGRATION_STEPS = [
  { num: 1, title: '选择旧版目录', subtitle: 'Legacy data_dir' },
  { num: 2, title: '路径映射与密钥', subtitle: 'MIG-12 / MIG-04' },
  { num: 3, title: '预检试运行', subtitle: '只读零写入核验' },
  { num: 4, title: '正式原子提交', subtitle: '写入目录持久化' },
] as const;

function resolveCanonicalCount(
  counts: Record<string, number>,
  aliases: string[],
): { value: number; matchedKeys: string[] } {
  let total = 0;
  const matchedKeys: string[] = [];
  for (const [k, v] of Object.entries(counts)) {
    const normalized = k.toLowerCase().replace(/[\s_-]+/g, '');
    if (aliases.includes(normalized)) {
      total += v;
      matchedKeys.push(k);
    }
  }
  return { value: total, matchedKeys };
}

export function MigrationPage() {
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [sourceDir, setSourceDir] = useState('');
  const [masterPassword, setMasterPassword] = useState('');
  const [dryRun, setDryRun] = useState(true);
  const [remappings, setRemappings] = useState<PathRemapRow[]>([
    { from: '/opt/geoserver/data_dir/data', to: '/data/geoserver-rs' },
  ]);
  const [report, setReport] = useState<MigrationReport | null>(null);

  const migrationMutation = useMutation({
    mutationFn: (runDry: boolean) => {
      const pathMap: Record<string, string> = {};
      for (const row of remappings) {
        if (row.from.trim() && row.to.trim()) {
          pathMap[row.from.trim()] = row.to.trim();
        }
      }
      return apiClient.migration.run({
        source_data_dir: sourceDir.trim(),
        master_password: masterPassword.trim() || undefined,
        dry_run: runDry,
        path_remappings: Object.keys(pathMap).length > 0 ? pathMap : undefined,
      });
    },
    onSuccess: (res) => {
      setReport(res);
      toast.success(
        res.dry_run ? 'Migration dry-run complete' : 'Migration executed',
        `${Object.values(res.migrated_counts).reduce((a, b) => a + b, 0)} item(s) analyzed/migrated, ${res.warnings.length} warnings, ${res.errors.length} errors`,
      );
      if (!res.dry_run) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
      }
    },
  });

  // Compute current visual step across the 4-step migration pipeline
  const activeStep = useMemo(() => {
    if (report && !report.dry_run) return 5; // all 4 steps completed
    if (report && report.dry_run) return 4; // steps 1..3 completed, ready for step 4
    if (!sourceDir.trim()) return 1;
    const hasConfiguredPathsOrSecret =
      masterPassword.trim().length > 0 ||
      remappings.some((r) => r.from.trim().length > 0 && r.to.trim().length > 0);
    if (!hasConfiguredPathsOrSecret) return 2;
    return dryRun ? 3 : 4;
  }, [report, sourceDir, masterPassword, remappings, dryRun]);

  const fiveEntityStats = useMemo(() => {
    if (!report) return null;
    const counts = report.migrated_counts;
    const ws = resolveCanonicalCount(counts, ['workspace', 'workspaces']);
    const st = resolveCanonicalCount(counts, ['store', 'stores', 'datastore', 'datastores', 'coveragestore', 'coveragestores']);
    const ly = resolveCanonicalCount(counts, ['layer', 'layers', 'featuretype', 'featuretypes', 'coverage', 'coverages']);
    const sy = resolveCanonicalCount(counts, ['style', 'styles']);
    const ac = resolveCanonicalCount(counts, ['acl', 'acls', 'aclrule', 'aclrules', 'security', 'securityrules', 'rules']);

    const consumed = new Set([
      ...ws.matchedKeys,
      ...st.matchedKeys,
      ...ly.matchedKeys,
      ...sy.matchedKeys,
      ...ac.matchedKeys,
    ]);
    const extras = Object.entries(counts).filter(([k]) => !consumed.has(k));

    return {
      core: [
        { key: 'workspaces', label: '工作区 Workspaces', count: ws.value, icon: Folder },
        { key: 'stores', label: '数据源 Stores', count: st.value, icon: Database },
        { key: 'layers', label: '图层 Layers', count: ly.value, icon: Layers },
        { key: 'styles', label: '样式 Styles', count: sy.value, icon: Palette },
        { key: 'acl', label: '权限规则 ACL', count: ac.value, icon: ShieldCheck },
      ],
      extras,
      total: Object.values(counts).reduce((sum, n) => sum + n, 0),
    };
  }, [report]);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="旧版 GeoServer 数据目录迁移向导"
        subtitle="净室只读解析旧版 XML 目录、SLD 样式、切片网格、安全配置与密钥库，先预检诊断再原子提交（MIG-01..14）。"
        icon={<ArrowRightLeft className="h-5 w-5" />}
        badge={
          <Badge variant={dryRun ? 'success' : 'warning'} dot>
            {dryRun ? '预检模式（零写入）' : '正式原子提交'}
          </Badge>
        }
      />

      {/* 4-Step Wizard Progress Bar */}
      <div className="shrink-0 border-b border-border-subtle bg-bg-surface/90 px-6 py-4">
        <div className="mx-auto max-w-6xl grid grid-cols-2 md:grid-cols-4 gap-4">
          {MIGRATION_STEPS.map((st) => {
            const isCompleted = activeStep > st.num;
            const isCurrent = activeStep === st.num;
            return (
              <div
                key={st.num}
                className={cn(
                  'flex items-center gap-3 rounded-xl border px-4 py-3 transition-colors',
                  isCompleted
                    ? 'border-status-ok/35 bg-status-ok-soft/40'
                    : isCurrent
                      ? 'border-accent/50 bg-accent-soft/45'
                      : 'border-border-subtle bg-bg-panel/60',
                )}
              >
                <div
                  className={cn(
                    'flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-xs font-mono font-bold',
                    isCompleted
                      ? 'bg-status-ok text-text-inverse'
                      : isCurrent
                        ? 'bg-accent text-text-inverse'
                        : 'bg-bg-elevated text-text-muted border border-border-default',
                  )}
                >
                  {isCompleted ? <Check className="h-4 w-4" /> : st.num}
                </div>
                <div className="min-w-0">
                  <div
                    className={cn(
                      'text-sm font-semibold truncate',
                      isCompleted
                        ? 'text-status-ok'
                        : isCurrent
                          ? 'text-text-primary'
                          : 'text-text-muted',
                    )}
                  >
                    {st.title}
                  </div>
                  <div className="text-xs text-text-muted truncate mt-0.5">{st.subtitle}</div>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      <div className="flex-1 overflow-auto p-6">
        <div className="mx-auto max-w-6xl space-y-6">
          <Card elevated>
            <CardHeader>
              <div className="flex items-center gap-3">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent-soft text-accent border border-accent/25">
                  <FolderOpen className="h-4 w-4" />
                </div>
                <div>
                  <CardTitle>旧版数据目录、路径重映射与密钥配置</CardTitle>
                  <p className="text-xs text-text-muted mt-1">
                    非破坏性只读扫描 XML 描述符、SLD/CSS 样式、空间权限规则与加密数据存储凭据。
                  </p>
                </div>
              </div>
              <Badge variant="outline" className="font-mono">
                MIG-01..14
              </Badge>
            </CardHeader>

            <CardContent className="space-y-5">
              <div className="grid grid-cols-1 md:grid-cols-2 gap-5">
                <div>
                  <FieldLabel required>旧版 data_dir 目录路径</FieldLabel>
                  <div className="flex items-center gap-2">
                    <Input
                      className="font-mono"
                      placeholder="/var/lib/geoserver/data_dir"
                      value={sourceDir}
                      onChange={(e) => setSourceDir(e.target.value)}
                    />
                    {platform.isDesktop() && (
                      <Button
                        size="icon"
                        variant="secondary"
                        title="选择旧版 data_dir 文件夹"
                        onClick={async () => {
                          const res = await platform.openFileDialog({
                            title: 'Select Legacy GeoServer data_dir',
                            directory: true,
                            multiple: false,
                          });
                          if (!res.cancelled && res.paths[0]) {
                            setSourceDir(res.paths[0]);
                          }
                        }}
                      >
                        <FolderOpen className="h-4 w-4" />
                      </Button>
                    )}
                  </div>
                </div>

                <div>
                  <FieldLabel hint="选填 — 用于解密旧版密钥库密码 (MIG-04)">
                    旧版密钥库主密码
                  </FieldLabel>
                  <Input
                    type="password"
                    leftIcon={<KeyRound className="h-4 w-4" />}
                    placeholder="仅用于内存解密，绝不记录日志或落盘"
                    value={masterPassword}
                    onChange={(e) => setMasterPassword(e.target.value)}
                  />
                </div>
              </div>

              {/* Path Remappings (MIG-12) */}
              <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-4 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <FieldLabel hint="将旧主机上的 Shapefile / GeoTIFF 绝对路径映射至新主机路径">
                    数据文件路径重映射 (MIG-12)
                  </FieldLabel>
                  <Button
                    size="sm"
                    variant="outline"
                    leftIcon={<Plus className="h-3.5 w-3.5" />}
                    onClick={() => setRemappings([...remappings, { from: '', to: '' }])}
                  >
                    添加路径映射
                  </Button>
                </div>
                {remappings.map((row, idx) => (
                  <div key={idx} className="grid grid-cols-11 gap-2.5 items-center">
                    <Input
                      className="col-span-5 font-mono"
                      placeholder="旧服务器路径前缀"
                      value={row.from}
                      onChange={(e) => {
                        const next = [...remappings];
                        next[idx] = { ...row, from: e.target.value };
                        setRemappings(next);
                      }}
                    />
                    <span className="col-span-1 text-center font-mono text-sm text-text-muted">→</span>
                    <Input
                      className="col-span-4 font-mono"
                      placeholder="GeoServer-RS 新路径前缀"
                      value={row.to}
                      onChange={(e) => {
                        const next = [...remappings];
                        next[idx] = { ...row, to: e.target.value };
                        setRemappings(next);
                      }}
                    />
                    <Button
                      size="icon"
                      variant="ghost"
                      className="col-span-1 text-status-err hover:bg-status-err-soft"
                      onClick={() => setRemappings(remappings.filter((_, i) => i !== idx))}
                    >
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </div>
                ))}
              </div>

              <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-4">
                <Switch
                  checked={dryRun}
                  onCheckedChange={setDryRun}
                  label="仅执行预检诊断（推荐首次勾选）"
                  description="完整解析所有 XML 描述符、SLD/CSS 样式、权限属性与切片配置，零写入检查潜在兼容性问题。"
                />
              </div>

              <div className="flex flex-wrap items-center justify-between gap-4 border-t border-border-subtle pt-4 text-xs text-text-muted">
                <span>
                  提示：旧版 <code className="font-mono text-text-secondary">/geoserver/rest/*</code> 接口已升级为 GeoServer-RS <code className="font-mono text-text-secondary">/api/v1/*</code> OpenAPI 3.1 控制平面（LIC-18）。
                </span>
                <Button
                  size="md"
                  variant="primary"
                  loading={migrationMutation.isPending}
                  disabled={!sourceDir.trim()}
                  leftIcon={<Play className="h-4 w-4" />}
                  onClick={() => migrationMutation.mutate(dryRun)}
                >
                  {dryRun ? '开始预检扫描' : '执行正式原子迁移'}
                </Button>
              </div>
            </CardContent>
          </Card>

          {/* Prominent Green Dry-Run 5-Entity Stats Report Card */}
          {report && fiveEntityStats && (
            <Card
              elevated
              className={cn(
                'overflow-hidden',
                report.errors.length === 0 ? 'border-status-ok/50' : 'border-status-warn/50',
              )}
            >
              <CardHeader
                className={cn(
                  report.errors.length === 0
                    ? 'bg-status-ok-soft/65 border-b border-status-ok/25'
                    : 'bg-status-warn-soft/65 border-b border-status-warn/25',
                )}
              >
                <div className="flex flex-wrap items-center gap-3">
                  <span
                    className={cn(
                      'flex h-9 w-9 items-center justify-center rounded-xl border',
                      report.errors.length === 0
                        ? 'bg-status-ok text-text-inverse border-status-ok'
                        : 'bg-status-warn text-text-inverse border-status-warn',
                    )}
                  >
                    {report.errors.length === 0 ? (
                      <CheckCircle2 className="h-5 w-5" />
                    ) : (
                      <AlertTriangle className="h-5 w-5" />
                    )}
                  </span>
                  <div>
                    <CardTitle className="flex flex-wrap items-center gap-2">
                      <span>
                        {report.dry_run
                          ? '预检诊断报告（零写入）'
                          : '正式原子迁移完成报告'}
                      </span>
                      <Badge variant={report.dry_run ? 'success' : 'info'} dot>
                        {report.dry_run ? '预检通过' : '已正式提交'}
                      </Badge>
                      <Badge variant="outline" className="font-mono tabular-nums">
                        共 {fiveEntityStats.total} 个对象
                      </Badge>
                    </CardTitle>
                    <p className="text-xs text-text-secondary mt-1">
                      {report.errors.length === 0
                        ? '未检测到阻塞性结构错误，可随时一键转为正式提交并写入目录。'
                        : `发现 ${report.errors.length} 项错误，建议在正式提交前先核对处理。`}
                    </p>
                  </div>
                </div>

                {report.dry_run && report.errors.length === 0 && (
                  <Button
                    size="md"
                    variant="primary"
                    loading={migrationMutation.isPending}
                    leftIcon={<Play className="h-4 w-4" />}
                    onClick={() => {
                      setDryRun(false);
                      migrationMutation.mutate(false);
                    }}
                  >
                    确认并正式提交迁移
                  </Button>
                )}
              </CardHeader>

              <CardContent className="space-y-5 text-sm">
                {/* 5-Item Green Summary Grid (Workspaces / Stores / Layers / Styles / ACL) */}
                <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 gap-4">
                  {fiveEntityStats.core.map((metric) => {
                    const MetricIcon = metric.icon;
                    return (
                      <div
                        key={metric.key}
                        className="rounded-xl border border-status-ok/35 bg-status-ok-soft/45 p-4 transition-colors hover:border-status-ok/60"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-xs font-semibold text-status-ok truncate">
                            {metric.label}
                          </span>
                          <MetricIcon className="h-4 w-4 text-status-ok/85 shrink-0" />
                        </div>
                        <div className="mt-2.5 text-2xl font-mono font-bold tracking-tight text-text-primary tabular-nums">
                          {metric.count}
                        </div>
                        <div className="mt-1 text-xs text-text-muted">
                          {report.dry_run ? '已核验' : '已迁移'}
                        </div>
                      </div>
                    );
                  })}
                </div>

                {/* Additional backend entity counters if any */}
                {fiveEntityStats.extras.length > 0 && (
                  <div className="flex flex-wrap items-center gap-2 rounded-xl border border-border-subtle bg-bg-panel/50 px-4 py-3">
                    <span className="text-xs font-medium text-text-muted">其他解析对象：</span>
                    {fiveEntityStats.extras.map(([k, count]) => (
                      <Badge key={k} variant="secondary" className="font-mono tabular-nums">
                        {k}: {count}
                      </Badge>
                    ))}
                  </div>
                )}

                {report.warnings.length > 0 && (
                  <div className="space-y-2">
                    <div className="flex items-center gap-2 text-sm font-semibold text-status-warn">
                      <AlertTriangle className="h-4 w-4" />
                      告警信息 ({report.warnings.length})
                    </div>
                    <div className="max-h-48 overflow-auto rounded-xl border border-status-warn/35 bg-status-warn-soft/50 divide-y divide-border-subtle text-sm">
                      {report.warnings.map((w, i) => (
                        <div key={i} className="px-4 py-2.5">
                          <span className="font-mono font-semibold text-text-primary">{w.item}: </span>
                          <span className="text-text-secondary">{w.message}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                )}

                {report.unsupported.length > 0 && (
                  <div className="space-y-2">
                    <div className="text-sm font-semibold text-text-secondary">
                      待人工复核 / 不支持项 ({report.unsupported.length})
                    </div>
                    <div className="max-h-48 overflow-auto rounded-xl border border-border-subtle bg-bg-panel/50 divide-y divide-border-subtle text-sm">
                      {report.unsupported.map((u, i) => (
                        <div key={i} className="px-4 py-2.5">
                          <span className="font-mono font-semibold text-text-primary">{u.item}: </span>
                          <span className="text-text-muted">{u.reason}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                )}

                {report.errors.length > 0 && (
                  <div className="space-y-2">
                    <div className="flex items-center gap-2 text-sm font-semibold text-status-err">
                      <XCircle className="h-4 w-4" />
                      错误详情 ({report.errors.length})
                    </div>
                    <div className="max-h-48 overflow-auto rounded-xl border border-status-err/35 bg-status-err-soft/60 divide-y divide-border-subtle text-sm">
                      {report.errors.map((e, i) => (
                        <div key={i} className="px-4 py-2.5 text-status-err">
                          <span className="font-mono font-semibold">{e.item}: </span>
                          <span>{e.message}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                )}
              </CardContent>
            </Card>
          )}
        </div>
      </div>
    </div>
  );
}

/* ========================================================================== */
/* 2. Declarative YAML / JSON Catalog Snapshots (snapshots)                   */
/* ========================================================================== */

interface SavedSnapshotRecord {
  id: string;
  label: string;
  source: 'export' | 'file' | 'applied';
  scopeLabel: string;
  format: 'yaml' | 'json';
  revision?: number;
  createdAt: string;
  content: string;
}

const DEFAULT_SNAPSHOT_TEMPLATE = `# GeoServer-RS Declarative Catalog Snapshot (PER-13 / PER-14)
# Export from server or load a local YAML/JSON snapshot to inspect, diff, or rollback.
# Secrets are redacted automatically as \${ENV_VAR} placeholders — zero plaintext leaks.
version: "1.0"
redaction_policy: "env-placeholder"
catalog:
  workspaces: []
  stores:
    # Example credential redaction:
    # password: \${POSTGIS_PROD_PASSWORD}
    # token: \${S3_ACCESS_SECRET}
`;

function loadSnapshotHistory(instanceId: string): SavedSnapshotRecord[] {
  try {
    const raw = window.localStorage.getItem(`geoserver_rs.snapshot_history.${instanceId}`);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    return Array.isArray(parsed) ? (parsed as SavedSnapshotRecord[]) : [];
  } catch {
    return [];
  }
}

function persistSnapshotHistory(instanceId: string, items: SavedSnapshotRecord[]): void {
  try {
    window.localStorage.setItem(
      `geoserver_rs.snapshot_history.${instanceId}`,
      JSON.stringify(items.slice(0, 20)),
    );
  } catch {
    // ignore storage quota failures
  }
}

function renderRedactedLine(line: string) {
  const trimmed = line.trim();
  if (trimmed.startsWith('#')) {
    return <span className="text-text-subtle italic">{line}</span>;
  }

  // Highlight ${ENV_VAR} placeholders cleanly inside any YAML/JSON line
  const parts = line.split(/(\$\{[A-Za-z0-9_]+\})/g);
  return parts.map((segment, idx) => {
    if (/^\$\{[A-Za-z0-9_]+\}$/.test(segment)) {
      return (
        <span
          key={idx}
          className="inline-flex items-center rounded border border-status-ok/40 bg-status-ok-soft px-1.5 py-0 text-xs font-semibold text-status-ok"
        >
          {segment}
        </span>
      );
    }

    // Subtle YAML key coloring on first segment
    if (idx === 0) {
      const colonIdx = segment.indexOf(':');
      if (colonIdx > 0 && !segment.trimStart().startsWith('"')) {
        const keyPart = segment.slice(0, colonIdx);
        const restPart = segment.slice(colonIdx);
        return (
          <span key={idx}>
            <span className="text-accent font-medium">{keyPart}</span>
            <span className="text-text-primary">{restPart}</span>
          </span>
        );
      }
    }

    return (
      <span key={idx} className="text-text-primary">
        {segment}
      </span>
    );
  });
}

export function SnapshotsPage() {
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [workspaceFilter, setWorkspaceFilter] = useState('__all__');
  const [content, setContent] = useState(DEFAULT_SNAPSHOT_TEMPLATE);
  const [formatLang, setFormatLang] = useState<'yaml' | 'json'>('yaml');
  const [viewMode, setViewMode] = useState<'preview' | 'editor'>('preview');
  const [importReport, setImportReport] = useState<SnapshotImportReport | null>(null);
  const [history, setHistory] = useState<SavedSnapshotRecord[]>(() =>
    loadSnapshotHistory(activeInstanceId),
  );
  const [selectedHistoryId, setSelectedHistoryId] = useState<string | null>(null);
  const snapshotFileInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const loaded = loadSnapshotHistory(activeInstanceId);
    setHistory(loaded);
    setSelectedHistoryId(loaded[0]?.id ?? null);
  }, [activeInstanceId]);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const statusQuery = useQuery({
    queryKey: queryKeys.systemStatus(activeInstanceId),
    queryFn: () => apiClient.system.status(),
    retry: false,
  });

  const workspaces = workspacesQuery.data?.items ?? [];

  const appendHistory = (entry: Omit<SavedSnapshotRecord, 'id' | 'createdAt'>) => {
    const record: SavedSnapshotRecord = {
      ...entry,
      id: `snap-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      createdAt: new Date().toISOString(),
    };
    setHistory((prev) => {
      const next = [record, ...prev].slice(0, 20);
      persistSnapshotHistory(activeInstanceId, next);
      return next;
    });
    setSelectedHistoryId(record.id);
  };

  const resolveScopeLabel = () => {
    if (workspaceFilter === '__all__') return 'Entire Catalog';
    const ws = workspaces.find((w) => w.id === workspaceFilter);
    return ws ? `Workspace: ${ws.name}` : workspaceFilter;
  };

  const exportMutation = useMutation({
    mutationFn: () =>
      apiClient.snapshots.exportYaml(workspaceFilter === '__all__' ? undefined : workspaceFilter),
    onSuccess: (yaml) => {
      setFormatLang('yaml');
      setContent(yaml);
      setImportReport(null);
      setViewMode('preview');
      appendHistory({
        label: 'Exported Snapshot',
        source: 'export',
        scopeLabel: resolveScopeLabel(),
        format: 'yaml',
        revision: statusQuery.data?.catalog_revision,
        content: yaml,
      });
      toast.success('Declarative snapshot exported');
    },
  });

  const importMutation = useMutation({
    mutationFn: ({ payload, dryRun }: { payload: string; dryRun: boolean }) =>
      apiClient.snapshots.importYaml(payload, dryRun),
    onSuccess: (res, vars) => {
      setImportReport(res);
      toast.success(
        res.dry_run ? 'Snapshot dry-run verified' : 'Snapshot applied to catalog',
        `+${res.added} added, ~${res.updated} updated, ${res.conflicts.length} conflicts`,
      );
      if (!res.dry_run) {
        appendHistory({
          label: 'Applied Snapshot',
          source: 'applied',
          scopeLabel: resolveScopeLabel(),
          format: formatLang,
          revision: statusQuery.data?.catalog_revision,
          content: vars.payload,
        });
        void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
      }
    },
  });

  const envPlaceholders = useMemo(() => {
    const matches = content.match(/\$\{[A-Za-z0-9_]+\}/g) ?? [];
    return Array.from(new Set(matches));
  }, [content]);

  const previewLines = useMemo(() => content.split(/\r?\n/), [content]);

  const selectSnapshot = (rec: SavedSnapshotRecord) => {
    setSelectedHistoryId(rec.id);
    setFormatLang(rec.format);
    setContent(rec.content);
    setImportReport(null);
  };

  const handleRollbackSnapshot = (rec: SavedSnapshotRecord) => {
    selectSnapshot(rec);
    importMutation.mutate({ payload: rec.content, dryRun: true });
    toast.info(
      'Rollback snapshot staged',
      `Running Dry-Run validation for "${rec.label}". Click Apply Snapshot to commit rollback.`,
    );
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="声明式目录快照 (YAML / JSON)"
        subtitle="支持 GitOps 一键导出、变更预检、历史回滚与 ${ENV} 环境变量自动脱敏，安全备份整套空间目录（PER-13 / PER-14）。"
        icon={<FileCode2 className="h-5 w-5" />}
        badge={
          <Badge variant="success" dot>
            密钥自动脱敏 · {'${ENV}'}
          </Badge>
        }
        actions={
          <>
            <div className="w-52">
              <Select
                size="sm"
                value={workspaceFilter}
                onValueChange={setWorkspaceFilter}
                options={[
                  { value: '__all__', label: '全部目录（整库导出）' },
                  ...workspaces.map((w) => ({ value: w.id, label: `工作区: ${w.name}` })),
                ]}
              />
            </div>
            <Button
              size="sm"
              variant="secondary"
              loading={exportMutation.isPending}
              leftIcon={<Download className="h-4 w-4" />}
              onClick={() => exportMutation.mutate()}
            >
              从服务端导出
            </Button>
            <Button
              size="sm"
              variant="outline"
              onClick={() =>
                void platform.saveFileDialog({
                  defaultFileName: `geoserver-rs-snapshot.${formatLang}`,
                  content,
                  mimeType: formatLang === 'yaml' ? 'application/yaml' : 'application/json',
                })
              }
            >
              保存文件
            </Button>
            <input
              ref={snapshotFileInputRef}
              type="file"
              accept=".yaml,.yml,.json"
              className="hidden"
              onChange={async (e) => {
                const file = e.target.files?.[0];
                if (file) {
                  const text = await file.text();
                  const detectedFormat: 'yaml' | 'json' = file.name.toLowerCase().endsWith('.json')
                    ? 'json'
                    : 'yaml';
                  setFormatLang(detectedFormat);
                  setContent(text);
                  setImportReport(null);
                  appendHistory({
                    label: file.name,
                    source: 'file',
                    scopeLabel: '本地文件',
                    format: detectedFormat,
                    content: text,
                  });
                }
                e.target.value = '';
              }}
            />
            <Button
              size="sm"
              variant="outline"
              leftIcon={<Upload className="h-4 w-4" />}
              onClick={() => snapshotFileInputRef.current?.click()}
            >
              加载本地文件
            </Button>
          </>
        }
      />

      {/* Left Snapshot History + Right .gs-code-surface Preview/Editor Split */}
      <div className="flex-1 overflow-hidden p-5 md:p-6">
        <div className="mx-auto flex h-full max-w-[1600px] flex-col lg:flex-row gap-5 overflow-hidden">
          {/* LEFT: Snapshot History List */}
          <Card elevated className="flex flex-col lg:w-[340px] xl:w-[380px] shrink-0 overflow-hidden max-h-72 lg:max-h-none">
            <CardHeader className="shrink-0 bg-bg-panel/60">
              <CardTitle className="flex items-center gap-2">
                <History className="h-4 w-4 text-accent" />
                快照历史记录
              </CardTitle>
              <div className="flex items-center gap-1.5">
                {statusQuery.data && (
                  <Badge variant="outline" className="font-mono">
                    rev #{statusQuery.data.catalog_revision}
                  </Badge>
                )}
                <Badge variant="secondary" className="font-mono tabular-nums">
                  {history.length}
                </Badge>
              </div>
            </CardHeader>

            <div className="flex-1 overflow-auto p-3.5 space-y-3">
              {history.length === 0 ? (
                <div className="rounded-xl border border-dashed border-border-default bg-bg-panel/50 px-5 py-10 text-center space-y-3.5">
                  <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                    <Clock className="h-6 w-6" />
                  </div>
                  <div className="text-sm font-semibold text-text-primary">
                    尚未捕获任何目录快照
                  </div>
                  <p className="text-xs text-text-muted leading-relaxed">
                    从当前服务器导出实时目录，或载入本地 YAML/JSON 文件，即可随时安全预检与一键回滚。
                  </p>
                  <Button
                    size="md"
                    variant="primary"
                    loading={exportMutation.isPending}
                    leftIcon={<Download className="h-4 w-4" />}
                    onClick={() => exportMutation.mutate()}
                  >
                    立即导出当前快照
                  </Button>
                </div>
              ) : (
                history.map((rec) => {
                  const selected = selectedHistoryId === rec.id;
                  const secretCount = (rec.content.match(/\$\{[A-Za-z0-9_]+\}/g) ?? []).length;
                  return (
                    <div
                      key={rec.id}
                      onClick={() => selectSnapshot(rec)}
                      className={cn(
                        'group rounded-xl border p-3.5 transition-all cursor-pointer space-y-2.5',
                        selected
                          ? 'border-accent/55 bg-accent-soft/35 shadow-xs'
                          : 'border-border-subtle bg-bg-panel/45 hover:border-border-default hover:bg-bg-hover/50',
                      )}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex items-center gap-2 flex-wrap">
                            <span className="text-sm font-semibold text-text-primary truncate">
                              {rec.label}
                            </span>
                            <Badge
                              variant={
                                rec.source === 'applied'
                                  ? 'success'
                                  : rec.source === 'export'
                                    ? 'info'
                                    : 'sync'
                              }
                            >
                              {rec.format.toUpperCase()}
                            </Badge>
                          </div>
                          <div className="mt-1 text-xs text-text-muted truncate">
                            {rec.scopeLabel}
                            {rec.revision !== undefined ? ` · rev #${rec.revision}` : ''}
                          </div>
                        </div>

                        <Button
                          size="icon-sm"
                          variant="ghost"
                          title="删除本地快照记录"
                          className="text-text-muted hover:text-status-err hover:bg-status-err-soft shrink-0"
                          onClick={(e) => {
                            e.stopPropagation();
                            setHistory((prev) => {
                              const next = prev.filter((item) => item.id !== rec.id);
                              persistSnapshotHistory(activeInstanceId, next);
                              return next;
                            });
                            if (selectedHistoryId === rec.id) setSelectedHistoryId(null);
                          }}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      </div>

                      <div className="flex flex-wrap items-center justify-between gap-2 pt-2 border-t border-border-subtle/70 text-xs font-mono text-text-muted">
                        <span>{formatTimestamp(rec.createdAt)}</span>
                        <span className="tabular-nums">{formatBytes(rec.content.length)}</span>
                      </div>

                      <div className="flex items-center justify-between gap-2">
                        <Badge variant="success">
                          <Lock className="h-3 w-3" />
                          {secretCount > 0 ? `${secretCount} 处 \${ENV}` : '已脱敏'}
                        </Badge>
                        <Button
                          size="sm"
                          variant="outline"
                          leftIcon={<RotateCcw className="h-3.5 w-3.5" />}
                          loading={importMutation.isPending && selected}
                          onClick={(e) => {
                            e.stopPropagation();
                            handleRollbackSnapshot(rec);
                          }}
                        >
                          预检回滚
                        </Button>
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </Card>

          {/* RIGHT: .gs-code-surface Redacted YAML Preview Card + Monaco Editor */}
          <div className="flex flex-1 flex-col gap-4 min-w-0 overflow-hidden">
            <Card elevated className="flex flex-1 flex-col overflow-hidden">
              <CardHeader className="shrink-0 flex-wrap gap-3 bg-bg-panel/60">
                <div className="flex flex-wrap items-center gap-2.5">
                  <Badge variant="success" dot>
                    <ShieldCheck className="h-3.5 w-3.5" />
                    密钥脱敏 · {'${ENV}'}
                  </Badge>
                  {envPlaceholders.length > 0 && (
                    <Badge variant="outline" className="font-mono">
                      {envPlaceholders.length} 个环境变量占位符
                    </Badge>
                  )}
                  <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-surface p-0.5">
                    <button
                      type="button"
                      onClick={() => setViewMode('preview')}
                      className={cn(
                        'inline-flex items-center gap-1.5 rounded-md px-3 py-1 text-xs font-medium transition-colors cursor-pointer',
                        viewMode === 'preview'
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      <Eye className="h-3.5 w-3.5" />
                      脱敏预览
                    </button>
                    <button
                      type="button"
                      onClick={() => setViewMode('editor')}
                      className={cn(
                        'inline-flex items-center gap-1.5 rounded-md px-3 py-1 text-xs font-medium transition-colors cursor-pointer',
                        viewMode === 'editor'
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      <Code2 className="h-3.5 w-3.5" />
                      Monaco 编辑
                    </button>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2.5">
                  <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-surface p-0.5">
                    <button
                      type="button"
                      onClick={() => setFormatLang('yaml')}
                      className={cn(
                        'rounded-md px-2.5 py-1 font-mono text-xs font-medium transition-colors cursor-pointer',
                        formatLang === 'yaml'
                          ? 'bg-bg-elevated text-text-primary shadow-2xs'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      YAML
                    </button>
                    <button
                      type="button"
                      onClick={() => setFormatLang('json')}
                      className={cn(
                        'rounded-md px-2.5 py-1 font-mono text-xs font-medium transition-colors cursor-pointer',
                        formatLang === 'json'
                          ? 'bg-bg-elevated text-text-primary shadow-2xs'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      JSON
                    </button>
                  </div>

                  <Button
                    size="sm"
                    variant="secondary"
                    loading={importMutation.isPending}
                    onClick={() => importMutation.mutate({ payload: content, dryRun: true })}
                  >
                    预检校验
                  </Button>
                  <Button
                    size="sm"
                    variant="primary"
                    loading={importMutation.isPending}
                    onClick={() => importMutation.mutate({ payload: content, dryRun: false })}
                  >
                    应用快照
                  </Button>
                </div>
              </CardHeader>

              <div className="flex-1 overflow-hidden p-4 flex flex-col gap-3">
                {envPlaceholders.length > 0 && (
                  <div className="flex flex-wrap items-center gap-2 rounded-xl border border-status-ok/30 bg-status-ok-soft/45 px-4 py-2 text-xs shrink-0">
                    <Lock className="h-3.5 w-3.5 text-status-ok shrink-0" />
                    <span className="font-medium text-status-ok">已检测脱敏环境变量：</span>
                    {envPlaceholders.slice(0, 6).map((token) => (
                      <code
                        key={token}
                        className="rounded border border-status-ok/35 bg-bg-surface px-2 py-0.5 font-mono text-xs text-status-ok"
                      >
                        {token}
                      </code>
                    ))}
                    {envPlaceholders.length > 6 && (
                      <span className="text-text-muted">+{envPlaceholders.length - 6} 项</span>
                    )}
                  </div>
                )}

                {viewMode === 'preview' ? (
                  <div className="gs-code-surface flex-1 overflow-auto rounded-xl text-[13px] leading-6">
                    <div className="sticky top-0 z-10 flex items-center justify-between border-b border-border-subtle bg-bg-panel/90 px-4 py-2 text-xs text-text-muted backdrop-blur-xs">
                      <span className="font-mono">
                        geoserver-rs-snapshot.{formatLang} · 共 {previewLines.length} 行
                      </span>
                      <button
                        type="button"
                        onClick={() => setViewMode('editor')}
                        className="text-accent hover:underline cursor-pointer font-sans font-medium"
                      >
                        切换至代码编辑器 →
                      </button>
                    </div>
                    <div className="py-2.5">
                      {previewLines.map((line, i) => (
                        <div
                          key={i}
                          className="flex items-start px-4 py-0.5 hover:bg-bg-hover/40"
                        >
                          <span className="w-11 shrink-0 select-none pr-3 text-right font-mono text-xs text-text-subtle tabular-nums">
                            {i + 1}
                          </span>
                          <pre className="m-0 whitespace-pre-wrap break-all font-mono text-[13px] flex-1">
                            {renderRedactedLine(line)}
                          </pre>
                        </div>
                      ))}
                    </div>
                  </div>
                ) : (
                  <div className="flex-1 overflow-hidden">
                    <MonacoCodeEditor
                      language={formatLang}
                      height="100%"
                      value={content}
                      onChange={setContent}
                    />
                  </div>
                )}
              </div>
            </Card>

            {importReport && (
              <Card elevated className="shrink-0">
                <CardHeader>
                  <CardTitle>
                    {importReport.dry_run ? '快照预检差异摘要' : '快照应用结果摘要'}
                  </CardTitle>
                  <div className="flex flex-wrap items-center gap-2">
                    <Badge variant="success">+{importReport.added} 新增</Badge>
                    <Badge variant="sync">~{importReport.updated} 更新</Badge>
                    {importReport.conflicts.length > 0 && (
                      <Badge variant="destructive">{importReport.conflicts.length} 冲突</Badge>
                    )}
                    {importReport.warnings.length > 0 && (
                      <Badge variant="warning">{importReport.warnings.length} 告警</Badge>
                    )}
                  </div>
                </CardHeader>
                {(importReport.conflicts.length > 0 || importReport.warnings.length > 0) && (
                  <CardContent className="p-4 text-sm space-y-2 max-h-40 overflow-auto">
                    {importReport.conflicts.map((c, i) => (
                      <div
                        key={`c-${i}`}
                        className="rounded-lg bg-status-err-soft px-3 py-1.5 text-status-err font-mono text-xs"
                      >
                        CONFLICT: {c}
                      </div>
                    ))}
                    {importReport.warnings.map((w, i) => (
                      <div
                        key={`w-${i}`}
                        className="rounded-lg bg-status-warn-soft px-3 py-1.5 text-status-warn text-xs"
                      >
                        WARN: {w}
                      </div>
                    ))}
                  </CardContent>
                )}
              </Card>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

/* ========================================================================== */
/* 3. About, Version, Modules, Trademark Notice & Third-Party Licenses        */
/* ========================================================================== */

interface ThirdPartyLicenseItem {
  component: string;
  ecosystem: 'Rust' | 'Frontend' | 'Offline Asset';
  license: string;
  purpose: string;
}

const THIRD_PARTY_LICENSES: ThirdPartyLicenseItem[] = [
  { component: 'Tokio / Axum / Tower', ecosystem: 'Rust', license: 'MIT', purpose: 'Async HTTP/2 server & request middleware' },
  { component: 'SQLx (SQLite + PostgreSQL)', ecosystem: 'Rust', license: 'MIT OR Apache-2.0', purpose: 'Catalog persistence, WAL, LISTEN/NOTIFY & migrations' },
  { component: 'Rustls + Ring + WebPKI', ecosystem: 'Rust', license: 'Apache-2.0 / ISC / MIT', purpose: 'Pure-Rust built-in TLS without OpenSSL dynamic libraries' },
  { component: 'Geo / i_overlay / RStar / WKT', ecosystem: 'Rust', license: 'MIT OR Apache-2.0', purpose: 'Clean-room spatial geometry, clipping, boolean ops & R-tree' },
  { component: 'proj4rs + Embedded EPSG Registry', ecosystem: 'Rust', license: 'MIT / EPSG Terms', purpose: 'Offline coordinate reference transformation incl. CGCS2000' },
  { component: 'tiny-skia / cosmic-text / resvg', ecosystem: 'Rust', license: 'BSD-3-Clause / MIT OR Apache-2.0', purpose: 'Pure-Rust 2D cartographic rendering, CJK shaping & SVG symbols' },
  { component: 'Moka / imbl / ArcSwap', ecosystem: 'Rust', license: 'MIT OR Apache-2.0 / MPL-2.0', purpose: 'Lock-free persistent catalog snapshots & L1 tile cache' },
  { component: 'Argon2 / aes-gcm / jsonwebtoken', ecosystem: 'Rust', license: 'MIT OR Apache-2.0', purpose: 'Password hashing, secret encryption at rest & JWT auth' },
  { component: 'React 19 / React Router / Zustand', ecosystem: 'Frontend', license: 'MIT', purpose: 'Offline Studio & Admin UI framework and state management' },
  { component: 'MapLibre GL JS', ecosystem: 'Frontend', license: 'BSD-3-Clause', purpose: 'Offline WebGL map canvas & interactive spatial fence drawer' },
  { component: 'Monaco Editor', ecosystem: 'Frontend', license: 'MIT', purpose: 'Offline SLD, MapLibre JSON, SQL, CQL2 & YAML code editor' },
  { component: 'TanStack Query / Table / Virtual', ecosystem: 'Frontend', license: 'MIT', purpose: 'Virtualized tables, query caching & SSE invalidation' },
  { component: 'Radix UI / Tailwind CSS / Lucide', ecosystem: 'Frontend', license: 'MIT / ISC', purpose: 'Accessible UI primitives, design tokens & SVG iconography' },
  { component: 'Embedded Offline Glyphs & Basemap', ecosystem: 'Offline Asset', license: 'Apache-2.0 / ODbL / SIL OFL', purpose: 'Air-gapped Latin/CJK fallback fonts, SVG sprites & outline tiles' },
];

function PureRustEngineEmblem() {
  return (
    <div className="relative flex h-14 w-14 shrink-0 items-center justify-center rounded-2xl border border-accent/40 bg-accent-soft text-accent gs-glow-accent">
      <svg
        viewBox="0 0 48 48"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        className="h-8 w-8"
        aria-hidden="true"
      >
        <path
          d="M24 6L41 15.5L24 25L7 15.5L24 6Z"
          stroke="currentColor"
          strokeWidth="2.4"
          strokeLinejoin="round"
          fill="currentColor"
          fillOpacity="0.16"
        />
        <path
          d="M7 24L24 33.5L41 24"
          stroke="currentColor"
          strokeWidth="2.4"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path
          d="M7 32.5L24 42L41 32.5"
          stroke="currentColor"
          strokeWidth="2.4"
          strokeLinecap="round"
          strokeLinejoin="round"
          strokeOpacity="0.65"
        />
        <circle cx="24" cy="15.5" r="2.8" fill="currentColor" />
      </svg>
    </div>
  );
}

export function AboutPage() {
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const [licenseSearch, setLicenseSearch] = useState('');

  const statusQuery = useQuery({
    queryKey: queryKeys.systemStatus(activeInstanceId),
    queryFn: () => apiClient.system.status(),
    retry: false,
  });

  const modulesQuery = useQuery({
    queryKey: queryKeys.systemModules(activeInstanceId),
    queryFn: () => apiClient.system.modules(),
    retry: false,
  });

  const status = statusQuery.data;
  const modules = modulesQuery.data ?? [];

  const filteredLicenses = useMemo(() => {
    const q = licenseSearch.trim().toLowerCase();
    if (!q) return THIRD_PARTY_LICENSES;
    return THIRD_PARTY_LICENSES.filter(
      (l) =>
        l.component.toLowerCase().includes(q) ||
        l.ecosystem.toLowerCase().includes(q) ||
        l.license.toLowerCase().includes(q) ||
        l.purpose.toLowerCase().includes(q),
    );
  }, [licenseSearch]);

  const moduleColumns = useMemo<ColumnDef<ModuleStatus, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: '模块名称',
        cell: ({ row }) => (
          <div>
            <div className="font-medium text-text-primary">{row.original.name}</div>
            <div className="font-mono text-xs text-text-muted mt-0.5">{row.original.id}</div>
          </div>
        ),
      },
      {
        accessorKey: 'category',
        header: '分类',
        cell: ({ row }) => <Badge variant="outline">{row.original.category}</Badge>,
      },
      {
        accessorKey: 'enabled',
        header: '启用状态',
        cell: ({ row }) => <StatusPill enabled={row.original.enabled} />,
      },
      {
        accessorKey: 'available',
        header: '编译状态',
        cell: ({ row }) => (
          <Badge variant={row.original.available ? 'info' : 'warning'}>
            {row.original.available ? '已内置编译' : '可选特性'}
          </Badge>
        ),
      },
      {
        accessorKey: 'version',
        header: '版本',
        cell: ({ row }) => <span className="font-mono text-xs">{row.original.version}</span>,
      },
      {
        accessorKey: 'message',
        header: '说明',
        cell: ({ row }) => <span className="text-text-muted">{row.original.message ?? '—'}</span>,
      },
    ],
    [],
  );

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="关于 GeoServer-RS、引擎模块与合规声明"
        subtitle="纯 Rust 地理空间引擎版本信息、已编译模块状态、LIC-16 净室独立声明与第三方开源组件许可。"
        icon={<Info className="h-5 w-5" />}
        badge={
          <div className="flex items-center gap-2">
            <Badge variant="success" dot>
              Apache-2.0 OR MIT
            </Badge>
            <Badge variant="default">0 GPL / 0 JVM</Badge>
          </div>
        }
        actions={
          <RefreshButton
            label="刷新"
            loading={statusQuery.isFetching || modulesQuery.isFetching}
            onClick={() => {
              void statusQuery.refetch();
              void modulesQuery.refetch();
            }}
          />
        }
      />

      <div className="flex-1 overflow-auto p-6">
        <div className="mx-auto max-w-7xl space-y-6">
          {/* Pure Rust Engine Hero Banner */}
          <Card elevated className="overflow-hidden border-accent/35">
            <CardContent className="p-6">
              <div className="flex flex-col md:flex-row md:items-center justify-between gap-5">
                <div className="flex items-start gap-5">
                  <PureRustEngineEmblem />
                  <div className="space-y-2">
                    <div className="flex flex-wrap items-center gap-2.5">
                      <h2 className="text-xl font-bold tracking-tight text-text-primary">
                        GeoServer-RS Studio 2.0
                      </h2>
                      <Badge variant="default" className="font-mono">
                        {status ? `v${status.version}` : 'v0.1.0'}
                      </Badge>
                      {status?.git_sha && (
                        <Badge variant="outline" className="font-mono">
                          git {status.git_sha.slice(0, 10)}
                        </Badge>
                      )}
                    </div>
                    <p className="text-sm text-text-secondary max-w-3xl leading-relaxed">
                      从零构建的双形态纯 Rust 地理空间服务器与离线桌面工作站，原生兼容 OGC 开放协议，支持零拷贝本地空间数据直读与完全离线内网企业级部署。
                    </p>
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      <Badge variant="success" dot>
                        Apache-2.0 OR MIT
                      </Badge>
                      <Badge variant="default">0 GPL / 0 JVM</Badge>
                      <Badge variant="sync">Pure Rust Clean-Room</Badge>
                      <Badge variant="info">100% 离线运行 · 0 CDN</Badge>
                    </div>
                  </div>
                </div>
              </div>
            </CardContent>
          </Card>

          {/* Version & Runtime KPI Summary */}
          <div className="grid grid-cols-2 lg:grid-cols-4 gap-5">
            <StatCard
              label="产品与版本"
              value={status ? `v${status.version}` : 'v0.1.0'}
              sublabel={status?.git_sha ? `git ${status.git_sha.slice(0, 10)}` : 'Pure-Rust Engine'}
              icon={<Info className="h-4 w-4" />}
              tone="accent"
            />
            <StatCard
              label="运行模式"
              value={status ? (status.mode === 'desktop_local' ? '桌面本地模式' : '无头服务端模式') : '—'}
              sublabel={status ? `目录后端: ${status.catalog_backend} · rev ${status.catalog_revision}` : 'Unified gs-server engine'}
              icon={<Cpu className="h-4 w-4" />}
              tone="info"
            />
            <StatCard
              label="运行时长与内存"
              value={status ? formatUptime(status.uptime_secs) : '—'}
              sublabel={status ? `常驻内存 RSS: ${formatBytes(status.memory_rss_bytes)}` : '静态原生链接'}
              icon={<ShieldCheck className="h-4 w-4" />}
              tone="ok"
            />
            <StatCard
              label="开源协议与架构"
              value="Apache-2.0 / MIT"
              sublabel="0 GPL · 0 JVM · Clean-Room"
              icon={<Scale className="h-4 w-4" />}
              tone="sync"
            />
          </div>

          {/* LIC-16 Clean-Room Engineering & Trademark Compliance Card */}
          <Card elevated className="border-accent/40 overflow-hidden">
            <CardHeader className="bg-accent-soft/35 border-b border-accent/25">
              <CardTitle className="flex items-center gap-2">
                <Scale className="h-4 w-4 text-accent" />
                LIC-16 净室实现与商标独立合规声明 (D-11)
              </CardTitle>
              <div className="flex flex-wrap items-center gap-2">
                <Badge variant="success" dot>
                  Apache-2.0 OR MIT
                </Badge>
                <Badge variant="default">0 GPL / 0 JVM</Badge>
                <Badge variant="outline" className="font-mono">
                  LIC-16
                </Badge>
              </div>
            </CardHeader>
            <CardContent className="space-y-5 text-sm text-text-secondary leading-relaxed">
              <p>
                <strong className="text-text-primary">GeoServer-RS</strong> 是一套基于 Rust 与 TypeScript 独立净室实现的地理空间服务器与桌面工作站，严格遵循公开 OGC 国际标准（WMS、WFS、WFS-T、WMTS、WCS 2.0.1、OGC API Features/Tiles/Maps/Styles/Coverages/Processes、SLD/SE、CQL2）及 MapLibre 样式规范构建。
              </p>

              <div className="rounded-xl border border-border-default bg-bg-panel/70 p-4">
                <div className="text-xs font-semibold uppercase tracking-wider text-text-primary mb-1.5">
                  商标独立声明 (LIC-16)
                </div>
                <p className="text-sm text-text-secondary leading-relaxed">
                  GeoServer-RS{' '}
                  <em className="font-medium text-text-primary">
                    与 OSGeo 官方 Java GeoServer 项目无任何隶属、背书或代码衍生关系
                  </em>
                  。未复制或翻译 Java GeoServer 的任何源代码、默认样式、图标、译文或测试数据集；所有互操作兼容性均严格遵循公开的 OGC 协议与开放规范。
                </p>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
                <div className="rounded-xl border border-status-ok/30 bg-status-ok-soft/40 p-4">
                  <div className="text-sm font-semibold text-status-ok">0 GPL / 宽松许可内核</div>
                  <p className="mt-1.5 text-xs text-text-secondary leading-relaxed">
                    采用 Apache-2.0 OR MIT 双许可协议，所有 Rust 与前端依赖均经过宽松开源合规审计。
                  </p>
                </div>
                <div className="rounded-xl border border-accent/30 bg-accent-soft/40 p-4">
                  <div className="text-sm font-semibold text-accent">0 JVM / 静态原生二进制</div>
                  <p className="mt-1.5 text-xs text-text-secondary leading-relaxed">
                    直接编译为本地原生机器码，无需安装 JVM、OpenSSL 动态库或外部运行时环境。
                  </p>
                </div>
                <div className="rounded-xl border border-status-sync/30 bg-status-sync-soft/40 p-4">
                  <div className="text-sm font-semibold text-status-sync">完全离线内网保障</div>
                  <p className="mt-1.5 text-xs text-text-secondary leading-relaxed">
                    零外部 HTTP/HTTPS CDN 请求；WebWorkers、中文字形库与 EPSG 坐标系注册表全部本地内嵌。
                  </p>
                </div>
              </div>
            </CardContent>
          </Card>

          {/* Enabled Cargo Features */}
          {(() => {
            const displayedFeatures =
              status?.enabled_features && status.enabled_features.length > 0
                ? status.enabled_features
                : ['sqlite', 'wms', 'wfs', 'wmts', 'wcs', 'ogcapi', 'mvt', 'spatial-acl', 'offline-ui'];
            return (
              <Card elevated>
                <CardHeader>
                  <CardTitle>已编译 Cargo 特性与引擎能力</CardTitle>
                  <Badge variant="secondary" className="font-mono">
                    {displayedFeatures.length} 项特性
                  </Badge>
                </CardHeader>
                <CardContent className="flex flex-wrap gap-2">
                  {displayedFeatures.map((feat) => (
                    <Badge key={feat} variant="default" className="font-mono">
                      {feat}
                    </Badge>
                  ))}
                </CardContent>
              </Card>
            );
          })()}

          {/* Modules Status Table */}
          <Card elevated className="overflow-hidden">
            <CardHeader>
              <CardTitle>已注册引擎模块</CardTitle>
              <Badge variant="secondary" className="font-mono">
                {modules.length} 个模块
              </Badge>
            </CardHeader>
            <CardContent className="p-0">
              <DataTable
                data={modules}
                columns={moduleColumns}
                virtualized={false}
                loading={modulesQuery.isLoading}
                getRowId={(r) => r.id}
                emptyMessage="连接至运行中的 gs-server 实例即可查看实时引擎模块状态。"
                className="border-0 rounded-none"
              />
            </CardContent>
          </Card>

          {/* Third-Party Licenses */}
          <Card elevated className="overflow-hidden">
            <CardHeader>
              <CardTitle>第三方开源组件许可与离线资源清单</CardTitle>
              <div className="w-64">
                <Input
                  leftIcon={<Search className="h-4 w-4" />}
                  placeholder="搜索组件、生态或开源协议..."
                  value={licenseSearch}
                  clearable
                  onClear={() => setLicenseSearch('')}
                  onChange={(e) => setLicenseSearch(e.target.value)}
                />
              </div>
            </CardHeader>
            <CardContent className="p-0 overflow-x-auto">
              <table className="w-full text-left text-sm border-collapse">
                <thead className="bg-bg-panel/90 border-b border-border-subtle text-xs font-semibold uppercase tracking-wider text-text-muted">
                  <tr>
                    <th className="px-5 py-3">组件名称</th>
                    <th className="px-5 py-3">所属生态</th>
                    <th className="px-5 py-3">开源许可</th>
                    <th className="px-5 py-3">主要用途</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-border-subtle">
                  {filteredLicenses.map((item) => (
                    <tr key={item.component} className="hover:bg-bg-hover/60 transition-colors">
                      <td className="px-5 py-3 font-medium text-text-primary">{item.component}</td>
                      <td className="px-5 py-3">
                        <Badge
                          variant={
                            item.ecosystem === 'Rust'
                              ? 'default'
                              : item.ecosystem === 'Frontend'
                                ? 'sync'
                                : 'success'
                          }
                        >
                          {item.ecosystem}
                        </Badge>
                      </td>
                      <td className="px-5 py-3 font-mono text-xs text-accent">{item.license}</td>
                      <td className="px-5 py-3 text-text-secondary">{item.purpose}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </CardContent>
          </Card>
        </div>
      </div>
    </div>
  );
}
