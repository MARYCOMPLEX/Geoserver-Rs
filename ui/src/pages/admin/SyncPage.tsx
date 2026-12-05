import { useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  CloudUpload,
  Database,
  Download,
  GitCompareArrows,
  History,
  Link2,
  Package,
  Plus,
  RefreshCw,
  Server,
  ShieldAlert,
  Upload,
} from 'lucide-react';
import {
  ApiError,
  apiClient,
  queryKeys,
  type SyncApplyRequest,
  type SyncApplyResponse,
  type SyncDiffItem,
  type SyncDiffResponse,
  type SyncHistoryEntry,
} from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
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
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  cn,
  type ColumnDef,
} from '@/components/ui';
import {
  AdminPageHeader,
  FieldLabel,
  RefreshButton,
  buildEntityFingerprint,
  formatTimestamp,
} from './shared';

type ConflictPolicy = SyncApplyRequest['conflict_policy'];
type StoreMappingMode = 'STAGE_UPLOAD' | 'MAP_EXISTING';

interface StoreMappingChoice {
  mode: StoreMappingMode;
  remoteStoreName: string;
  stagingPath: string;
}

function diffActionBadge(action: SyncDiffItem['action']) {
  switch (action) {
    case 'ADD':
      return <Badge variant="success">ADD</Badge>;
    case 'MODIFY':
      return <Badge variant="info">MODIFY</Badge>;
    case 'DELETE':
      return <Badge variant="destructive">DELETE</Badge>;
    case 'CONFLICT':
      return <Badge variant="warning">CONFLICT</Badge>;
    case 'UNCHANGED':
      return <Badge variant="secondary">UNCHANGED</Badge>;
  }
}

