import { useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowRightLeft,
  CheckCircle2,
  Cpu,
  Download,
  FileCode2,
  FolderOpen,
  Info,
  Play,
  Plus,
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
  formatBytes,
  type ColumnDef,
} from '@/components/ui';
import { MonacoCodeEditor } from '@/components/editor';
import {
  AdminPageHeader,
  FieldLabel,
  RefreshButton,
  StatusPill,
  formatUptime,
} from './shared';

/* ========================================================================== */
/* 1. Legacy GeoServer data_dir Migration Wizard (migration)                  */
/* ========================================================================== */

interface PathRemapRow {
  from: string;
  to: string;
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

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Legacy GeoServer data_dir Migration Wizard"
        subtitle="Clean-room parser for legacy XML catalogs, SLD styles, GWC gridsets, security properties, and keystore credentials with dry-run diagnostics (MIG-01..14)."
        icon={<ArrowRightLeft className="h-4 w-4" />}
        badge={<Badge variant={dryRun ? 'info' : 'warning'}>{dryRun ? 'Dry-Run Mode' : 'Live Import Mode'}</Badge>}
      />

      <div className="flex-1 overflow-auto p-4 space-y-4 max-w-5xl">
        <Card>
          <CardHeader className="py-2.5">
            <CardTitle className="text-xs">Source Legacy Data Directory &amp; Options</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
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
                <FieldLabel hint="Optional — decrypts encrypted store passwords in keystore (MIG-04)">
                  Legacy Keystore Master Password
                </FieldLabel>
                <Input
                  type="password"
                  placeholder="Write-only (never logged or persisted)"
                  value={masterPassword}
                  onChange={(e) => setMasterPassword(e.target.value)}
                />
              </div>
            </div>

