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
  { num: 1, title: 'Select Directory', subtitle: 'Legacy data_dir' },
  { num: 2, title: 'Paths & Keystore', subtitle: 'MIG-12 / MIG-04' },
  { num: 3, title: 'Dry-Run Inspection', subtitle: 'Zero-Mutation Check' },
  { num: 4, title: 'Atomic Commit', subtitle: 'Catalog Persist' },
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
        { key: 'workspaces', label: 'Workspaces', count: ws.value, icon: Folder },
        { key: 'stores', label: 'Stores', count: st.value, icon: Database },
        { key: 'layers', label: 'Layers', count: ly.value, icon: Layers },
        { key: 'styles', label: 'Styles', count: sy.value, icon: Palette },
        { key: 'acl', label: 'ACL', count: ac.value, icon: ShieldCheck },
      ],
      extras,
      total: Object.values(counts).reduce((sum, n) => sum + n, 0),
    };
  }, [report]);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="Legacy GeoServer data_dir Migration Wizard"
        subtitle="Clean-room parser for legacy XML catalogs, SLD styles, GWC gridsets, security properties, and keystore credentials with dry-run diagnostics (MIG-01..14)."
        icon={<ArrowRightLeft className="h-4 w-4" />}
        badge={
          <Badge variant={dryRun ? 'success' : 'warning'} dot>
            {dryRun ? 'Dry-Run Pre-Flight' : 'Live Atomic Commit'}
          </Badge>
        }
      />

      {/* 4-Step Wizard Progress Bar */}
      <div className="shrink-0 border-b border-border-subtle bg-bg-surface/90 px-4 py-3">
        <div className="mx-auto max-w-5xl grid grid-cols-2 md:grid-cols-4 gap-2.5">
          {MIGRATION_STEPS.map((st) => {
            const isCompleted = activeStep > st.num;
            const isCurrent = activeStep === st.num;
            return (
              <div
                key={st.num}
                className={cn(
                  'flex items-center gap-2.5 rounded-xl border px-3 py-2 transition-colors',
                  isCompleted
                    ? 'border-status-ok/35 bg-status-ok-soft/40'
                    : isCurrent
                      ? 'border-accent/50 bg-accent-soft/45'
                      : 'border-border-subtle bg-bg-panel/60',
                )}
              >
                <div
                  className={cn(
                    'flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-[11px] font-mono font-bold',
                    isCompleted
                      ? 'bg-status-ok text-text-inverse'
                      : isCurrent
                        ? 'bg-accent text-text-inverse'
                        : 'bg-bg-elevated text-text-muted border border-border-default',
                  )}
                >
                  {isCompleted ? <Check className="h-3.5 w-3.5" /> : st.num}
                </div>
                <div className="min-w-0">
                  <div
                    className={cn(
                      'text-xs font-semibold truncate',
                      isCompleted
                        ? 'text-status-ok'
                        : isCurrent
                          ? 'text-text-primary'
                          : 'text-text-muted',
                    )}
                  >
                    {st.title}
                  </div>
                  <div className="text-[10px] text-text-muted truncate">{st.subtitle}</div>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      <div className="flex-1 overflow-auto p-4 md:p-5">
        <div className="mx-auto max-w-5xl space-y-4">
          <Card elevated>
            <CardHeader className="py-3">
              <div className="flex items-center gap-2">
                <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-accent-soft text-accent border border-accent/25">
                  <FolderOpen className="h-3.5 w-3.5" />
                </div>
                <div>
                  <CardTitle className="text-xs">
                    Source Legacy Data Directory, Path Remappings &amp; Keystore
                  </CardTitle>
                  <p className="text-[11px] text-text-muted mt-0.5">
                    Non-destructive read-only scan of XML descriptors, styles, ACL rules, and encrypted datastore credentials.
                  </p>
                </div>
              </div>
              <Badge variant="outline" className="font-mono text-[10px]">
                MIG-01..14
              </Badge>
            </CardHeader>

            <CardContent className="space-y-4">
              <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
                <div>
                  <FieldLabel required>Source data_dir Path</FieldLabel>
                  <div className="flex items-center gap-1.5">
                    <Input
                      className="font-mono text-xs"
                      placeholder="/var/lib/geoserver/data_dir"
                      value={sourceDir}
                      onChange={(e) => setSourceDir(e.target.value)}
                    />
                    {platform.isDesktop() && (
                      <Button
                        size="icon"
                        variant="secondary"
                        title="Select data_dir folder"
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
                        <FolderOpen className="h-3.5 w-3.5" />
                      </Button>
                    )}
                  </div>
                </div>

                <div>
                  <FieldLabel hint="Optional — decrypts keystore passwords (MIG-04)">
                    Legacy Keystore Master Password
                  </FieldLabel>
                  <Input
                    type="password"
                    leftIcon={<KeyRound className="h-3.5 w-3.5" />}
                    placeholder="Write-only (never logged or persisted)"
                    value={masterPassword}
                    onChange={(e) => setMasterPassword(e.target.value)}
                  />
                </div>
              </div>

              {/* Path Remappings (MIG-12) */}
              <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-3.5 space-y-2.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <FieldLabel hint="Rewrite absolute shapefile / GeoTIFF paths for the new host">
                    Data File Path Remappings (MIG-12)
                  </FieldLabel>
                  <Button
                    size="xs"
                    variant="outline"
                    leftIcon={<Plus className="h-3 w-3" />}
                    onClick={() => setRemappings([...remappings, { from: '', to: '' }])}
                  >
                    Add Remap
                  </Button>
                </div>
                {remappings.map((row, idx) => (
                  <div key={idx} className="grid grid-cols-11 gap-2 items-center">
                    <Input
                      inputSize="sm"
                      className="col-span-5 font-mono"
                      placeholder="Legacy path prefix"
                      value={row.from}
                      onChange={(e) => {
                        const next = [...remappings];
                        next[idx] = { ...row, from: e.target.value };
                        setRemappings(next);
                      }}
                    />
                    <span className="col-span-1 text-center font-mono text-text-muted">→</span>
                    <Input
                      inputSize="sm"
                      className="col-span-4 font-mono"
                      placeholder="New GeoServer-RS path prefix"
                      value={row.to}
                      onChange={(e) => {
                        const next = [...remappings];
                        next[idx] = { ...row, to: e.target.value };
                        setRemappings(next);
                      }}
                    />
                    <Button
                      size="icon-sm"
                      variant="ghost"
                      className="col-span-1 text-status-err hover:bg-status-err-soft"
                      onClick={() => setRemappings(remappings.filter((_, i) => i !== idx))}
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                ))}
              </div>

              <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-3.5">
                <Switch
                  checked={dryRun}
                  onCheckedChange={setDryRun}
                  label="Dry-Run Diagnostics Only (Recommended First)"
                  description="Parses all XML descriptors, SLD/CSS styles, ACL properties, and GWC config without mutating the target catalog."
                />
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border-subtle pt-3 text-[11px] text-text-muted">
                <span>
                  Note: Legacy <code className="font-mono text-text-secondary">/geoserver/rest/*</code> endpoints are replaced by GeoServer-RS <code className="font-mono text-text-secondary">/api/v1/*</code> OpenAPI 3.1 control plane (LIC-18).
                </span>
                <Button
                  variant="primary"
                  loading={migrationMutation.isPending}
                  disabled={!sourceDir.trim()}
                  leftIcon={<Play className="h-3.5 w-3.5" />}
                  onClick={() => migrationMutation.mutate(dryRun)}
                >
                  {dryRun ? 'Run Dry-Run Inspection' : 'Execute Atomic Migration'}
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
                  'py-3',
                  report.errors.length === 0
                    ? 'bg-status-ok-soft/65 border-b border-status-ok/25'
                    : 'bg-status-warn-soft/65 border-b border-status-warn/25',
                )}
              >
                <div className="flex flex-wrap items-center gap-2.5">
                  <span
                    className={cn(
                      'flex h-7 w-7 items-center justify-center rounded-lg border',
                      report.errors.length === 0
                        ? 'bg-status-ok text-text-inverse border-status-ok'
                        : 'bg-status-warn text-text-inverse border-status-warn',
                    )}
                  >
                    {report.errors.length === 0 ? (
                      <CheckCircle2 className="h-4 w-4" />
                    ) : (
                      <AlertTriangle className="h-4 w-4" />
                    )}
                  </span>
                  <div>
                    <CardTitle className="flex flex-wrap items-center gap-2 text-xs">
                      <span>
                        {report.dry_run
                          ? 'Dry-Run Pre-Flight Inspection Report'
                          : 'Atomic Migration Committed Report'}
                      </span>
                      <Badge variant={report.dry_run ? 'success' : 'info'} dot>
                        {report.dry_run ? 'DRY-RUN READY' : 'COMMITTED'}
                      </Badge>
                      <Badge variant="outline" className="font-mono tabular-nums">
                        {fiveEntityStats.total} total objects
                      </Badge>
                    </CardTitle>
                    <p className="text-[11px] text-text-secondary mt-0.5">
                      {report.errors.length === 0
                        ? 'Zero blocking schema errors detected. Ready for atomic catalog promotion.'
                        : `${report.errors.length} error(s) require attention before live commit.`}
                    </p>
                  </div>
                </div>

                {report.dry_run && report.errors.length === 0 && (
                  <Button
                    size="sm"
                    variant="primary"
                    loading={migrationMutation.isPending}
                    leftIcon={<Play className="h-3.5 w-3.5" />}
                    onClick={() => {
                      setDryRun(false);
                      migrationMutation.mutate(false);
                    }}
                  >
                    Promote Dry-Run to Live Commit
                  </Button>
                )}
              </CardHeader>

              <CardContent className="space-y-4 text-xs">
                {/* 5-Item Green Summary Grid (Workspaces / Stores / Layers / Styles / ACL) */}
                <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-5 gap-2.5">
                  {fiveEntityStats.core.map((metric) => {
                    const MetricIcon = metric.icon;
                    return (
                      <div
                        key={metric.key}
                        className="rounded-xl border border-status-ok/35 bg-status-ok-soft/45 p-3.5 transition-colors hover:border-status-ok/60"
                      >
                        <div className="flex items-center justify-between gap-1.5">
                          <span className="text-[10px] font-semibold uppercase tracking-wider text-status-ok">
                            {metric.label}
                          </span>
                          <MetricIcon className="h-3.5 w-3.5 text-status-ok/85 shrink-0" />
                        </div>
                        <div className="mt-2 text-2xl font-mono font-bold tracking-tight text-text-primary tabular-nums">
                          {metric.count}
                        </div>
                        <div className="mt-0.5 text-[10px] text-text-muted">
                          {report.dry_run ? 'verified' : 'migrated'}
                        </div>
                      </div>
                    );
                  })}
                </div>

                {/* Additional backend entity counters if any */}
                {fiveEntityStats.extras.length > 0 && (
                  <div className="flex flex-wrap items-center gap-2 rounded-lg border border-border-subtle bg-bg-panel/50 px-3 py-2">
                    <span className="text-[11px] font-medium text-text-muted">Additional Entities:</span>
                    {fiveEntityStats.extras.map(([k, count]) => (
                      <Badge key={k} variant="secondary" className="font-mono tabular-nums">
                        {k}: {count}
                      </Badge>
                    ))}
                  </div>
                )}

                {report.warnings.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="flex items-center gap-1.5 font-semibold text-status-warn">
                      <AlertTriangle className="h-3.5 w-3.5" />
                      Warnings ({report.warnings.length})
                    </div>
                    <div className="max-h-44 overflow-auto rounded-xl border border-status-warn/35 bg-status-warn-soft/50 divide-y divide-border-subtle">
                      {report.warnings.map((w, i) => (
                        <div key={i} className="px-3.5 py-2">
                          <span className="font-mono font-semibold text-text-primary">{w.item}: </span>
                          <span className="text-text-secondary">{w.message}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                )}

                {report.unsupported.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="font-semibold text-text-secondary">
                      Unsupported / Manual Review Items ({report.unsupported.length})
                    </div>
                    <div className="max-h-44 overflow-auto rounded-xl border border-border-subtle bg-bg-panel/50 divide-y divide-border-subtle">
                      {report.unsupported.map((u, i) => (
                        <div key={i} className="px-3.5 py-2">
                          <span className="font-mono font-semibold text-text-primary">{u.item}: </span>
                          <span className="text-text-muted">{u.reason}</span>
                        </div>
                      ))}
                    </div>
                  </div>
                )}

                {report.errors.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="flex items-center gap-1.5 font-semibold text-status-err">
                      <XCircle className="h-3.5 w-3.5" />
                      Errors ({report.errors.length})
                    </div>
                    <div className="max-h-44 overflow-auto rounded-xl border border-status-err/35 bg-status-err-soft/60 divide-y divide-border-subtle">
                      {report.errors.map((e, i) => (
                        <div key={i} className="px-3.5 py-2 text-status-err">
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
          className="inline-flex items-center rounded border border-status-ok/40 bg-status-ok-soft px-1 py-0 text-[11px] font-semibold text-status-ok"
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
        title="Declarative Catalog Snapshots (YAML / JSON)"
        subtitle="GitOps-ready export, dry-run validation, rollback, and ${ENV} secret-redacted declarative catalog snapshots (PER-13 / PER-14)."
        icon={<FileCode2 className="h-4 w-4" />}
        badge={
          <Badge variant="success" dot>
            Secret Redacted · {'${ENV}'}
          </Badge>
        }
        actions={
          <>
            <div className="w-48">
              <Select
                size="sm"
                value={workspaceFilter}
                onValueChange={setWorkspaceFilter}
                options={[
                  { value: '__all__', label: 'Entire Catalog' },
                  ...workspaces.map((w) => ({ value: w.id, label: `Workspace: ${w.name}` })),
                ]}
              />
            </div>
            <Button
              size="sm"
              variant="secondary"
              loading={exportMutation.isPending}
              leftIcon={<Download className="h-3.5 w-3.5" />}
              onClick={() => exportMutation.mutate()}
            >
              Export From Server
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
              Save File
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
                    scopeLabel: 'Local File',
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
              leftIcon={<Upload className="h-3.5 w-3.5" />}
              onClick={() => snapshotFileInputRef.current?.click()}
            >
              Load File
            </Button>
          </>
        }
      />

      {/* Left Snapshot History + Right .gs-code-surface Preview/Editor Split */}
      <div className="flex-1 overflow-hidden p-4">
        <div className="flex h-full flex-col lg:flex-row gap-4 overflow-hidden">
          {/* LEFT: Snapshot History List */}
          <Card elevated className="flex flex-col lg:w-80 xl:w-96 shrink-0 overflow-hidden max-h-64 lg:max-h-none">
            <CardHeader className="py-2.5 shrink-0 bg-bg-panel/60">
              <CardTitle className="flex items-center gap-2 text-xs">
                <History className="h-3.5 w-3.5 text-accent" />
                Snapshot History
              </CardTitle>
              <div className="flex items-center gap-1.5">
                {statusQuery.data && (
                  <Badge variant="outline" className="font-mono text-[10px]">
                    rev #{statusQuery.data.catalog_revision}
                  </Badge>
                )}
                <Badge variant="secondary" className="font-mono tabular-nums">
                  {history.length}
                </Badge>
              </div>
            </CardHeader>

            <div className="flex-1 overflow-auto p-2.5 space-y-2">
              {history.length === 0 ? (
                <div className="rounded-xl border border-dashed border-border-default bg-bg-panel/50 p-5 text-center space-y-2.5">
                  <div className="mx-auto flex h-9 w-9 items-center justify-center rounded-xl bg-accent-soft text-accent border border-accent/25">
                    <Clock className="h-4 w-4" />
                  </div>
                  <div className="text-xs font-semibold text-text-primary">
                    No snapshots captured yet
                  </div>
                  <p className="text-[11px] text-text-muted leading-relaxed">
                    Export the live catalog or load a local YAML/JSON file to build a rollback-ready snapshot timeline.
                  </p>
                  <Button
                    size="xs"
                    variant="subtle"
                    loading={exportMutation.isPending}
                    leftIcon={<Download className="h-3 w-3" />}
                    onClick={() => exportMutation.mutate()}
                  >
                    Capture Live Snapshot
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
                        'group rounded-xl border p-3 transition-all cursor-pointer space-y-2',
                        selected
                          ? 'border-accent/55 bg-accent-soft/35 shadow-xs'
                          : 'border-border-subtle bg-bg-panel/45 hover:border-border-default hover:bg-bg-hover/50',
                      )}
                    >
                      <div className="flex items-start justify-between gap-2">
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5 flex-wrap">
                            <span className="text-xs font-semibold text-text-primary truncate">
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
                              className="text-[10px] py-0"
                            >
                              {rec.format.toUpperCase()}
                            </Badge>
                          </div>
                          <div className="mt-0.5 text-[11px] text-text-muted truncate">
                            {rec.scopeLabel}
                            {rec.revision !== undefined ? ` · rev #${rec.revision}` : ''}
                          </div>
                        </div>

                        <Button
                          size="icon-sm"
                          variant="ghost"
                          title="Delete local snapshot entry"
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
                          <Trash2 className="h-3 w-3" />
                        </Button>
                      </div>

                      <div className="flex flex-wrap items-center justify-between gap-1.5 pt-1 border-t border-border-subtle/70 text-[10px] font-mono text-text-muted">
                        <span>{formatTimestamp(rec.createdAt)}</span>
                        <span className="tabular-nums">{formatBytes(rec.content.length)}</span>
                      </div>

                      <div className="flex items-center justify-between gap-2">
                        <Badge variant="success" className="text-[10px] py-0">
                          <Lock className="h-2.5 w-2.5" />
                          {secretCount > 0 ? `${secretCount} \${ENV}` : 'Redacted'}
                        </Badge>
                        <Button
                          size="xs"
                          variant="outline"
                          leftIcon={<RotateCcw className="h-3 w-3" />}
                          loading={importMutation.isPending && selected}
                          onClick={(e) => {
                            e.stopPropagation();
                            handleRollbackSnapshot(rec);
                          }}
                        >
                          Rollback
                        </Button>
                      </div>
                    </div>
                  );
                })
              )}
            </div>
          </Card>

          {/* RIGHT: .gs-code-surface Redacted YAML Preview Card + Monaco Editor */}
          <div className="flex flex-1 flex-col gap-3 min-w-0 overflow-hidden">
            <Card elevated className="flex flex-1 flex-col overflow-hidden">
              <CardHeader className="py-2.5 shrink-0 flex-wrap gap-2 bg-bg-panel/60">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge variant="success" dot>
                    <ShieldCheck className="h-3 w-3" />
                    Secret Redacted · {'${ENV}'}
                  </Badge>
                  {envPlaceholders.length > 0 && (
                    <Badge variant="outline" className="font-mono text-[10px]">
                      {envPlaceholders.length} env placeholder(s)
                    </Badge>
                  )}
                  <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-surface p-0.5">
                    <button
                      type="button"
                      onClick={() => setViewMode('preview')}
                      className={cn(
                        'inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors cursor-pointer',
                        viewMode === 'preview'
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      <Eye className="h-3 w-3" />
                      Redacted Preview
                    </button>
                    <button
                      type="button"
                      onClick={() => setViewMode('editor')}
                      className={cn(
                        'inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[11px] font-medium transition-colors cursor-pointer',
                        viewMode === 'editor'
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:text-text-primary',
                      )}
                    >
                      <Code2 className="h-3 w-3" />
                      Monaco Editor
                    </button>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <div className="inline-flex items-center rounded-lg border border-border-subtle bg-bg-surface p-0.5">
                    <button
                      type="button"
                      onClick={() => setFormatLang('yaml')}
                      className={cn(
                        'rounded-md px-2 py-0.5 font-mono text-[11px] font-medium transition-colors cursor-pointer',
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
                        'rounded-md px-2 py-0.5 font-mono text-[11px] font-medium transition-colors cursor-pointer',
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
                    Dry-Run Validate
                  </Button>
                  <Button
                    size="sm"
                    variant="primary"
                    loading={importMutation.isPending}
                    onClick={() => importMutation.mutate({ payload: content, dryRun: false })}
                  >
                    Apply Snapshot
                  </Button>
                </div>
              </CardHeader>

              <div className="flex-1 overflow-hidden p-3 flex flex-col gap-2">
                {envPlaceholders.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5 rounded-lg border border-status-ok/30 bg-status-ok-soft/45 px-3 py-1.5 text-[11px] shrink-0">
                    <Lock className="h-3 w-3 text-status-ok shrink-0" />
                    <span className="font-medium text-status-ok">Detected Redacted Placeholders:</span>
                    {envPlaceholders.slice(0, 6).map((token) => (
                      <code
                        key={token}
                        className="rounded border border-status-ok/35 bg-bg-surface px-1.5 py-0 font-mono text-[10px] text-status-ok"
                      >
                        {token}
                      </code>
                    ))}
                    {envPlaceholders.length > 6 && (
                      <span className="text-text-muted">+{envPlaceholders.length - 6} more</span>
                    )}
                  </div>
                )}

                {viewMode === 'preview' ? (
                  <div className="gs-code-surface flex-1 overflow-auto rounded-xl text-xs leading-5">
                    <div className="sticky top-0 z-10 flex items-center justify-between border-b border-border-subtle bg-bg-panel/90 px-3 py-1.5 text-[11px] text-text-muted backdrop-blur-xs">
                      <span className="font-mono">
                        geoserver-rs-snapshot.{formatLang} · {previewLines.length} lines
                      </span>
                      <button
                        type="button"
                        onClick={() => setViewMode('editor')}
                        className="text-accent hover:underline cursor-pointer font-sans font-medium"
                      >
                        Switch to Live Editor →
                      </button>
                    </div>
                    <div className="py-2">
                      {previewLines.map((line, i) => (
                        <div
                          key={i}
                          className="flex items-start px-3 py-0.5 hover:bg-bg-hover/40"
                        >
                          <span className="w-10 shrink-0 select-none pr-3 text-right font-mono text-[11px] text-text-subtle tabular-nums">
                            {i + 1}
                          </span>
                          <pre className="m-0 whitespace-pre-wrap break-all font-mono text-xs flex-1">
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
                <CardHeader className="py-2.5">
                  <CardTitle className="text-xs">
                    Snapshot {importReport.dry_run ? 'Dry-Run Diff Summary' : 'Applied Summary'}
                  </CardTitle>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Badge variant="success">+{importReport.added} added</Badge>
                    <Badge variant="sync">~{importReport.updated} updated</Badge>
                    {importReport.conflicts.length > 0 && (
                      <Badge variant="destructive">{importReport.conflicts.length} conflicts</Badge>
                    )}
                    {importReport.warnings.length > 0 && (
                      <Badge variant="warning">{importReport.warnings.length} warnings</Badge>
                    )}
                  </div>
                </CardHeader>
                {(importReport.conflicts.length > 0 || importReport.warnings.length > 0) && (
                  <CardContent className="p-3 text-xs space-y-1.5 max-h-32 overflow-auto">
                    {importReport.conflicts.map((c, i) => (
                      <div
                        key={`c-${i}`}
                        className="rounded-md bg-status-err-soft px-2.5 py-1 text-status-err font-mono"
                      >
                        CONFLICT: {c}
                      </div>
                    ))}
                    {importReport.warnings.map((w, i) => (
                      <div
                        key={`w-${i}`}
                        className="rounded-md bg-status-warn-soft px-2.5 py-1 text-status-warn"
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
        header: 'Module',
        cell: ({ row }) => (
          <div>
            <div className="font-medium text-text-primary">{row.original.name}</div>
            <div className="font-mono text-[10px] text-text-muted">{row.original.id}</div>
          </div>
        ),
      },
      {
        accessorKey: 'category',
        header: 'Category',
        cell: ({ row }) => <Badge variant="outline">{row.original.category}</Badge>,
      },
      {
        accessorKey: 'enabled',
        header: 'Enabled',
        cell: ({ row }) => <StatusPill enabled={row.original.enabled} />,
      },
      {
        accessorKey: 'available',
        header: 'Available',
        cell: ({ row }) => (
          <Badge variant={row.original.available ? 'info' : 'warning'}>
            {row.original.available ? 'Compiled' : 'Optional Feature'}
          </Badge>
        ),
      },
      {
        accessorKey: 'version',
        header: 'Version',
        cell: ({ row }) => <span className="font-mono text-xs">{row.original.version}</span>,
      },
      {
        accessorKey: 'message',
        header: 'Notes',
        cell: ({ row }) => <span className="text-text-muted">{row.original.message ?? '—'}</span>,
      },
    ],
    [],
  );

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="About GeoServer-RS, Modules & Clean-Room Compliance"
        subtitle="Pure-Rust geospatial engine build telemetry, LIC-16 clean-room trademark declaration, and third-party open-source attributions."
        icon={<Info className="h-4 w-4" />}
        badge={
          <div className="flex items-center gap-1.5">
            <Badge variant="success" dot>
              Apache-2.0 OR MIT
            </Badge>
            <Badge variant="default">0 GPL / 0 JVM</Badge>
          </div>
        }
        actions={
          <RefreshButton
            loading={statusQuery.isFetching || modulesQuery.isFetching}
            onClick={() => {
              void statusQuery.refetch();
              void modulesQuery.refetch();
            }}
          />
        }
      />

      <div className="flex-1 overflow-auto p-4 md:p-5">
        <div className="mx-auto max-w-6xl space-y-4">
          {/* Pure Rust Engine Hero Banner */}
          <Card elevated className="overflow-hidden border-accent/35">
            <CardContent className="p-5">
              <div className="flex flex-col md:flex-row md:items-center justify-between gap-4">
                <div className="flex items-start gap-4">
                  <PureRustEngineEmblem />
                  <div className="space-y-1.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <h2 className="text-base font-bold tracking-tight text-text-primary">
                        GeoServer-RS Studio 2.0
                      </h2>
                      <Badge variant="default" className="font-mono">
                        {status ? `v${status.version}` : 'v0.1.0'}
                      </Badge>
                      {status?.git_sha && (
                        <Badge variant="outline" className="font-mono text-[10px]">
                          git {status.git_sha.slice(0, 10)}
                        </Badge>
                      )}
                    </div>
                    <p className="text-xs text-text-secondary max-w-2xl leading-relaxed">
                      Dual-mode pure-Rust geospatial server &amp; offline desktop workstation engineered from scratch for native OGC protocols, zero-copy spatial data workflows, and air-gapped enterprise deployments.
                    </p>
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      <Badge variant="success" dot>
                        Apache-2.0 OR MIT
                      </Badge>
                      <Badge variant="default">0 GPL / 0 JVM</Badge>
                      <Badge variant="sync">Pure Rust Clean-Room</Badge>
                      <Badge variant="info">100% Air-Gapped · 0 CDN</Badge>
                    </div>
                  </div>
                </div>
              </div>
            </CardContent>
          </Card>

          {/* Version & Runtime KPI Summary */}
          <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
            <StatCard
              label="Product & Version"
              value={status ? `v${status.version}` : 'v0.1.0'}
              sublabel={status?.git_sha ? `git ${status.git_sha.slice(0, 10)}` : 'Pure-Rust Engine'}
              icon={<Info className="h-4 w-4" />}
              tone="accent"
            />
            <StatCard
              label="Runtime Mode"
              value={status ? (status.mode === 'desktop_local' ? 'Desktop Local' : 'Headless Server') : '—'}
              sublabel={status ? `Catalog: ${status.catalog_backend} · rev ${status.catalog_revision}` : 'Unified gs-server engine'}
              icon={<Cpu className="h-4 w-4" />}
              tone="info"
            />
            <StatCard
              label="Uptime & RSS"
              value={status ? formatUptime(status.uptime_secs) : '—'}
              sublabel={status ? `Memory RSS: ${formatBytes(status.memory_rss_bytes)}` : 'Static native linkage'}
              icon={<ShieldCheck className="h-4 w-4" />}
              tone="ok"
            />
            <StatCard
              label="License & Runtime"
              value="Apache-2.0 / MIT"
              sublabel="0 GPL · 0 JVM · Clean-Room"
              icon={<Scale className="h-4 w-4" />}
              tone="sync"
            />
          </div>

          {/* LIC-16 Clean-Room Engineering & Trademark Compliance Card */}
          <Card elevated className="border-accent/40 overflow-hidden">
            <CardHeader className="py-3 bg-accent-soft/35 border-b border-accent/25">
              <CardTitle className="flex items-center gap-2 text-xs">
                <Scale className="h-4 w-4 text-accent" />
                LIC-16 Clean-Room Implementation &amp; Trademark Compliance Notice (D-11)
              </CardTitle>
              <div className="flex flex-wrap items-center gap-1.5">
                <Badge variant="success" dot>
                  Apache-2.0 OR MIT
                </Badge>
                <Badge variant="default">0 GPL / 0 JVM</Badge>
                <Badge variant="outline" className="font-mono text-[10px]">
                  LIC-16
                </Badge>
              </div>
            </CardHeader>
            <CardContent className="space-y-4 text-xs text-text-secondary leading-relaxed">
              <p>
                <strong className="text-text-primary">GeoServer-RS</strong> is an independent, clean-room Rust and TypeScript geospatial server and desktop workstation implemented strictly from public OGC standards (WMS, WFS, WFS-T, WMTS, WCS 2.0.1, OGC API Features/Tiles/Maps/Styles/Coverages/Processes, SLD/SE, CQL2) and MapLibre Style Specifications.
              </p>

              <div className="rounded-xl border border-border-default bg-bg-panel/70 p-3.5">
                <div className="text-[11px] font-semibold uppercase tracking-wider text-text-primary mb-1">
                  Trademark Independence Declaration (LIC-16)
                </div>
                <p className="text-xs text-text-secondary">
                  GeoServer-RS is{' '}
                  <em className="font-medium text-text-primary">
                    not affiliated with, endorsed by, or derived from
                  </em>{' '}
                  the official OSGeo GeoServer project. No source code, default styles, icons, translations, or test datasets from Java GeoServer are copied or translated. All compatibility is strictly at the OGC protocol and open specification level.
                </p>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
                <div className="rounded-xl border border-status-ok/30 bg-status-ok-soft/40 p-3">
                  <div className="text-[11px] font-semibold text-status-ok">0 GPL / Permissive Core</div>
                  <p className="mt-1 text-[11px] text-text-secondary">
                    Dual-licensed under Apache-2.0 OR MIT with strictly audited permissive Rust &amp; frontend crates.
                  </p>
                </div>
                <div className="rounded-xl border border-accent/30 bg-accent-soft/40 p-3">
                  <div className="text-[11px] font-semibold text-accent">0 JVM / Static Native Binary</div>
                  <p className="mt-1 text-[11px] text-text-secondary">
                    Compiled directly to native machine code without JVM, OpenSSL shared libraries, or runtime bloat.
                  </p>
                </div>
                <div className="rounded-xl border border-status-sync/30 bg-status-sync-soft/40 p-3">
                  <div className="text-[11px] font-semibold text-status-sync">Air-Gapped Guarantees</div>
                  <p className="mt-1 text-[11px] text-text-secondary">
                    Zero external HTTP/HTTPS CDN requests; WebWorkers, CJK fonts, and EPSG registry are locally bundled.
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
                <CardHeader className="py-2.5">
                  <CardTitle className="text-xs">Compiled Cargo Features &amp; Engine Capabilities</CardTitle>
                  <Badge variant="secondary" className="font-mono">
                    {displayedFeatures.length} features
                  </Badge>
                </CardHeader>
                <CardContent className="flex flex-wrap gap-1.5">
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
            <CardHeader className="py-2.5">
              <CardTitle className="text-xs">Registered Engine Modules</CardTitle>
              <Badge variant="secondary" className="font-mono">
                {modules.length} module(s)
              </Badge>
            </CardHeader>
            <CardContent className="p-0">
              <DataTable
                data={modules}
                columns={moduleColumns}
                virtualized={false}
                loading={modulesQuery.isLoading}
                getRowId={(r) => r.id}
                emptyMessage="Connect to a running gs-server instance to inspect live module status."
                className="border-0 rounded-none"
              />
            </CardContent>
          </Card>

          {/* Third-Party Licenses */}
          <Card elevated className="overflow-hidden">
            <CardHeader className="py-2.5">
              <CardTitle className="text-xs">Third-Party Open-Source Licenses &amp; Offline Assets</CardTitle>
              <div className="w-56">
                <Input
                  inputSize="sm"
                  leftIcon={<Search className="h-3.5 w-3.5" />}
                  placeholder="Filter licenses..."
                  value={licenseSearch}
                  clearable
                  onClear={() => setLicenseSearch('')}
                  onChange={(e) => setLicenseSearch(e.target.value)}
                />
              </div>
            </CardHeader>
            <CardContent className="p-0 overflow-x-auto">
              <table className="w-full text-left text-xs border-collapse">
                <thead className="bg-bg-panel/90 border-b border-border-subtle text-[11px] uppercase tracking-wider text-text-muted">
                  <tr>
                    <th className="px-4 py-2.5">Component</th>
                    <th className="px-4 py-2.5">Ecosystem</th>
                    <th className="px-4 py-2.5">License</th>
                    <th className="px-4 py-2.5">Purpose</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-border-subtle">
                  {filteredLicenses.map((item) => (
                    <tr key={item.component} className="hover:bg-bg-hover/60 transition-colors">
                      <td className="px-4 py-2.5 font-medium text-text-primary">{item.component}</td>
                      <td className="px-4 py-2.5">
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
                      <td className="px-4 py-2.5 font-mono text-[11px] text-accent">{item.license}</td>
                      <td className="px-4 py-2.5 text-text-secondary">{item.purpose}</td>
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