export function SyncPage() {
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const remoteProfiles = useInstanceStore((s) => s.remoteProfiles);
  const tokensByInstance = useInstanceStore((s) => s.tokensByInstance);
  const setRemoteModalOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

  const [mainTab, setMainTab] = useState<'wizard' | 'history'>('wizard');
  const [step, setStep] = useState<1 | 2 | 3 | 4>(1);

  // Step 1: Remote Profile & Scope
  const [targetProfileId, setTargetProfileId] = useState<string>(remoteProfiles[0]?.id ?? '');
  const [selectedWorkspaceIds, setSelectedWorkspaceIds] = useState<string[]>([]);

  // Step 2: Diff Tree & Dependency Closure (with R15 base_revision lock)
  const [diffResponse, setDiffResponse] = useState<SyncDiffResponse | null>(null);
  const [checkedKeys, setCheckedKeys] = useState<Set<string>>(() => new Set());
  const [autoIncludedDeps, setAutoIncludedDeps] = useState<Set<string>>(() => new Set());
  const [conflictPolicy, setConflictPolicy] = useState<ConflictPolicy>('ABORT');
  const [hideUnchanged, setHideUnchanged] = useState(true);

  // Step 3: Store Data Mappings (Remote Staging Upload vs Existing PostGIS)
  const [storeMappings, setStoreMappings] = useState<Record<string, StoreMappingChoice>>({});

  // Step 4: Atomic Commit Result / R15 409 Revision Conflict Error
  const [applyResult, setApplyResult] = useState<SyncApplyResponse | null>(null);
  const [revisionConflictError, setRevisionConflictError] = useState<string | null>(null);

  // Offline Bundle state
  const [bundleWorkspaceIds, setBundleWorkspaceIds] = useState<string[]>([]);
  const [bundleImportResult, setBundleImportResult] = useState<SyncApplyResponse | null>(null);
  const bundleFileInputRef = useRef<HTMLInputElement>(null);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const storesQuery = useQuery({
    queryKey: queryKeys.stores(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.stores.list({ page_size: 1000 }),
  });

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.layers.list({ page_size: 1000 }),
  });

  const layerGroupsQuery = useQuery({
    queryKey: queryKeys.layerGroups(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.layerGroups.list({ page_size: 500 }),
  });

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.styles.list({ page_size: 500 }),
  });

  const aclRulesQuery = useQuery({
    queryKey: queryKeys.aclRules(activeInstanceId),
    queryFn: () => apiClient.security.listAclRules(),
    retry: false,
  });

  const historyQuery = useQuery({
    queryKey: queryKeys.syncHistory(activeInstanceId),
    queryFn: () => apiClient.sync.history(),
    retry: false,
  });

  const workspaces = workspacesQuery.data?.items ?? [];
  const stores = storesQuery.data?.items ?? [];
  const layers = layersQuery.data?.items ?? [];
  const layerGroups = layerGroupsQuery.data?.items ?? [];
  const styles = stylesQuery.data?.items ?? [];
  const aclRules = aclRulesQuery.data ?? [];

  const targetProfile = useMemo(
    () => remoteProfiles.find((p) => p.id === targetProfileId) ?? remoteProfiles[0] ?? null,
    [remoteProfiles, targetProfileId],
  );

  const resolveOverrideTarget = async () => {
    if (!targetProfile) throw new Error('Select or add a Remote Server profile first');
    const secret =
      tokensByInstance[targetProfile.id] ??
      (await platform.getRemoteProfileSecret(targetProfile.id));
    return {
      baseUrl: targetProfile.baseUrl,
      token: secret,
      authKind: targetProfile.authKind,
    };
  };

  // Compute dependency closure helper
  const computeSelectionWithClosure = (
    explicitKeys: Set<string>,
    items: SyncDiffItem[],
  ): { allChecked: Set<string>; autoDeps: Set<string> } => {
    const byName = new Map(items.map((it) => [it.qualified_name, it]));
    const allChecked = new Set(explicitKeys);
    const autoDeps = new Set<string>();
    const queue = Array.from(explicitKeys);

    while (queue.length > 0) {
      const current = queue.shift();
      if (!current) continue;
      const item = byName.get(current);
      if (!item) continue;
      for (const dep of item.dependencies) {
        if (!allChecked.has(dep)) {
          allChecked.add(dep);
          autoDeps.add(dep);
          queue.push(dep);
        }
      }
    }

    return { allChecked, autoDeps };
  };

  const diffMutation = useMutation({
    mutationFn: async () => {
      const overrideTarget = await resolveOverrideTarget();
      const wsScope = new Set(selectedWorkspaceIds);
      const inScopeWs = (wsId?: string | null) =>
        wsScope.size === 0 || (wsId ? wsScope.has(wsId) : false);

      const entities: Array<{ entity_type: string; qualified_name: string; fingerprint: string }> = [];

      for (const w of workspaces.filter((x) => inScopeWs(x.id))) {
        entities.push({
          entity_type: 'workspace',
          qualified_name: w.name,
          fingerprint: buildEntityFingerprint({
            name: w.name,
            namespace_uri: w.namespace_uri,
            is_default: w.is_default,
            isolated: w.isolated,
          }),
        });
      }
      for (const s of stores.filter((x) => inScopeWs(x.workspace_id))) {
        entities.push({
          entity_type: 'store',
          qualified_name: `${s.workspace_name ?? s.workspace_id}:${s.name}`,
          fingerprint: buildEntityFingerprint({
            name: s.name,
            kind: s.kind,
            enabled: s.enabled,
            connection_params: s.connection_params,
          }),
        });
      }
      for (const l of layers.filter((x) => inScopeWs(x.workspace_id))) {
        entities.push({
          entity_type: 'layer',
          qualified_name: l.qualified_name,
          fingerprint: buildEntityFingerprint({
            name: l.name,
            declared_srs: l.declared_srs,
            default_style_id: l.default_style_id,
            enabled: l.enabled,
            dimensions: l.dimensions,
          }),
        });
      }
      for (const g of layerGroups.filter((x) => !x.workspace_id || inScopeWs(x.workspace_id))) {
        entities.push({
          entity_type: 'layer_group',
          qualified_name: g.workspace_name ? `${g.workspace_name}:${g.name}` : g.name,
          fingerprint: buildEntityFingerprint({
            name: g.name,
            mode: g.mode,
            items: g.items,
          }),
        });
      }
      for (const st of styles.filter((x) => !x.workspace_id || inScopeWs(x.workspace_id))) {
        entities.push({
          entity_type: 'style',
          qualified_name: st.workspace_name ? `${st.workspace_name}:${st.name}` : st.name,
          fingerprint: buildEntityFingerprint({
            name: st.name,
            source_format: st.source_format,
            raw_content: st.raw_content,
          }),
        });
      }
      for (const r of aclRules) {
        entities.push({
          entity_type: 'acl_rule',
          qualified_name: `acl:${r.priority}:${r.id.slice(0, 8)}`,
          fingerprint: buildEntityFingerprint(r),
        });
      }

      return apiClient.sync.diff(
        {
          workspace_ids: selectedWorkspaceIds.length > 0 ? selectedWorkspaceIds : undefined,
          entities,
        },
        overrideTarget,
      );
    },
    onSuccess: (res) => {
      setDiffResponse(res);
      setApplyResult(null);
      setRevisionConflictError(null);

      // Auto-select all changed items (ADD/MODIFY/CONFLICT) with dependency closure
      const changed = new Set(
        res.items
          .filter((it) => it.action === 'ADD' || it.action === 'MODIFY' || it.action === 'CONFLICT')
          .map((it) => it.qualified_name),
      );
      const { allChecked, autoDeps } = computeSelectionWithClosure(changed, res.items);
      setCheckedKeys(allChecked);
      setAutoIncludedDeps(autoDeps);

      // Pre-populate store mapping defaults
      const initMappings: Record<string, StoreMappingChoice> = {};
      for (const it of res.items) {
        if (it.entity_type === 'store' && it.requires_data_upload) {
          initMappings[it.qualified_name] = {
            mode: 'STAGE_UPLOAD',
            remoteStoreName: '',
            stagingPath: `staging/${it.qualified_name.replace(/[:/\\]/g, '_')}`,
          };
        }
      }
      setStoreMappings(initMappings);
      setStep(2);
      toast.success(
        'Sync diff computed',
        `Remote base_revision: ${res.remote_revision} · ${res.items.length} catalog item(s)`,
      );
    },
  });

  const applyMutation = useMutation({
    mutationFn: async () => {
      if (!diffResponse) throw new Error('Compute diff first');
      const overrideTarget = await resolveOverrideTarget();
      const mappedStores: Record<string, string> = {};
      const stagedUploads: Record<string, string> = {};

      for (const [storeKey, choice] of Object.entries(storeMappings)) {
        if (!checkedKeys.has(storeKey)) continue;
        if (choice.mode === 'MAP_EXISTING' && choice.remoteStoreName.trim()) {
          mappedStores[storeKey] = choice.remoteStoreName.trim();
        } else {
          stagedUploads[storeKey] = choice.stagingPath.trim() || `staging/${storeKey}`;
        }
      }

      return apiClient.sync.apply(
        {
          base_revision: diffResponse.remote_revision,
          selected_items: Array.from(checkedKeys),
          store_mappings: mappedStores,
          staged_uploads: stagedUploads,
          conflict_policy: conflictPolicy,
        },
        overrideTarget,
      );
    },
    onSuccess: (res) => {
      setApplyResult(res);
      setRevisionConflictError(null);
      toast.success(
        'Atomic sync committed',
        `Remote revision advanced to ${res.new_revision} (${res.applied_count} applied, ${res.skipped_count} skipped)`,
      );
      void queryClient.invalidateQueries({ queryKey: queryKeys.syncHistory(activeInstanceId) });
    },
    onError: (err) => {
      if (err instanceof ApiError && err.status === 409) {
        setRevisionConflictError(
          `HTTP 409 Revision Conflict: Remote catalog changed since base_revision=${diffResponse?.remote_revision}. ${err.message}`,
        );
      }
    },
  });

  const exportBundleMutation = useMutation({
    mutationFn: () =>
      apiClient.sync.exportOfflineBundle(
        bundleWorkspaceIds.length > 0 ? bundleWorkspaceIds : undefined,
      ),
    onSuccess: async (blob) => {
      await platform.saveFileDialog({
        defaultFileName: `geoserver-rs-sync-bundle-${Date.now()}.gsbundle.zip`,
        content: blob,
        mimeType: 'application/zip',
      });
      toast.success('Offline air-gap bundle exported');
      void queryClient.invalidateQueries({ queryKey: queryKeys.syncHistory(activeInstanceId) });
    },
  });

  const importBundleMutation = useMutation({
    mutationFn: (file: Blob) => apiClient.sync.importOfflineBundle(file),
    onSuccess: (res) => {
      setBundleImportResult(res);
      toast.success(
        'Offline sync bundle imported',
        `Catalog revision ${res.new_revision} (${res.applied_count} applied)`,
      );
      void queryClient.invalidateQueries({ queryKey: queryKeys.all(activeInstanceId) });
    },
  });

  const diffItems = diffResponse?.items ?? [];
  const conflictItems = useMemo(
    () => diffItems.filter((i) => i.action === 'CONFLICT'),
    [diffItems],
  );
  const visibleDiffItems = useMemo(
    () => (hideUnchanged ? diffItems.filter((i) => i.action !== 'UNCHANGED') : diffItems),
    [diffItems, hideUnchanged],
  );

  const selectedStoresNeedingMapping = useMemo(
    () =>
      diffItems.filter(
        (it) =>
          it.entity_type === 'store' &&
          checkedKeys.has(it.qualified_name) &&
          (it.requires_data_upload || it.action === 'ADD' || it.action === 'MODIFY'),
      ),
    [diffItems, checkedKeys],
  );

  const toggleDiffCheckbox = (item: SyncDiffItem, checked: boolean) => {
    const nextExplicit = new Set(checkedKeys);
    if (checked) {
      nextExplicit.add(item.qualified_name);
    } else {
      // Check if another selected item depends on this one
      const dependents = diffItems.filter(
        (other) =>
          other.qualified_name !== item.qualified_name &&
          nextExplicit.has(other.qualified_name) &&
          other.dependencies.includes(item.qualified_name),
      );
      if (dependents.length > 0) {
        toast.warning(
          'Dependency required',
          `${item.qualified_name} is required by ${dependents.map((d) => d.qualified_name).join(', ')}. Uncheck dependents first.`,
        );
        return;
      }
      nextExplicit.delete(item.qualified_name);
    }
    const { allChecked, autoDeps } = computeSelectionWithClosure(nextExplicit, diffItems);
    setCheckedKeys(allChecked);
    setAutoIncludedDeps(autoDeps);
  };

  const historyColumns = useMemo<ColumnDef<SyncHistoryEntry, unknown>[]>(
    () => [
      {
        accessorKey: 'timestamp',
        header: 'Timestamp',
        cell: ({ row }) => (
          <span className="font-mono text-[11px] text-text-muted">
            {formatTimestamp(row.original.timestamp)}
          </span>
        ),
      },
      {
        accessorKey: 'direction',
        header: 'Direction',
        cell: ({ row }) => <Badge variant="outline">{row.original.direction}</Badge>,
      },
      {
        accessorKey: 'target_instance',
        header: 'Target',
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-primary">{row.original.target_instance}</span>
        ),
      },
      {
        id: 'revisions',
        header: 'Revision',
        enableSorting: false,
        cell: ({ row }) => (
          <span className="font-mono text-xs tabular-nums">
            rev {row.original.base_revision} → {row.original.result_revision ?? '—'}
          </span>
        ),
      },
      {
        accessorKey: 'item_count',
        header: 'Items',
        cell: ({ row }) => <span className="font-mono tabular-nums">{row.original.item_count}</span>,
      },
      {
        accessorKey: 'status',
        header: 'Status',
        cell: ({ row }) => (
          <Badge
            variant={
              row.original.status === 'SUCCEEDED'
                ? 'success'
                : row.original.status === 'CONFLICT'
                  ? 'warning'
                  : 'destructive'
            }
          >
            {row.original.status}
          </Badge>
        ),
      },
      {
        accessorKey: 'actor',
        header: 'Actor',
      },
    ],
    [],
  );

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Local-to-Remote Sync & Publish Wizard"
        subtitle="Compute entity fingerprint diffs, resolve dependency closure, map file stores to remote staging or PostGIS, and commit atomically with base_revision guards (R15)."
        icon={<CloudUpload className="h-4 w-4" />}
        badge={
          diffResponse && (
            <Badge variant="default" className="font-mono">
              Locked base_revision: {diffResponse.remote_revision}
            </Badge>
          )
        }
        actions={
          <Button
            size="sm"
            variant="outline"
            leftIcon={<Plus className="h-3.5 w-3.5" />}
            onClick={() => setRemoteModalOpen(true)}
          >
            Manage Remote Profiles
          </Button>
        }
      />

      <Tabs
        value={mainTab}
        onValueChange={(v) => setMainTab(v as 'wizard' | 'history')}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <TabsList className="shrink-0">
          <TabsTrigger value="wizard">
            <GitCompareArrows className="h-3.5 w-3.5" />
            Sync Publish Wizard
          </TabsTrigger>
          <TabsTrigger value="history">
            <History className="h-3.5 w-3.5" />
            Sync History &amp; Offline Air-Gap Bundles
          </TabsTrigger>
        </TabsList>

        {/* TAB 1: SYNC PUBLISH WIZARD */}
        <TabsContent value="wizard" className="flex-1 flex flex-col overflow-hidden">
          {/* Stepper */}
          <div className="flex flex-wrap items-center gap-2 border-b border-border-subtle bg-bg-panel/60 px-4 py-2 text-xs shrink-0">
            {[
              { s: 1, label: '1. Select Remote Target' },
              { s: 2, label: '2. Diff Tree & Dependencies' },
              { s: 3, label: '3. Store & Data Mapping' },
              { s: 4, label: '4. Atomic Commit' },
            ].map((item) => (
              <button
                key={item.s}
                type="button"
                disabled={item.s > 1 && !diffResponse}
                onClick={() => setStep(item.s as 1 | 2 | 3 | 4)}
                className={cn(
                  'rounded px-2.5 py-1 font-medium transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed',
                  step === item.s
                    ? 'bg-accent-soft text-accent'
                    : step > item.s
                      ? 'text-status-ok hover:bg-bg-hover'
                      : 'text-text-muted',
                )}
              >
                {item.label}
              </button>
            ))}
          </div>

          <div className="flex-1 overflow-auto p-4 space-y-4">
            {/* STEP 1 */}
            {step === 1 && (
              <div className="grid grid-cols-1 lg:grid-cols-2 gap-4 max-w-5xl">
                <Card>
                  <CardHeader className="py-2.5">
                    <CardTitle className="flex items-center gap-1.5 text-xs">
                      <Server className="h-3.5 w-3.5 text-accent" />
                      Target Remote GeoServer-RS Profile
                    </CardTitle>
                    <Button size="xs" variant="outline" onClick={() => setRemoteModalOpen(true)}>
                      + Add Remote Server
                    </Button>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    {remoteProfiles.length === 0 ? (
                      <div className="rounded-md border border-dashed border-border-default p-6 text-center text-xs text-text-muted space-y-2">
                        <p>No remote server profiles saved yet.</p>
                        <Button size="sm" variant="primary" onClick={() => setRemoteModalOpen(true)}>
                          Connect Remote Server
                        </Button>
                      </div>
                    ) : (
                      <div className="space-y-2">
                        {remoteProfiles.map((profile) => {
                          const selected = (targetProfile?.id ?? '') === profile.id;
                          return (
                            <button
                              key={profile.id}
                              type="button"
                              onClick={() => setTargetProfileId(profile.id)}
                              className={cn(
                                'w-full rounded-md border p-3 text-left transition-colors cursor-pointer',
                                selected
                                  ? 'border-accent bg-accent-soft/45'
                                  : 'border-border-subtle bg-bg-surface hover:bg-bg-hover',
                              )}
                            >
                              <div className="flex items-center justify-between gap-2">
                                <span className="text-xs font-semibold text-text-primary">
                                  {profile.name}
                                </span>
                                <Badge variant={profile.environment === 'production' ? 'destructive' : 'outline'}>
                                  {profile.environment ?? 'remote'}
                                </Badge>
                              </div>
                              <div className="mt-1 font-mono text-[11px] text-text-muted truncate">
                                {profile.baseUrl} · auth: {profile.authKind}
                              </div>
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </CardContent>
                </Card>

                <Card>
                  <CardHeader className="py-2.5">
                    <CardTitle className="text-xs">Local Catalog Sync Scope</CardTitle>
                    <Badge variant="secondary">
                      {selectedWorkspaceIds.length === 0
                        ? 'All Workspaces'
                        : `${selectedWorkspaceIds.length} workspace(s)`}
                    </Badge>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    <p className="text-xs text-text-muted">
                      Select specific workspaces to synchronize, or leave unselected to diff your entire local catalog against the remote server.
                    </p>
                    <div className="flex flex-wrap gap-1.5">
                      {workspaces.map((ws) => {
                        const checked = selectedWorkspaceIds.includes(ws.id);
                        return (
                          <button
                            key={ws.id}
                            type="button"
                            onClick={() =>
                              setSelectedWorkspaceIds((prev) =>
                                checked ? prev.filter((id) => id !== ws.id) : [...prev, ws.id],
                              )
                            }
                            className={cn(
                              'rounded-full border px-2.5 py-1 text-xs cursor-pointer transition-colors',
                              checked
                                ? 'border-accent bg-accent-soft text-accent font-semibold'
                                : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                            )}
                          >
                            {ws.name}
                          </button>
                        );
                      })}
                    </div>

                    <div className="pt-2 border-t border-border-subtle text-[11px] text-text-muted flex items-center justify-between">
                      <span>
                        Local catalog: {workspaces.length} ws · {stores.length} stores · {layers.length} layers · {styles.length} styles
                      </span>
                    </div>

                    <Button
                      variant="primary"
                      loading={diffMutation.isPending}
                      disabled={!targetProfile}
                      rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                      onClick={() => diffMutation.mutate()}
                    >
                      Compute Remote Diff Tree
                    </Button>
                  </CardContent>
                </Card>
              </div>
            )}

            {/* STEP 2: DIFF TREE, BASE_REVISION WARNING (R15) & DEPENDENCY CLOSURE */}
            {step === 2 && diffResponse && (
              <div className="space-y-3">
                {/* R15 Base Revision & Conflict Guard Banner */}
                <div
                  className={cn(
                    'rounded-md border p-3.5 text-xs space-y-2',
                    conflictItems.length > 0
                      ? 'border-status-warn/60 bg-status-warn/10'
                      : 'border-accent/40 bg-accent-soft/30',
                  )}
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 font-semibold text-text-primary">
                      {conflictItems.length > 0 ? (
                        <ShieldAlert className="h-4 w-4 text-status-warn" />
                      ) : (
                        <CheckCircle2 className="h-4 w-4 text-accent" />
                      )}
                      <span>
                        Optimistic Concurrency Guard Locked at{' '}
                        <code className="font-mono text-accent">
                          base_revision = {diffResponse.remote_revision}
                        </code>
                      </span>
                      {conflictItems.length > 0 && (
                        <Badge variant="warning">{conflictItems.length} CONFLICT(s) detected</Badge>
                      )}
                    </div>
                    <div className="flex items-center gap-2">
                      <span className="text-[11px] text-text-muted">Conflict Policy:</span>
                      <div className="w-44">
                        <Select
                          size="sm"
                          value={conflictPolicy}
                          onValueChange={(v) => setConflictPolicy(v as ConflictPolicy)}
                          options={[
                            { value: 'ABORT', label: 'ABORT on conflict (Safe)' },
                            { value: 'SKIP', label: 'SKIP conflicting items' },
                            { value: 'OVERWRITE', label: 'OVERWRITE remote' },
                          ]}
                        />
                      </div>
                    </div>
                  </div>
                  <p className="text-[11px] text-text-secondary">
                    If another administrator modifies the remote catalog before your commit, the remote server checks{' '}
                    <code className="font-mono">base_revision</code> atomically and aborts with HTTP 409 rather than silently clobbering remote edits (SYNC-09 / R15).
                  </p>
                </div>

                {/* Controls */}
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2 text-xs">
                    <Badge variant="default">{checkedKeys.size} selected</Badge>
                    {autoIncludedDeps.size > 0 && (
                      <Badge variant="info">
                        <Link2 className="h-3 w-3" />
                        {autoIncludedDeps.size} auto-included dependencies
                      </Badge>
                    )}
                    <Button
                      size="xs"
                      variant="outline"
                      onClick={() => setHideUnchanged((v) => !v)}
                    >
                      {hideUnchanged ? 'Show Unchanged' : 'Hide Unchanged'}
                    </Button>
                  </div>
                  <div className="flex items-center gap-2">
                    <Button size="sm" variant="ghost" leftIcon={<ArrowLeft className="h-3.5 w-3.5" />} onClick={() => setStep(1)}>
                      Back
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={checkedKeys.size === 0}
                      rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                      onClick={() => setStep(3)}
                    >
                      Configure Store Mappings ({selectedStoresNeedingMapping.length})
                    </Button>
                  </div>
                </div>

                {/* Diff Tree Table */}
                <div className="rounded-md border border-border-subtle bg-bg-surface overflow-auto max-h-[420px]">
                  <table className="w-full text-left text-xs border-collapse">
                    <thead className="sticky top-0 bg-bg-panel border-b border-border-default text-[11px] uppercase text-text-muted">
                      <tr>
                        <th className="px-3 py-2 w-10">Sync</th>
                        <th className="px-3 py-2">Type</th>
                        <th className="px-3 py-2">Qualified Name</th>
                        <th className="px-3 py-2">Action</th>
                        <th className="px-3 py-2">Dependencies &amp; Notes</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-border-subtle">
                      {visibleDiffItems.length === 0 ? (
                        <tr>
                          <td colSpan={5} className="p-8 text-center text-text-muted">
                            Local and remote catalogs are completely in sync (0 differences).
                          </td>
                        </tr>
                      ) : (
                        visibleDiffItems.map((it) => {
                          const checked = checkedKeys.has(it.qualified_name);
                          const isAutoDep = autoIncludedDeps.has(it.qualified_name);
                          return (
                            <tr
                              key={`${it.entity_type}:${it.qualified_name}`}
                              className={cn(
                                'hover:bg-bg-hover/60',
                                it.action === 'CONFLICT' && 'bg-status-warn/5',
                              )}
                            >
                              <td className="px-3 py-2">
                                <input
                                  type="checkbox"
                                  checked={checked}
                                  onChange={(e) => toggleDiffCheckbox(it, e.target.checked)}
                                  className="accent-accent cursor-pointer"
                                />
                              </td>
                              <td className="px-3 py-2">
                                <Badge variant="outline" className="font-mono text-[10px]">
                                  {it.entity_type}
                                </Badge>
                              </td>
                              <td className="px-3 py-2 font-mono font-medium text-text-primary">
                                {it.qualified_name}
                                {isAutoDep && (
                                  <Badge variant="info" className="ml-1.5 text-[9px] py-0">
                                    Required Dependency
                                  </Badge>
                                )}
                                {it.requires_data_upload && (
                                  <Badge variant="warning" className="ml-1.5 text-[9px] py-0">
                                    Data Upload Needed
                                  </Badge>
                                )}
                              </td>
                              <td className="px-3 py-2">{diffActionBadge(it.action)}</td>
                              <td className="px-3 py-2 text-[11px] text-text-muted">
                                {it.summary && <div className="text-text-secondary">{it.summary}</div>}
                                {it.dependencies.length > 0 && (
                                  <div className="font-mono">deps: {it.dependencies.join(', ')}</div>
                                )}
                              </td>
                            </tr>
                          );
                        })
                      )}
                    </tbody>
                  </table>
                </div>
              </div>
            )}

            {/* STEP 3: STORE & DATA MAPPING */}
            {step === 3 && diffResponse && (
              <div className="space-y-4 max-w-4xl">
                <Card>
                  <CardHeader className="py-2.5">
                    <CardTitle className="flex items-center gap-1.5 text-xs">
                      <Database className="h-3.5 w-3.5 text-accent" />
                      Local File Store Mapping (Remote Staging Upload vs. Existing PostGIS)
                    </CardTitle>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    {selectedStoresNeedingMapping.length === 0 ? (
                      <div className="text-xs text-text-muted py-4">
                        No selected stores require file upload or connection remapping. Proceed directly to Atomic Commit.
                      </div>
                    ) : (
                      selectedStoresNeedingMapping.map((stItem) => {
                        const choice = storeMappings[stItem.qualified_name] ?? {
                          mode: 'STAGE_UPLOAD' as StoreMappingMode,
                          remoteStoreName: '',
                          stagingPath: `staging/${stItem.qualified_name.replace(/[:/\\]/g, '_')}`,
                        };
                        return (
                          <div
                            key={stItem.qualified_name}
                            className="rounded-md border border-border-subtle bg-bg-panel/40 p-3 space-y-2.5"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <span className="font-mono text-xs font-semibold text-text-primary">
                                {stItem.qualified_name}
                              </span>
                              {stItem.requires_data_upload && (
                                <Badge variant="warning">Local File Dataset</Badge>
                              )}
                            </div>

                            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
                              <div>
                                <FieldLabel>Mapping Strategy</FieldLabel>
                                <Select
                                  size="sm"
                                  value={choice.mode}
                                  onValueChange={(v) =>
                                    setStoreMappings((prev) => ({
                                      ...prev,
                                      [stItem.qualified_name]: {
                                        ...choice,
                                        mode: v as StoreMappingMode,
                                      },
                                    }))
                                  }
                                  options={[
                                    { value: 'STAGE_UPLOAD', label: 'Upload File to Remote Staging Area (SYNC-06)' },
                                    { value: 'MAP_EXISTING', label: 'Map to Existing Remote Store / PostGIS (SYNC-07)' },
                                  ]}
                                />
                              </div>

                              {choice.mode === 'STAGE_UPLOAD' ? (
                                <div>
                                  <FieldLabel>Remote Staging Target Path</FieldLabel>
                                  <Input
                                    inputSize="sm"
                                    className="font-mono"
                                    value={choice.stagingPath}
                                    onChange={(e) =>
                                      setStoreMappings((prev) => ({
                                        ...prev,
                                        [stItem.qualified_name]: {
                                          ...choice,
                                          stagingPath: e.target.value,
                                        },
                                      }))
                                    }
                                  />
                                </div>
                              ) : (
                                <div>
                                  <FieldLabel required>Target Remote Store (e.g. prod:postgis_main)</FieldLabel>
                                  <Input
                                    inputSize="sm"
                                    className="font-mono"
                                    placeholder="workspace:postgis_store"
                                    value={choice.remoteStoreName}
                                    onChange={(e) =>
                                      setStoreMappings((prev) => ({
                                        ...prev,
                                        [stItem.qualified_name]: {
                                          ...choice,
                                          remoteStoreName: e.target.value,
                                        },
                                      }))
                                    }
                                  />
                                </div>
                              )}
                            </div>
                          </div>
                        );
                      })
                    )}

                    <div className="flex items-center justify-between pt-2">
                      <Button size="sm" variant="ghost" leftIcon={<ArrowLeft className="h-3.5 w-3.5" />} onClick={() => setStep(2)}>
                        Back to Diff Tree
                      </Button>
                      <Button size="sm" variant="primary" rightIcon={<ArrowRight className="h-3.5 w-3.5" />} onClick={() => setStep(4)}>
                        Review Atomic Commit
                      </Button>
                    </div>
                  </CardContent>
                </Card>
              </div>
            )}

            {/* STEP 4: ATOMIC COMMIT */}
            {step === 4 && diffResponse && (
              <div className="space-y-4 max-w-4xl">
                <Card>
                  <CardHeader className="py-2.5">
                    <CardTitle className="text-xs">Atomic Sync Commit Plan</CardTitle>
                    <Badge variant="default" className="font-mono">
                      base_revision: {diffResponse.remote_revision}
                    </Badge>
                  </CardHeader>
                  <CardContent className="space-y-3 text-xs">
                    <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
                      <div className="rounded bg-bg-panel p-2.5">
                        <div className="text-[11px] text-text-muted">Remote Target</div>
                        <div className="font-semibold truncate">{targetProfile?.name}</div>
                      </div>
                      <div className="rounded bg-bg-panel p-2.5">
                        <div className="text-[11px] text-text-muted">Selected Entities</div>
                        <div className="font-mono font-semibold">{checkedKeys.size}</div>
                      </div>
                      <div className="rounded bg-bg-panel p-2.5">
                        <div className="text-[11px] text-text-muted">Base Revision</div>
                        <div className="font-mono font-semibold">{diffResponse.remote_revision}</div>
                      </div>
                      <div className="rounded bg-bg-panel p-2.5">
                        <div className="text-[11px] text-text-muted">Conflict Policy</div>
                        <Badge variant={conflictPolicy === 'OVERWRITE' ? 'warning' : 'outline'}>
                          {conflictPolicy}
                        </Badge>
                      </div>
                    </div>

                    {revisionConflictError && (
                      <div className="rounded-md border border-status-err/50 bg-status-err/10 p-3 space-y-2 text-status-err">
                        <div className="flex items-center gap-2 font-semibold">
                          <AlertTriangle className="h-4 w-4" />
                          Optimistic Concurrency Conflict (R15 base_revision mismatch)
                        </div>
                        <p className="text-xs">{revisionConflictError}</p>
                        <Button
                          size="xs"
                          variant="secondary"
                          leftIcon={<RefreshCw className="h-3 w-3" />}
                          loading={diffMutation.isPending}
                          onClick={() => diffMutation.mutate()}
                        >
                          Re-compute Diff Against Latest Remote Revision
                        </Button>
                      </div>
                    )}

                    {applyResult && (
                      <div className="rounded-md border border-status-ok/40 bg-status-ok/10 p-3 space-y-1.5">
                        <div className="flex items-center gap-2 font-semibold text-status-ok">
                          <CheckCircle2 className="h-4 w-4" />
                          Commit Succeeded — Remote Revision {applyResult.new_revision}
                        </div>
                        <div className="text-text-secondary">
                          Applied {applyResult.applied_count} item(s), skipped {applyResult.skipped_count} item(s).
                        </div>
                        {applyResult.warnings.map((w, idx) => (
                          <div key={idx} className="text-[11px] text-status-warn">
                            • {w}
                          </div>
                        ))}
                      </div>
                    )}

                    <div className="flex items-center justify-between pt-2">
                      <Button size="sm" variant="ghost" leftIcon={<ArrowLeft className="h-3.5 w-3.5" />} onClick={() => setStep(3)}>
                        Back
                      </Button>
                      <Button
                        variant="primary"
                        loading={applyMutation.isPending}
                        leftIcon={<CloudUpload className="h-4 w-4" />}
                        onClick={() => applyMutation.mutate()}
                      >
                        Execute Atomic Sync Commit
                      </Button>
                    </div>
                  </CardContent>
                </Card>
              </div>
            )}
          </div>
        </TabsContent>

        {/* TAB 2: SYNC HISTORY & OFFLINE AIR-GAP BUNDLE */}
        <TabsContent value="history" className="flex-1 flex flex-col overflow-hidden p-4 gap-4">
          <Card className="shrink-0">
            <CardHeader className="py-2.5">
              <CardTitle className="flex items-center gap-1.5 text-xs">
                <Package className="h-3.5 w-3.5 text-accent" />
                Offline Air-Gap Sync Bundle Export / Import (SYNC-13)
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-wrap items-center justify-between gap-3 text-xs">
              <div className="space-y-1.5 flex-1 min-w-[260px]">
                <p className="text-text-muted">
                  Export signed catalog + style + spatial dataset packages for air-gapped physical transfer between disconnected networks.
                </p>
                <div className="flex flex-wrap gap-1">
                  {workspaces.map((ws) => {
                    const active = bundleWorkspaceIds.includes(ws.id);
                    return (
                      <button
                        key={ws.id}
                        type="button"
                        onClick={() =>
                          setBundleWorkspaceIds((prev) =>
                            active ? prev.filter((id) => id !== ws.id) : [...prev, ws.id],
                          )
                        }
                        className={cn(
                          'rounded-full border px-2 py-0.5 text-[11px] cursor-pointer',
                          active
                            ? 'border-accent bg-accent-soft text-accent'
                            : 'border-border-default text-text-secondary',
                        )}
                      >
                        {ws.name}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="secondary"
                  loading={exportBundleMutation.isPending}
                  leftIcon={<Download className="h-3.5 w-3.5" />}
                  onClick={() => exportBundleMutation.mutate()}
                >
                  Export Offline Bundle
                </Button>
                <input
                  ref={bundleFileInputRef}
                  type="file"
                  accept=".zip,.gsbundle"
                  className="hidden"
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    if (file) {
                      importBundleMutation.mutate(file);
                    }
                    e.target.value = '';
                  }}
                />
                <Button
                  size="sm"
                  variant="primary"
                  loading={importBundleMutation.isPending}
                  leftIcon={<Upload className="h-3.5 w-3.5" />}
                  onClick={() => bundleFileInputRef.current?.click()}
                >
                  Import Bundle
                </Button>
              </div>
            </CardContent>
            {bundleImportResult && (
              <div className="border-t border-border-subtle px-4 py-2 text-xs text-status-ok">
                Imported bundle successfully → revision {bundleImportResult.new_revision} ({bundleImportResult.applied_count} entities applied).
              </div>
            )}
          </Card>

          <div className="flex items-center justify-between shrink-0">
            <span className="text-xs font-semibold text-text-secondary">Synchronization History</span>
            <RefreshButton
              loading={historyQuery.isFetching}
              onClick={() => void historyQuery.refetch()}
            />
          </div>

          <div className="flex-1 overflow-hidden">
            <DataTable
              data={historyQuery.data ?? []}
              columns={historyColumns}
              loading={historyQuery.isLoading}
              getRowId={(r) => r.id}
              emptyMessage="No synchronization operations recorded yet."
            />
          </div>
        </TabsContent>
      </Tabs>
    </div>
  );
}