            {/* Path Remappings (MIG-12) */}
            <div className="space-y-2">
              <div className="flex items-center justify-between">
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
                  <span className="col-span-1 text-center text-text-muted">→</span>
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
                    className="col-span-1 text-status-err"
                    onClick={() => setRemappings(remappings.filter((_, i) => i !== idx))}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </div>
              ))}
            </div>

            <div className="rounded-md border border-border-subtle bg-bg-panel/40 p-3">
              <Switch
                checked={dryRun}
                onCheckedChange={setDryRun}
                label="Dry-Run Analysis Only (Recommended First)"
                description="Parses all XML descriptors, SLD/CSS styles, ACL properties, and GWC config without mutating the target catalog."
              />
            </div>

            <div className="flex items-center justify-between gap-2 text-[11px] text-text-muted">
              <span>
                Note: Legacy `/geoserver/rest/*` endpoints are replaced by GeoServer-RS `/api/v1/*` OpenAPI 3.1 control plane (LIC-18).
              </span>
              <Button
                variant="primary"
                loading={migrationMutation.isPending}
                disabled={!sourceDir.trim()}
                leftIcon={<Play className="h-3.5 w-3.5" />}
                onClick={() => migrationMutation.mutate(dryRun)}
              >
                {dryRun ? 'Run Dry-Run Analysis' : 'Execute Live Migration'}
              </Button>
            </div>
          </CardContent>
        </Card>

        {/* Migration Report Viewer */}
        {report && (
          <Card>
            <CardHeader className="py-2.5">
              <CardTitle className="flex items-center gap-2 text-xs">
                <CheckCircle2 className="h-4 w-4 text-status-ok" />
                Migration Report ({report.dry_run ? 'DRY-RUN PREVIEW' : 'COMMITTED'})
              </CardTitle>
              {report.dry_run && report.errors.length === 0 && (
                <Button
                  size="xs"
                  variant="primary"
                  loading={migrationMutation.isPending}
                  onClick={() => {
                    setDryRun(false);
                    migrationMutation.mutate(false);
                  }}
                >
                  Promote Dry-Run to Live Migration
                </Button>
              )}
            </CardHeader>
            <CardContent className="space-y-4 text-xs">
              <div className="grid grid-cols-2 sm:grid-cols-4 md:grid-cols-6 gap-2">
                {Object.entries(report.migrated_counts).map(([k, count]) => (
                  <div key={k} className="rounded border border-border-subtle bg-bg-panel p-2.5">
                    <div className="text-[10px] uppercase text-text-muted">{k}</div>
                    <div className="mt-0.5 text-lg font-mono font-semibold tabular-nums">{count}</div>
                  </div>
                ))}
              </div>

              {report.warnings.length > 0 && (
                <div className="space-y-1.5">
                  <div className="flex items-center gap-1.5 font-semibold text-status-warn">
                    <AlertTriangle className="h-3.5 w-3.5" />
                    Warnings ({report.warnings.length})
                  </div>
                  <div className="max-h-40 overflow-auto rounded border border-status-warn/30 bg-status-warn/5 divide-y divide-border-subtle">
                    {report.warnings.map((w, i) => (
                      <div key={i} className="px-3 py-1.5">
                        <span className="font-mono font-medium text-text-primary">{w.item}: </span>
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
                  <div className="max-h-40 overflow-auto rounded border border-border-subtle bg-bg-panel/40 divide-y divide-border-subtle">
                    {report.unsupported.map((u, i) => (
                      <div key={i} className="px-3 py-1.5">
                        <span className="font-mono font-medium text-text-primary">{u.item}: </span>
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
                  <div className="max-h-40 overflow-auto rounded border border-status-err/30 bg-status-err/5 divide-y divide-border-subtle">
                    {report.errors.map((e, i) => (
                      <div key={i} className="px-3 py-1.5 text-status-err">
                        <span className="font-mono font-medium">{e.item}: </span>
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
  );
}

/* ========================================================================== */
/* 2. Declarative YAML / JSON Catalog Snapshots (snapshots)                   */
/* ========================================================================== */

export function SnapshotsPage() {
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [workspaceFilter, setWorkspaceFilter] = useState('__all__');
  const [content, setContent] = useState(
    '# Export a declarative catalog snapshot or paste YAML/JSON here.\n# Secrets are exported as ${ENV_VAR} placeholders (PER-13).\n',
  );
  const [formatLang, setFormatLang] = useState<'yaml' | 'json'>('yaml');
  const [importReport, setImportReport] = useState<SnapshotImportReport | null>(null);
  const snapshotFileInputRef = useRef<HTMLInputElement>(null);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const exportMutation = useMutation({
    mutationFn: () =>
      apiClient.snapshots.exportYaml(workspaceFilter === '__all__' ? undefined : workspaceFilter),
    onSuccess: (yaml) => {
      setFormatLang('yaml');
      setContent(yaml);
      setImportReport(null);
      toast.success('Declarative snapshot exported');
    },
  });

  const importMutation = useMutation({
    mutationFn: (dryRun: boolean) => apiClient.snapshots.importYaml(content, dryRun),
    onSuccess: (res) => {
      setImportReport(res);
      toast.success(
        res.dry_run ? 'Snapshot dry-run verified' : 'Snapshot applied to catalog',
        `+${res.added} added, ~${res.updated} updated, ${res.conflicts.length} conflicts`,
      );
      if (!res.dry_run) {
        void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
      }
    },
  });

  const workspaces = workspacesQuery.data?.items ?? [];

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Declarative Catalog Snapshots (YAML / JSON)"
        subtitle="GitOps-ready export and dry-run import of workspaces, stores, layers, styles, services, and ACL rules with ${ENV} secret placeholders (PER-13 / PER-14)."
        icon={<FileCode2 className="h-4 w-4" />}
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
                  setFormatLang(file.name.toLowerCase().endsWith('.json') ? 'json' : 'yaml');
                  setContent(text);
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

      <div className="flex flex-1 flex-col gap-3 overflow-hidden p-4">
        <div className="flex flex-wrap items-center justify-between gap-2 shrink-0">
          <div className="flex items-center gap-2 text-xs">
            <Button
              size="xs"
              variant={formatLang === 'yaml' ? 'primary' : 'outline'}
              onClick={() => setFormatLang('yaml')}
            >
              YAML
            </Button>
            <Button
              size="xs"
              variant={formatLang === 'json' ? 'primary' : 'outline'}
              onClick={() => setFormatLang('json')}
            >
              JSON
            </Button>
            <span className="text-text-muted">
              Secret parameters are never exported in plaintext; substitute <code className="font-mono">${'{ENV}'}</code> placeholders before live apply.
            </span>
          </div>
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="secondary"
              loading={importMutation.isPending}
              onClick={() => importMutation.mutate(true)}
            >
              Dry-Run Validate
            </Button>
            <Button
              size="sm"
              variant="primary"
              loading={importMutation.isPending}
              onClick={() => importMutation.mutate(false)}
            >
              Apply Snapshot
            </Button>
          </div>
        </div>

        <div className="flex-1 overflow-hidden">
          <MonacoCodeEditor
            language={formatLang}
            height="100%"
            value={content}
            onChange={setContent}
          />
        </div>

        {importReport && (
          <Card className="shrink-0">
            <CardHeader className="py-2">
              <CardTitle className="text-xs">
                Snapshot {importReport.dry_run ? 'Dry-Run Diff' : 'Import Summary'}
              </CardTitle>
              <div className="flex items-center gap-1.5">
                <Badge variant="success">+{importReport.added} added</Badge>
                <Badge variant="info">~{importReport.updated} updated</Badge>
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
                  <div key={`c-${i}`} className="text-status-err font-mono">
                    CONFLICT: {c}
                  </div>
                ))}
                {importReport.warnings.map((w, i) => (
                  <div key={`w-${i}`} className="text-status-warn">
                    WARN: {w}
                  </div>
                ))}
              </CardContent>
            )}
          </Card>
        )}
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
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="About GeoServer-RS, Modules & Licenses"
        subtitle="Build version, compiled Rust features, clean-room trademark notice, and third-party open-source attributions."
        icon={<Info className="h-4 w-4" />}
        badge={<Badge variant="default">Apache-2.0 OR MIT</Badge>}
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

      <div className="flex-1 overflow-auto p-4 space-y-4 max-w-6xl">
        {/* Version & Runtime Summary */}
        <div className="grid grid-cols-2 lg:grid-cols-4 gap-3">
          <StatCard
            label="Product & Version"
            value={status ? `v${status.version}` : 'v0.1.0'}
            sublabel={status?.git_sha ? `git ${status.git_sha.slice(0, 10)}` : 'GeoServer-RS Clean-Room'}
            icon={<Info className="h-4 w-4" />}
          />
          <StatCard
            label="Runtime Mode"
            value={status ? (status.mode === 'desktop_local' ? 'Desktop Local' : 'Headless Server') : '—'}
            sublabel={status ? `Catalog: ${status.catalog_backend} · rev ${status.catalog_revision}` : 'Unified gs-server engine'}
            icon={<Cpu className="h-4 w-4" />}
          />
          <StatCard
            label="Uptime & RSS"
            value={status ? formatUptime(status.uptime_secs) : '—'}
            sublabel={status ? `Memory RSS: ${formatBytes(status.memory_rss_bytes)}` : 'Static native linkage'}
            icon={<ShieldCheck className="h-4 w-4" />}
          />
          <StatCard
            label="License"
            value="Apache-2.0 / MIT"
            sublabel="100% Clean-Room & Offline Ready"
            icon={<Scale className="h-4 w-4" />}
          />
        </div>

        {/* Clean-Room Engineering & Trademark Notice (LIC-01 / LIC-02 / LIC-16) */}
        <Card className="border-accent/40">
          <CardHeader className="py-2.5">
            <CardTitle className="flex items-center gap-1.5 text-xs">
              <Scale className="h-3.5 w-3.5 text-accent" />
              Clean-Room Implementation &amp; Trademark Notice (D-11 / LIC-16)
            </CardTitle>
            <Badge variant="success">Dual Licensed: Apache-2.0 OR MIT</Badge>
          </CardHeader>
          <CardContent className="space-y-2 text-xs text-text-secondary leading-relaxed">
            <p>
              <strong className="text-text-primary">GeoServer-RS</strong> is an independent, clean-room Rust and TypeScript geospatial server and desktop workstation implemented strictly from public OGC standards (WMS, WFS, WFS-T, WMTS, WCS 2.0.1, OGC API Features/Tiles/Maps/Styles/Coverages/Processes, SLD/SE, CQL2) and MapLibre Style Specifications.
            </p>
            <p>
              <strong className="text-text-primary">Trademark Notice:</strong> GeoServer-RS is{' '}
              <em>not affiliated with, endorsed by, or derived from</em> the official OSGeo GeoServer project. No source code, default styles, icons, translations, or test datasets from Java GeoServer are copied or translated. All compatibility is strictly at the OGC protocol and open specification level.
            </p>
            <p className="text-[11px] text-text-muted">
              Build artifact guarantees: no external dynamic libraries required (native code statically linked in core builds), zero external HTTP/HTTPS CDN dependencies at runtime, and locally bundled WebWorkers/fonts/EPSG registries for air-gapped networks.
            </p>
          </CardContent>
        </Card>

        {/* Enabled Cargo Features */}
        <Card>
          <CardHeader className="py-2.5">
            <CardTitle className="text-xs">Compiled Cargo Features &amp; Engine Capabilities</CardTitle>
            <Badge variant="secondary">{status?.enabled_features.length ?? 0} features</Badge>
          </CardHeader>
          <CardContent className="flex flex-wrap gap-1.5">
            {(status?.enabled_features && status.enabled_features.length > 0
              ? status.enabled_features
              : ['sqlite', 'wms', 'wfs', 'wmts', 'wcs', 'ogcapi', 'mvt', 'spatial-acl', 'offline-ui']
            ).map((feat) => (
              <Badge key={feat} variant="default" className="font-mono">
                {feat}
              </Badge>
            ))}
          </CardContent>
        </Card>

        {/* Modules Status Table */}
        <Card>
          <CardHeader className="py-2.5">
            <CardTitle className="text-xs">Registered Engine Modules</CardTitle>
            <Badge variant="secondary">{modules.length} module(s)</Badge>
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
        <Card>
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
          <CardContent className="p-0">
            <table className="w-full text-left text-xs border-collapse">
              <thead className="bg-bg-panel border-b border-border-subtle text-[11px] uppercase text-text-muted">
                <tr>
                  <th className="px-3 py-2">Component</th>
                  <th className="px-3 py-2">Ecosystem</th>
                  <th className="px-3 py-2">License</th>
                  <th className="px-3 py-2">Purpose</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-border-subtle">
                {filteredLicenses.map((item) => (
                  <tr key={item.component} className="hover:bg-bg-hover/50">
                    <td className="px-3 py-2 font-medium text-text-primary">{item.component}</td>
                    <td className="px-3 py-2">
                      <Badge variant="outline">{item.ecosystem}</Badge>
                    </td>
                    <td className="px-3 py-2 font-mono text-[11px] text-accent">{item.license}</td>
                    <td className="px-3 py-2 text-text-secondary">{item.purpose}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </CardContent>
        </Card>
      </div>
    </div>
  );
}
