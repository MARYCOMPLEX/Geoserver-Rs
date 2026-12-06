import { useEffect, useMemo, useRef, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  Check,
  CheckCircle2,
  CloudUpload,
  Database,
  Download,
  FileCode2,
  Folder,
  GitCompareArrows,
  GitMerge,
  History,
  Layers,
  Link2,
  Lock,
  Package,
  Palette,
  Plus,
  RefreshCw,
  Search,
  Server,
  ShieldAlert,
  ShieldCheck,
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
type ActionFilter = 'ALL' | SyncDiffItem['action'];

interface StoreMappingChoice {
  mode: StoreMappingMode;
  remoteStoreName: string;
  stagingPath: string;
}

interface UnifiedDiffLine {
  kind: 'meta' | 'hunk' | 'add' | 'del' | 'conflict' | 'ctx';
  prefix: string;
  oldLine?: number;
  newLine?: number;
  text: string;
}

const ENTITY_GROUP_ORDER: SyncDiffItem['entity_type'][] = [
  'workspace',
  'store',
  'layer',
  'layer_group',
  'style',
  'acl_rule',
];

const ENTITY_GROUP_LABELS: Record<SyncDiffItem['entity_type'], string> = {
  workspace: 'Workspaces',
  store: 'Data Stores',
  layer: 'Layers',
  layer_group: 'Layer Groups',
  style: 'Styles',
  acl_rule: 'Spatial ACL Rules',
};

function entityTypeIcon(type: SyncDiffItem['entity_type']) {
  switch (type) {
    case 'workspace':
      return <Folder className="h-3.5 w-3.5 text-accent" />;
    case 'store':
      return <Database className="h-3.5 w-3.5 text-status-info" />;
    case 'layer':
      return <Layers className="h-3.5 w-3.5 text-status-ok" />;
    case 'layer_group':
      return <Package className="h-3.5 w-3.5 text-status-sync" />;
    case 'style':
      return <Palette className="h-3.5 w-3.5 text-status-warn" />;
    case 'acl_rule':
      return <ShieldCheck className="h-3.5 w-3.5 text-status-err" />;
  }
}

function diffActionBadge(action: SyncDiffItem['action']) {
  switch (action) {
    case 'ADD':
      return <Badge variant="success">+ ADD</Badge>;
    case 'MODIFY':
      return <Badge variant="sync">~ MODIFY</Badge>;
    case 'DELETE':
      return <Badge variant="destructive">- DELETE</Badge>;
    case 'CONFLICT':
      return <Badge variant="warning">! CONFLICT</Badge>;
    case 'UNCHANGED':
      return <Badge variant="secondary">= UNCHANGED</Badge>;
  }
}

function diffGlyphStyle(action: SyncDiffItem['action']): { symbol: string; className: string } {
  switch (action) {
    case 'ADD':
      return {
        symbol: '+',
        className: 'bg-status-ok-soft text-status-ok border-status-ok/45',
      };
    case 'MODIFY':
      return {
        symbol: '~',
        className: 'bg-status-sync-soft text-status-sync border-status-sync/45',
      };
    case 'CONFLICT':
      return {
        symbol: '!',
        className: 'bg-status-warn-soft text-status-warn border-status-warn/45',
      };
    case 'DELETE':
      return {
        symbol: '-',
        className: 'bg-status-err-soft text-status-err border-status-err/45',
      };
    case 'UNCHANGED':
      return {
        symbol: '=',
        className: 'bg-bg-panel text-text-muted border-border-subtle',
      };
  }
}

function buildUnifiedDiffLines(
  item: SyncDiffItem,
  localPayload: Record<string, unknown> | null,
  remoteRevision: number,
): { lines: UnifiedDiffLine[]; additions: number; deletions: number } {
  const payloadLines = localPayload
    ? JSON.stringify(localPayload, null, 2).split('\n').slice(0, 36)
    : [`entity_type: "${item.entity_type}"`, `qualified_name: "${item.qualified_name}"`];

  const lines: UnifiedDiffLine[] = [
    {
      kind: 'meta',
      prefix: ' ',
      text: `--- a/${item.entity_type}/${item.qualified_name}  (remote base_revision #${remoteRevision})`,
    },
    {
      kind: 'meta',
      prefix: ' ',
      text: `+++ b/${item.entity_type}/${item.qualified_name}  (local workspace catalog)`,
    },
  ];

  let additions = 0;
  let deletions = 0;
  let oldNo = 1;
  let newNo = 1;

  if (item.action === 'ADD') {
    lines.push({
      kind: 'hunk',
      prefix: ' ',
      text: `@@ -0,0 +1,${payloadLines.length + 2} @@ NEW ${item.entity_type.toUpperCase()}`,
    });
    if (item.local_fingerprint) {
      lines.push({
        kind: 'add',
        prefix: '+',
        newLine: newNo++,
        text: `fingerprint: "${item.local_fingerprint}"`,
      });
      additions += 1;
    }
    if (item.dependencies.length > 0) {
      lines.push({
        kind: 'add',
        prefix: '+',
        newLine: newNo++,
        text: `dependencies: [${item.dependencies.map((d) => `"${d}"`).join(', ')}]`,
      });
      additions += 1;
    }
    for (const pl of payloadLines) {
      lines.push({ kind: 'add', prefix: '+', newLine: newNo++, text: pl });
      additions += 1;
    }
  } else if (item.action === 'DELETE') {
    lines.push({
      kind: 'hunk',
      prefix: ' ',
      text: `@@ -1,4 +0,0 @@ DELETE ${item.entity_type.toUpperCase()}`,
    });
    lines.push({
      kind: 'del',
      prefix: '-',
      oldLine: oldNo++,
      text: `entity_type: "${item.entity_type}"`,
    });
    lines.push({
      kind: 'del',
      prefix: '-',
      oldLine: oldNo++,
      text: `qualified_name: "${item.qualified_name}"`,
    });
    deletions += 2;
    if (item.remote_fingerprint) {
      lines.push({
        kind: 'del',
        prefix: '-',
        oldLine: oldNo++,
        text: `remote_fingerprint: "${item.remote_fingerprint}"`,
      });
      deletions += 1;
    }
    if (item.summary) {
      lines.push({ kind: 'del', prefix: '-', oldLine: oldNo++, text: `note: "${item.summary}"` });
      deletions += 1;
    }
  } else if (item.action === 'CONFLICT') {
    lines.push({
      kind: 'hunk',
      prefix: ' ',
      text: `@@ -1,4 +1,${payloadLines.length + 3} @@ R15 3-WAY CONFLICT (base_revision=${remoteRevision})`,
    });
    lines.push({
      kind: 'conflict',
      prefix: '!',
      text: `<<<<<<< REMOTE (rev #${remoteRevision} · modified concurrently)`,
    });
    lines.push({
      kind: 'del',
      prefix: '-',
      oldLine: oldNo++,
      text: `remote_fingerprint: "${item.remote_fingerprint ?? 'unknown'}"`,
    });
    deletions += 1;
    if (item.summary) {
      lines.push({
        kind: 'del',
        prefix: '-',
        oldLine: oldNo++,
        text: `remote_change: "${item.summary}"`,
      });
      deletions += 1;
    }
    lines.push({ kind: 'conflict', prefix: '!', text: '=======' });
    lines.push({
      kind: 'add',
      prefix: '+',
      newLine: newNo++,
      text: `local_fingerprint: "${item.local_fingerprint ?? 'pending'}"`,
    });
    additions += 1;
    for (const pl of payloadLines.slice(0, 14)) {
      lines.push({ kind: 'add', prefix: '+', newLine: newNo++, text: pl });
      additions += 1;
    }
    lines.push({ kind: 'conflict', prefix: '!', text: '>>>>>>> LOCAL (staged changes)' });
  } else if (item.action === 'MODIFY') {
    lines.push({
      kind: 'hunk',
      prefix: ' ',
      text: `@@ -1,3 +1,${payloadLines.length + 2} @@ MODIFIED ${item.entity_type.toUpperCase()}`,
    });
    lines.push({
      kind: 'ctx',
      prefix: ' ',
      oldLine: oldNo++,
      newLine: newNo++,
      text: `qualified_name: "${item.qualified_name}"`,
    });
    lines.push({
      kind: 'del',
      prefix: '-',
      oldLine: oldNo++,
      text: `fingerprint: "${item.remote_fingerprint ?? 'remote-prev'}"`,
    });
    deletions += 1;
    lines.push({
      kind: 'add',
      prefix: '+',
      newLine: newNo++,
      text: `fingerprint: "${item.local_fingerprint ?? 'local-next'}"`,
    });
    additions += 1;
    if (item.summary) {
      lines.push({
        kind: 'add',
        prefix: '+',
        newLine: newNo++,
        text: `diff_summary: "${item.summary}"`,
      });
      additions += 1;
    }
    for (const pl of payloadLines.slice(0, 18)) {
      lines.push({ kind: 'add', prefix: '+', newLine: newNo++, text: pl });
      additions += 1;
    }
  } else {
    lines.push({
      kind: 'hunk',
      prefix: ' ',
      text: `@@ -1,${payloadLines.length + 1} +1,${payloadLines.length + 1} @@ UNCHANGED (hash verified)`,
    });
    if (item.local_fingerprint) {
      lines.push({
        kind: 'ctx',
        prefix: ' ',
        oldLine: oldNo++,
        newLine: newNo++,
        text: `fingerprint: "${item.local_fingerprint}"`,
      });
    }
    for (const pl of payloadLines.slice(0, 18)) {
      lines.push({ kind: 'ctx', prefix: ' ', oldLine: oldNo++, newLine: newNo++, text: pl });
    }
  }

  return { lines, additions, deletions };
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
  const [actionFilter, setActionFilter] = useState<ActionFilter>('ALL');
  const [diffSearch, setDiffSearch] = useState('');
  const [selectedDiffKey, setSelectedDiffKey] = useState<string | null>(null);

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

  // Index local catalog entities for accurate unified diff inspection
  const localEntityIndex = useMemo(() => {
    const map = new Map<string, Record<string, unknown>>();
    for (const w of workspaces) {
      map.set(`workspace:${w.name}`, {
        name: w.name,
        namespace_uri: w.namespace_uri,
        is_default: w.is_default,
        isolated: w.isolated,
        description: w.description ?? null,
      });
    }
    for (const s of stores) {
      const qn = `${s.workspace_name ?? s.workspace_id}:${s.name}`;
      map.set(`store:${qn}`, {
        name: s.name,
        workspace: s.workspace_name ?? s.workspace_id,
        kind: s.kind,
        category: s.category,
        enabled: s.enabled,
        connection_params: s.connection_params,
      });
    }
    for (const l of layers) {
      map.set(`layer:${l.qualified_name}`, {
        qualified_name: l.qualified_name,
        kind: l.kind,
        declared_srs: l.declared_srs,
        projection_policy: l.projection_policy,
        default_style: l.default_style_name ?? l.default_style_id ?? null,
        enabled: l.enabled,
        advertised: l.advertised,
        tile_cache_enabled: l.tile_cache_enabled,
      });
    }
    for (const g of layerGroups) {
      const qn = g.workspace_name ? `${g.workspace_name}:${g.name}` : g.name;
      map.set(`layer_group:${qn}`, {
        name: g.name,
        mode: g.mode,
        enabled: g.enabled,
        items: g.items.map((it) => it.target_name ?? it.target_id),
      });
    }
    for (const st of styles) {
      const qn = st.workspace_name ? `${st.workspace_name}:${st.name}` : st.name;
      map.set(`style:${qn}`, {
        name: st.name,
        source_format: st.source_format,
        version: st.version,
        content_bytes: st.raw_content.length,
      });
    }
    for (const r of aclRules) {
      const qn = `acl:${r.priority}:${r.id.slice(0, 8)}`;
      map.set(`acl_rule:${qn}`, {
        priority: r.priority,
        enabled: r.enabled,
        access_mode: r.access_mode,
        catalog_mode: r.catalog_mode,
        role_match: r.role_match ?? '*',
        layer_match: r.layer_match ?? '*',
        cql2_filter: r.cql2_filter ?? null,
      });
    }
    return map;
  }, [workspaces, stores, layers, layerGroups, styles, aclRules]);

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

      // Focus first conflict or changed entity in the diff preview inspector
      const initialFocus =
        res.items.find((it) => it.action === 'CONFLICT') ??
        res.items.find((it) => it.action !== 'UNCHANGED') ??
        res.items[0];
      setSelectedDiffKey(initialFocus ? `${initialFocus.entity_type}:${initialFocus.qualified_name}` : null);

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

  const diffCounts = useMemo(() => {
    const counts = { ADD: 0, MODIFY: 0, CONFLICT: 0, DELETE: 0, UNCHANGED: 0 };
    for (const it of diffItems) {
      counts[it.action] += 1;
    }
    return counts;
  }, [diffItems]);

  const conflictItems = useMemo(
    () => diffItems.filter((i) => i.action === 'CONFLICT'),
    [diffItems],
  );

  const visibleDiffItems = useMemo(() => {
    const q = diffSearch.trim().toLowerCase();
    return diffItems.filter((it) => {
      if (hideUnchanged && it.action === 'UNCHANGED' && actionFilter === 'ALL') return false;
      if (actionFilter !== 'ALL' && it.action !== actionFilter) return false;
      if (
        q &&
        !it.qualified_name.toLowerCase().includes(q) &&
        !it.entity_type.toLowerCase().includes(q) &&
        !(it.summary ?? '').toLowerCase().includes(q)
      ) {
        return false;
      }
      return true;
    });
  }, [diffItems, hideUnchanged, actionFilter, diffSearch]);

  const groupedVisibleDiffs = useMemo(() => {
    const groups: Array<{ type: SyncDiffItem['entity_type']; items: SyncDiffItem[] }> = [];
    for (const type of ENTITY_GROUP_ORDER) {
      const items = visibleDiffItems.filter((it) => it.entity_type === type);
      if (items.length > 0) {
        groups.push({ type, items });
      }
    }
    return groups;
  }, [visibleDiffItems]);

  // Keep selected diff item valid whenever filters or diffResponse change
  useEffect(() => {
    if (visibleDiffItems.length === 0) return;
    const stillVisible = visibleDiffItems.some(
      (it) => `${it.entity_type}:${it.qualified_name}` === selectedDiffKey,
    );
    if (!stillVisible) {
      const first = visibleDiffItems[0];
      if (first) setSelectedDiffKey(`${first.entity_type}:${first.qualified_name}`);
    }
  }, [visibleDiffItems, selectedDiffKey]);

  const selectedDiffItem = useMemo(() => {
    if (!diffResponse) return null;
    return (
      diffItems.find((it) => `${it.entity_type}:${it.qualified_name}` === selectedDiffKey) ??
      visibleDiffItems[0] ??
      diffItems[0] ??
      null
    );
  }, [diffResponse, diffItems, visibleDiffItems, selectedDiffKey]);

  const downstreamDependents = useMemo(() => {
    if (!selectedDiffItem) return [];
    return diffItems.filter(
      (other) =>
        other.qualified_name !== selectedDiffItem.qualified_name &&
        other.dependencies.includes(selectedDiffItem.qualified_name),
    );
  }, [diffItems, selectedDiffItem]);

  const unifiedDiff = useMemo(() => {
    if (!selectedDiffItem || !diffResponse) return null;
    const key = `${selectedDiffItem.entity_type}:${selectedDiffItem.qualified_name}`;
    const localPayload = localEntityIndex.get(key) ?? null;
    return buildUnifiedDiffLines(selectedDiffItem, localPayload, diffResponse.remote_revision);
  }, [selectedDiffItem, diffResponse, localEntityIndex]);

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

  const handleThreeWayMergeRefresh = () => {
    if (conflictPolicy === 'ABORT') {
      setConflictPolicy('SKIP');
    }
    diffMutation.mutate();
  };

  const hasR15ConflictAlert = Boolean(revisionConflictError) || conflictItems.length > 0;

  const historyColumns = useMemo<ColumnDef<SyncHistoryEntry, unknown>[]>(
    () => [
      {
        accessorKey: 'timestamp',
        header: '同步时间',
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-muted">
            {formatTimestamp(row.original.timestamp)}
          </span>
        ),
      },
      {
        accessorKey: 'direction',
        header: '方向',
        cell: ({ row }) => <Badge variant="outline">{row.original.direction}</Badge>,
      },
      {
        accessorKey: 'target_instance',
        header: '目标节点',
        cell: ({ row }) => (
          <span className="font-mono text-sm text-text-primary">{row.original.target_instance}</span>
        ),
      },
      {
        id: 'revisions',
        header: '版本演进',
        enableSorting: false,
        cell: ({ row }) => (
          <span className="font-mono text-xs tabular-nums">
            rev {row.original.base_revision} → {row.original.result_revision ?? '—'}
          </span>
        ),
      },
      {
        accessorKey: 'item_count',
        header: '同步实体数',
        cell: ({ row }) => <span className="font-mono tabular-nums">{row.original.item_count}</span>,
      },
      {
        accessorKey: 'status',
        header: '状态',
        cell: ({ row }) => (
          <Badge
            variant={
              row.original.status === 'SUCCEEDED'
                ? 'success'
                : row.original.status === 'CONFLICT'
                  ? 'warning'
                  : 'destructive'
            }
            dot
          >
            {row.original.status}
          </Badge>
        ),
      },
      {
        accessorKey: 'actor',
        header: '操作者',
      },
    ],
    [],
  );

  const renderR15ConflictBanner = () => {
    if (!diffResponse) return null;

    if (hasR15ConflictAlert) {
      return (
        <div className="rounded-xl border border-status-warn/60 bg-status-warn-soft p-5 space-y-3 shadow-xs">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div className="flex items-start gap-3.5 min-w-0 flex-1">
              <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-status-warn/45 bg-status-warn/15 text-status-warn">
                <ShieldAlert className="h-5 w-5" />
              </div>
              <div className="space-y-1.5 min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-sm font-bold tracking-tight text-status-warn">
                    HTTP 409 冲突保护 · R15 乐观锁拦截
                  </span>
                  <Badge variant="warning" dot className="font-mono">
                    base_revision = {diffResponse.remote_revision}
                  </Badge>
                  {conflictItems.length > 0 && (
                    <Badge variant="warning">{conflictItems.length} 项实体冲突</Badge>
                  )}
                  {revisionConflictError && (
                    <Badge variant="destructive">HTTP 409 CAS 中止</Badge>
                  )}
                </div>
                <p className="text-sm text-text-primary leading-relaxed">
                  {revisionConflictError ??
                    '检测到远程目录在基准版本之后发生了并发修改。R15 乐观锁已自动保护远程配置，避免静默覆盖。'}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2.5 shrink-0">
              <Button
                size="md"
                variant="warning"
                loading={diffMutation.isPending}
                leftIcon={<GitMerge className="h-4 w-4" />}
                onClick={handleThreeWayMergeRefresh}
              >
                三向合并并重算差异
              </Button>
              <div className="w-48">
                <Select
                  value={conflictPolicy}
                  onValueChange={(v) => setConflictPolicy(v as ConflictPolicy)}
                  options={[
                    { value: 'ABORT', label: '遇冲突中止 (安全)' },
                    { value: 'SKIP', label: '跳过冲突项' },
                    { value: 'OVERWRITE', label: '强制覆盖远程' },
                  ]}
                />
              </div>
            </div>
          </div>
        </div>
      );
    }

    return (
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-accent/35 bg-accent-soft/35 px-5 py-3.5 text-sm">
        <div className="flex flex-wrap items-center gap-2.5">
          <Lock className="h-4 w-4 text-accent shrink-0" />
          <span className="font-semibold text-text-primary">R15 乐观锁已就绪</span>
          <Badge variant="default" className="font-mono">
            base_revision = {diffResponse.remote_revision}
          </Badge>
          <span className="text-xs text-text-secondary">
            提交时将原子校验远端版本号，若被他人修改将返回 HTTP 409 防止误覆盖。
          </span>
        </div>
        <div className="flex items-center gap-2.5">
          <span className="text-xs text-text-muted">冲突策略：</span>
          <div className="w-48">
            <Select
              size="sm"
              value={conflictPolicy}
              onValueChange={(v) => setConflictPolicy(v as ConflictPolicy)}
              options={[
                { value: 'ABORT', label: '遇冲突中止 (安全)' },
                { value: 'SKIP', label: '跳过冲突项' },
                { value: 'OVERWRITE', label: '强制覆盖远程' },
              ]}
            />
          </div>
        </div>
      </div>
    );
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="本地到远程同步发布"
        subtitle="通过内容指纹对比本地与远程目录差异、自动补全依赖闭包并原子提交，同时支持离线网闸同步包的导出与导入。"
        icon={<CloudUpload className="h-5 w-5" />}
        badge={
          diffResponse ? (
            <Badge variant={hasR15ConflictAlert ? 'warning' : 'default'} dot className="font-mono">
              基准版本: {diffResponse.remote_revision}
            </Badge>
          ) : (
            <Badge variant="sync" dot>
              R15 乐观锁保护
            </Badge>
          )
        }
        actions={
          <Button
            size="md"
            variant="outline"
            leftIcon={<Plus className="h-4 w-4" />}
            onClick={() => setRemoteModalOpen(true)}
          >
            管理远程节点
          </Button>
        }
      />

      <Tabs
        value={mainTab}
        onValueChange={(v) => setMainTab(v as 'wizard' | 'history')}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <div className="shrink-0 bg-bg-surface border-b border-border-subtle px-6">
          <div className="max-w-7xl mx-auto">
            <TabsList variant="underline">
              <TabsTrigger value="wizard">
                <GitCompareArrows className="h-4 w-4" />
                在线同步发布向导
              </TabsTrigger>
              <TabsTrigger value="history">
                <History className="h-4 w-4" />
                同步历史与离线网闸包
              </TabsTrigger>
            </TabsList>
          </div>
        </div>

        {/* TAB 1: SYNC PUBLISH WIZARD */}
        <TabsContent value="wizard" className="flex-1 flex flex-col overflow-hidden">
          {/* Top 4-Step Sync Pipeline Status Bar */}
          <div className="shrink-0 border-b border-border-subtle bg-bg-surface/90 px-6 py-4">
            <div className="max-w-7xl mx-auto grid grid-cols-2 lg:grid-cols-4 gap-4">
              {[
                {
                  s: 1 as const,
                  title: '1. 目标节点与范围',
                  meta: targetProfile ? targetProfile.name : '选择远程节点',
                },
                {
                  s: 2 as const,
                  title: '2. 差异树与依赖闭包',
                  meta: diffResponse ? `已选 ${checkedKeys.size} 项` : '内容指纹比对',
                },
                {
                  s: 3 as const,
                  title: '3. 存储路径映射',
                  meta: diffResponse
                    ? `${selectedStoresNeedingMapping.length} 个存储需映射`
                    : '暂存上传 / PostGIS',
                },
                {
                  s: 4 as const,
                  title: '4. 原子提交发布',
                  meta: diffResponse ? `基准 rev #${diffResponse.remote_revision}` : 'R15 并发守卫',
                },
              ].map((item) => {
                const disabled = item.s > 1 && !diffResponse;
                const isActive = step === item.s;
                const isDone = step > item.s || (item.s === 4 && Boolean(applyResult));
                const isWarn = item.s === 2 && hasR15ConflictAlert;
                return (
                  <button
                    key={item.s}
                    type="button"
                    disabled={disabled}
                    onClick={() => setStep(item.s)}
                    className={cn(
                      'flex items-center gap-3 rounded-xl border px-4 py-3 text-left transition-all cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed',
                      isActive
                        ? 'border-accent/55 bg-accent-soft/45 gs-glow-accent'
                        : isWarn
                          ? 'border-status-warn/50 bg-status-warn-soft/50'
                          : isDone
                            ? 'border-status-ok/35 bg-status-ok-soft/40 hover:border-status-ok/55'
                            : 'border-border-subtle bg-bg-panel/60 hover:border-border-default',
                    )}
                  >
                    <span
                      className={cn(
                        'flex h-7 w-7 shrink-0 items-center justify-center rounded-full font-mono text-xs font-bold',
                        isActive
                          ? 'bg-accent text-text-inverse'
                          : isWarn
                            ? 'bg-status-warn text-text-inverse'
                            : isDone
                              ? 'bg-status-ok text-text-inverse'
                              : 'bg-bg-elevated text-text-muted border border-border-default',
                      )}
                    >
                      {isDone && !isActive ? <Check className="h-4 w-4" /> : item.s}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="text-sm font-semibold text-text-primary truncate">
                        {item.title}
                      </div>
                      <div className="text-xs font-mono text-text-muted truncate mt-0.5">
                        {item.meta}
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Wizard Main Body */}
          <div className="flex-1 overflow-auto">
            <div className="max-w-7xl mx-auto p-6 space-y-6">
              {/* STEP 1 */}
              {step === 1 && (
                <div className="mx-auto grid grid-cols-1 lg:grid-cols-2 gap-6 max-w-5xl">
                  <Card elevated>
                    <CardHeader>
                      <CardTitle className="flex items-center gap-2">
                        <Server className="h-4 w-4 text-accent" />
                        目标远程 GeoServer-RS 节点
                      </CardTitle>
                      <Button size="sm" variant="outline" onClick={() => setRemoteModalOpen(true)}>
                        + 添加远程服务器
                      </Button>
                    </CardHeader>
                    <CardContent className="p-5 space-y-4">
                      {remoteProfiles.length === 0 ? (
                        <div className="rounded-xl border-2 border-dashed border-border-default bg-bg-panel/40 p-8 text-center space-y-3.5">
                          <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                            <Server className="h-6 w-6" />
                          </div>
                          <div className="space-y-1">
                            <p className="text-base font-semibold text-text-primary">
                              还没有配置远程服务器节点
                            </p>
                            <p className="text-sm text-text-secondary leading-relaxed">
                              添加测试或生产环境的 GeoServer-RS 地址后，即可一键对比目录并推送发布。
                            </p>
                          </div>
                          <Button size="md" variant="primary" onClick={() => setRemoteModalOpen(true)}>
                            立即连接远程服务器
                          </Button>
                        </div>
                      ) : (
                        <div className="space-y-3">
                          {remoteProfiles.map((profile) => {
                            const selected = (targetProfile?.id ?? '') === profile.id;
                            return (
                              <button
                                key={profile.id}
                                type="button"
                                onClick={() => setTargetProfileId(profile.id)}
                                className={cn(
                                  'w-full rounded-xl border p-4 text-left transition-all cursor-pointer',
                                  selected
                                    ? 'border-accent bg-accent-soft/40 gs-glow-accent'
                                    : 'border-border-subtle bg-bg-panel/40 hover:bg-bg-hover/70 hover:border-border-default',
                                )}
                              >
                                <div className="flex items-center justify-between gap-2">
                                  <span className="text-sm font-semibold text-text-primary">
                                    {profile.name}
                                  </span>
                                  <Badge
                                    variant={
                                      profile.environment === 'production' ? 'destructive' : 'outline'
                                    }
                                    dot={profile.environment === 'production'}
                                  >
                                    {profile.environment ?? 'remote'}
                                  </Badge>
                                </div>
                                <div className="mt-1.5 font-mono text-xs text-text-muted truncate">
                                  {profile.baseUrl} · 认证: {profile.authKind}
                                </div>
                              </button>
                            );
                          })}
                        </div>
                      )}
                    </CardContent>
                  </Card>

                  <Card elevated>
                    <CardHeader>
                      <CardTitle>本地目录同步范围</CardTitle>
                      <Badge variant="secondary">
                        {selectedWorkspaceIds.length === 0
                          ? '全部工作区'
                          : `已选 ${selectedWorkspaceIds.length} 个工作区`}
                      </Badge>
                    </CardHeader>
                    <CardContent className="p-5 space-y-5">
                      <p className="text-sm text-text-secondary leading-relaxed">
                        选择需要同步发布的特定工作区，若不勾选则默认对本地全量目录计算内容指纹差异。
                      </p>
                      <div className="flex flex-wrap gap-2">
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
                                'rounded-full border px-3.5 py-1.5 text-xs cursor-pointer transition-colors',
                                checked
                                  ? 'border-accent bg-accent-soft text-accent font-semibold'
                                  : 'border-border-default bg-bg-panel/60 text-text-secondary hover:bg-bg-hover',
                              )}
                            >
                              {ws.name}
                            </button>
                          );
                        })}
                      </div>

                      <div className="rounded-xl border border-border-subtle bg-bg-panel/60 px-4 py-3 font-mono text-xs text-text-muted flex flex-wrap items-center justify-between gap-2">
                        <span>本地目录盘点</span>
                        <span className="text-text-secondary tabular-nums">
                          {workspaces.length} 工作区 · {stores.length} 存储 · {layers.length} 图层 ·{' '}
                          {styles.length} 样式
                        </span>
                      </div>

                      <div className="flex justify-end pt-1">
                        <Button
                          size="lg"
                          variant="primary"
                          loading={diffMutation.isPending}
                          disabled={!targetProfile}
                          rightIcon={<ArrowRight className="h-4 w-4" />}
                          onClick={() => diffMutation.mutate()}
                        >
                          开始对比远程差异树
                        </Button>
                      </div>
                    </CardContent>
                  </Card>
                </div>
              )}

              {/* STEP 2: LEFT HASH DIFF TREE + RIGHT DEPENDENCY CLOSURE & .gs-code-surface UNIFIED DIFF */}
              {step === 2 && diffResponse && (
                <div className="space-y-5">
                  {renderR15ConflictBanner()}

                  <div className="grid grid-cols-1 xl:grid-cols-12 gap-6 items-start">
                    {/* LEFT PANE: Entity Content-Hash Diff Tree */}
                    <Card elevated className="xl:col-span-6 overflow-hidden flex flex-col">
                      <CardHeader className="flex-wrap gap-2 bg-bg-panel/60">
                        <CardTitle className="flex items-center gap-2">
                          <GitCompareArrows className="h-4 w-4 text-accent" />
                          实体内容指纹差异树
                        </CardTitle>
                        <div className="flex flex-wrap items-center gap-1.5">
                          <Badge variant="success" className="font-mono">
                            + {diffCounts.ADD}
                          </Badge>
                          <Badge variant="sync" className="font-mono">
                            ~ {diffCounts.MODIFY}
                          </Badge>
                          <Badge variant="warning" className="font-mono">
                            ! {diffCounts.CONFLICT}
                          </Badge>
                          <Badge variant="destructive" className="font-mono">
                            - {diffCounts.DELETE}
                          </Badge>
                        </div>
                      </CardHeader>

                      {/* Tree Filter Toolbar */}
                      <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-border-subtle bg-bg-panel/35 px-4 py-3">
                        <div className="flex flex-wrap items-center gap-1.5">
                          {(
                            [
                              { id: 'ALL', label: '全部' },
                              { id: 'ADD', label: '+ 新增' },
                              { id: 'MODIFY', label: '~ 修改' },
                              { id: 'CONFLICT', label: '! 冲突' },
                              { id: 'DELETE', label: '- 删除' },
                            ] as const
                          ).map((f) => (
                            <button
                              key={f.id}
                              type="button"
                              onClick={() => setActionFilter(f.id)}
                              className={cn(
                                'rounded-full px-3 py-1 text-xs font-medium transition-colors cursor-pointer border',
                                actionFilter === f.id
                                  ? 'border-accent/45 bg-accent-soft text-accent'
                                  : 'border-transparent text-text-muted hover:text-text-primary hover:bg-bg-hover',
                              )}
                            >
                              {f.label}
                            </button>
                          ))}
                        </div>
                        <div className="flex items-center gap-2">
                          <div className="w-44">
                            <Input
                              inputSize="sm"
                              leftIcon={<Search className="h-3.5 w-3.5" />}
                              placeholder="筛选实体..."
                              value={diffSearch}
                              clearable
                              onClear={() => setDiffSearch('')}
                              onChange={(e) => setDiffSearch(e.target.value)}
                            />
                          </div>
                          <Button
                            size="xs"
                            variant="outline"
                            onClick={() => setHideUnchanged((v) => !v)}
                          >
                            {hideUnchanged ? '显示无变化项' : '隐藏无变化项'}
                          </Button>
                        </div>
                      </div>

                      {/* Grouped Entity Diff Tree Body */}
                      <div className="max-h-[540px] overflow-auto divide-y divide-border-subtle">
                        {groupedVisibleDiffs.length === 0 ? (
                          <div className="p-10 text-center text-sm text-text-muted">
                            {diffItems.every((i) => i.action === 'UNCHANGED')
                              ? '本地与远程目录完全一致（0 项差异）。'
                              : '当前筛选条件下暂无目录实体。'}
                          </div>
                        ) : (
                          groupedVisibleDiffs.map((group) => (
                            <div key={group.type}>
                              <div className="sticky top-0 z-10 flex items-center justify-between bg-bg-panel/95 px-4 py-2 text-xs font-semibold text-text-muted border-b border-border-subtle/70 backdrop-blur-xs">
                                <span className="flex items-center gap-2">
                                  {entityTypeIcon(group.type)}
                                  {ENTITY_GROUP_LABELS[group.type]}
                                </span>
                                <span className="font-mono tabular-nums">{group.items.length}</span>
                              </div>

                              <div className="divide-y divide-border-subtle/70">
                                {group.items.map((it) => {
                                  const rowKey = `${it.entity_type}:${it.qualified_name}`;
                                  const checked = checkedKeys.has(it.qualified_name);
                                  const isAutoDep = autoIncludedDeps.has(it.qualified_name);
                                  const isSelected =
                                    selectedDiffItem &&
                                    `${selectedDiffItem.entity_type}:${selectedDiffItem.qualified_name}` ===
                                      rowKey;
                                  const glyph = diffGlyphStyle(it.action);

                                  return (
                                    <div
                                      key={rowKey}
                                      onClick={() => setSelectedDiffKey(rowKey)}
                                      className={cn(
                                        'flex items-start gap-3 px-4 py-3 text-sm transition-colors cursor-pointer',
                                        isSelected
                                          ? 'bg-accent-soft/35'
                                          : it.action === 'CONFLICT'
                                            ? 'bg-status-warn-soft/35 hover:bg-status-warn-soft/55'
                                            : 'hover:bg-bg-hover/65',
                                      )}
                                    >
                                      <input
                                        type="checkbox"
                                        checked={checked}
                                        onClick={(e) => e.stopPropagation()}
                                        onChange={(e) => toggleDiffCheckbox(it, e.target.checked)}
                                        className="mt-1 accent-accent cursor-pointer shrink-0 h-4 w-4"
                                      />

                                      <span
                                        className={cn(
                                          'mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded-md border font-mono text-xs font-bold',
                                          glyph.className,
                                        )}
                                        title={it.action}
                                      >
                                        {glyph.symbol}
                                      </span>

                                      <div className="min-w-0 flex-1 space-y-1.5">
                                        <div className="flex flex-wrap items-center justify-between gap-2">
                                          <span className="font-mono font-semibold text-text-primary truncate">
                                            {it.qualified_name}
                                          </span>
                                          <div className="flex items-center gap-2 shrink-0">
                                            {it.local_fingerprint && (
                                              <span className="font-mono text-xs text-text-subtle">
                                                #{it.local_fingerprint.slice(0, 8)}
                                              </span>
                                            )}
                                            {diffActionBadge(it.action)}
                                          </div>
                                        </div>

                                        <div className="flex flex-wrap items-center gap-1.5">
                                          {isAutoDep && (
                                            <Badge variant="info">
                                              <Link2 className="h-3 w-3" />
                                              自动包含依赖
                                            </Badge>
                                          )}
                                          {it.requires_data_upload && (
                                            <Badge variant="warning">需上传数据</Badge>
                                          )}
                                          {it.dependencies.length > 0 && (
                                            <span className="font-mono text-xs text-text-muted truncate">
                                              依赖: {it.dependencies.join(', ')}
                                            </span>
                                          )}
                                        </div>
                                      </div>
                                    </div>
                                  );
                                })}
                              </div>
                            </div>
                          ))
                        )}
                      </div>
                    </Card>

                    {/* RIGHT PANE: Dependency Closure & Remapping Card + .gs-code-surface Unified Diff */}
                    <div className="xl:col-span-6 space-y-5">
                      {/* Card 1: Dependency Closure & Store Remapping */}
                      <Card elevated>
                        <CardHeader className="bg-bg-panel/60">
                          <CardTitle className="flex items-center gap-2">
                            <Link2 className="h-4 w-4 text-accent" />
                            依赖闭包与存储映射检视器
                          </CardTitle>
                          <div className="flex items-center gap-1.5">
                            <Badge variant="info" className="font-mono">
                              {autoIncludedDeps.size} 自动闭包
                            </Badge>
                            <Badge variant="outline" className="font-mono">
                              {selectedStoresNeedingMapping.length} 存储映射
                            </Badge>
                          </div>
                        </CardHeader>

                        <CardContent className="p-5 space-y-4 text-sm">
                          {selectedDiffItem ? (
                            <>
                              <div className="flex flex-wrap items-center justify-between gap-2">
                                <div className="flex items-center gap-2 min-w-0">
                                  {entityTypeIcon(selectedDiffItem.entity_type)}
                                  <span className="font-mono font-semibold text-text-primary truncate">
                                    {selectedDiffItem.qualified_name}
                                  </span>
                                  <Badge variant="outline" className="font-mono">
                                    {selectedDiffItem.entity_type}
                                  </Badge>
                                </div>
                                {diffActionBadge(selectedDiffItem.action)}
                              </div>

                              {/* Fingerprint Hash Compare */}
                              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                                <div className="rounded-xl border border-border-subtle bg-bg-panel/60 px-3.5 py-2.5">
                                  <div className="text-xs text-text-muted">本地内容指纹</div>
                                  <div className="mt-1 font-mono text-xs text-status-ok truncate">
                                    {selectedDiffItem.local_fingerprint ?? '— (本地已删除)'}
                                  </div>
                                </div>
                                <div className="rounded-xl border border-border-subtle bg-bg-panel/60 px-3.5 py-2.5">
                                  <div className="text-xs text-text-muted">
                                    远程指纹 (rev #{diffResponse.remote_revision})
                                  </div>
                                  <div className="mt-1 font-mono text-xs text-status-sync truncate">
                                    {selectedDiffItem.remote_fingerprint ?? '— (远程不存在)'}
                                  </div>
                                </div>
                              </div>

                              {/* Upstream / Downstream Dependency Closure */}
                              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                                <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3.5 space-y-2">
                                  <div className="text-xs font-semibold text-text-muted">
                                    上游依赖 ({selectedDiffItem.dependencies.length})
                                  </div>
                                  {selectedDiffItem.dependencies.length === 0 ? (
                                    <div className="text-xs text-text-subtle">无上游目录依赖。</div>
                                  ) : (
                                    <div className="flex flex-wrap gap-1.5">
                                      {selectedDiffItem.dependencies.map((dep) => {
                                        const depItem = diffItems.find((i) => i.qualified_name === dep);
                                        return (
                                          <button
                                            key={dep}
                                            type="button"
                                            onClick={() => {
                                              if (depItem) {
                                                setSelectedDiffKey(
                                                  `${depItem.entity_type}:${depItem.qualified_name}`,
                                                );
                                              }
                                            }}
                                            className="inline-flex items-center gap-1 rounded-full border border-accent/35 bg-accent-soft/50 px-2.5 py-0.5 font-mono text-xs text-accent hover:bg-accent-soft cursor-pointer"
                                          >
                                            <Link2 className="h-3 w-3" />
                                            {dep}
                                          </button>
                                        );
                                      })}
                                    </div>
                                  )}
                                </div>

                                <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3.5 space-y-2">
                                  <div className="text-xs font-semibold text-text-muted">
                                    被下游引用 ({downstreamDependents.length})
                                  </div>
                                  {downstreamDependents.length === 0 ? (
                                    <div className="text-xs text-text-subtle">
                                      叶子节点（可单独取消勾选）。
                                    </div>
                                  ) : (
                                    <div className="flex flex-wrap gap-1.5">
                                      {downstreamDependents.map((dep) => (
                                        <button
                                          key={dep.qualified_name}
                                          type="button"
                                          onClick={() =>
                                            setSelectedDiffKey(
                                              `${dep.entity_type}:${dep.qualified_name}`,
                                            )
                                          }
                                          className="inline-flex items-center gap-1 rounded-full border border-border-default bg-bg-surface px-2.5 py-0.5 font-mono text-xs text-text-secondary hover:border-accent cursor-pointer"
                                        >
                                          {dep.qualified_name}
                                        </button>
                                      ))}
                                    </div>
                                  )}
                                </div>
                              </div>

                              {/* Inline Store Remapping Quick Card when Store selected */}
                              {selectedDiffItem.entity_type === 'store' && (
                                <div className="rounded-xl border border-status-warn/35 bg-status-warn-soft/35 p-4 space-y-3">
                                  <div className="flex items-center justify-between gap-2">
                                    <span className="flex items-center gap-1.5 text-xs font-semibold text-text-primary">
                                      <Database className="h-4 w-4 text-status-warn" />
                                      快捷存储目标映射 (SYNC-06 / SYNC-07)
                                    </span>
                                    {selectedDiffItem.requires_data_upload && (
                                      <Badge variant="warning">本地文件存储</Badge>
                                    )}
                                  </div>
                                  {(() => {
                                    const choice = storeMappings[selectedDiffItem.qualified_name] ?? {
                                      mode: 'STAGE_UPLOAD' as StoreMappingMode,
                                      remoteStoreName: '',
                                      stagingPath: `staging/${selectedDiffItem.qualified_name.replace(/[:/\\]/g, '_')}`,
                                    };
                                    return (
                                      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                                        <Select
                                          size="sm"
                                          value={choice.mode}
                                          onValueChange={(v) =>
                                            setStoreMappings((prev) => ({
                                              ...prev,
                                              [selectedDiffItem.qualified_name]: {
                                                ...choice,
                                                mode: v as StoreMappingMode,
                                              },
                                            }))
                                          }
                                          options={[
                                            { value: 'STAGE_UPLOAD', label: '上传到远程暂存区' },
                                            { value: 'MAP_EXISTING', label: '映射到远程已有 PostGIS' },
                                          ]}
                                        />
                                        {choice.mode === 'STAGE_UPLOAD' ? (
                                          <Input
                                            inputSize="sm"
                                            className="font-mono"
                                            placeholder="staging/path"
                                            value={choice.stagingPath}
                                            onChange={(e) =>
                                              setStoreMappings((prev) => ({
                                                ...prev,
                                                [selectedDiffItem.qualified_name]: {
                                                  ...choice,
                                                  stagingPath: e.target.value,
                                                },
                                              }))
                                            }
                                          />
                                        ) : (
                                          <Input
                                            inputSize="sm"
                                            className="font-mono"
                                            placeholder="prod:postgis_main"
                                            value={choice.remoteStoreName}
                                            onChange={(e) =>
                                              setStoreMappings((prev) => ({
                                                ...prev,
                                                [selectedDiffItem.qualified_name]: {
                                                  ...choice,
                                                  remoteStoreName: e.target.value,
                                                },
                                              }))
                                            }
                                          />
                                        )}
                                      </div>
                                    );
                                  })()}
                                </div>
                              )}
                            </>
                          ) : (
                            <div className="py-6 text-center text-sm text-text-muted">
                              在左侧差异树中点击任意实体，即可查看其依赖闭包和行级差异明细。
                            </div>
                          )}
                        </CardContent>
                      </Card>

                      {/* Card 2: .gs-code-surface Red/Green Line-Level Unified Diff Preview */}
                      <Card elevated className="overflow-hidden">
                        <CardHeader className="bg-bg-panel/60">
                          <CardTitle className="flex items-center gap-2">
                            <FileCode2 className="h-4 w-4 text-accent" />
                            行级差异预览 (Unified Diff)
                          </CardTitle>
                          {unifiedDiff && (
                            <div className="flex items-center gap-1.5 font-mono">
                              <Badge variant="success">+{unifiedDiff.additions}</Badge>
                              <Badge variant="destructive">-{unifiedDiff.deletions}</Badge>
                            </div>
                          )}
                        </CardHeader>

                        <div className="p-4">
                          <div className="gs-code-surface rounded-xl overflow-hidden text-xs leading-6">
                            {unifiedDiff ? (
                              <div className="max-h-80 overflow-auto py-2">
                                {unifiedDiff.lines.map((line, idx) => (
                                  <div
                                    key={idx}
                                    className={cn(
                                      'flex items-start px-3 py-0.5 font-mono text-xs',
                                      line.kind === 'add' &&
                                        'bg-status-ok-soft/70 text-status-ok border-l-2 border-status-ok',
                                      line.kind === 'del' &&
                                        'bg-status-err-soft/70 text-status-err border-l-2 border-status-err',
                                      line.kind === 'conflict' &&
                                        'bg-status-warn-soft/80 text-status-warn border-l-2 border-status-warn font-semibold',
                                      line.kind === 'hunk' && 'bg-accent-soft/45 text-accent',
                                      line.kind === 'meta' && 'text-text-muted',
                                      line.kind === 'ctx' && 'text-text-secondary',
                                    )}
                                  >
                                    <span className="w-8 shrink-0 select-none pr-1.5 text-right text-xs text-text-subtle tabular-nums">
                                      {line.oldLine ?? ''}
                                    </span>
                                    <span className="w-8 shrink-0 select-none pr-2 text-right text-xs text-text-subtle tabular-nums">
                                      {line.newLine ?? ''}
                                    </span>
                                    <span className="w-4 shrink-0 select-none font-bold">
                                      {line.prefix}
                                    </span>
                                    <pre className="m-0 flex-1 whitespace-pre-wrap break-all font-mono">
                                      {line.text}
                                    </pre>
                                  </div>
                                ))}
                              </div>
                            ) : (
                              <div className="p-8 text-center text-sm text-text-muted font-sans">
                                选择左侧差异项后可预览逐行新增与删除明细。
                              </div>
                            )}
                          </div>
                        </div>
                      </Card>
                    </div>
                  </div>
                </div>
              )}

              {/* STEP 3: STORE & DATA MAPPING */}
              {step === 3 && diffResponse && (
                <div className="mx-auto space-y-5 max-w-4xl">
                  {renderR15ConflictBanner()}

                  <Card elevated>
                    <CardHeader>
                      <CardTitle className="flex items-center gap-2">
                        <Database className="h-4 w-4 text-accent" />
                        本地文件存储映射（上传远程暂存区 或 绑定远程 PostGIS）
                      </CardTitle>
                      <Badge variant="outline" className="font-mono">
                        {selectedStoresNeedingMapping.length} 个存储
                      </Badge>
                    </CardHeader>
                    <CardContent className="p-5 space-y-4">
                      {selectedStoresNeedingMapping.length === 0 ? (
                        <div className="rounded-xl border border-dashed border-border-default bg-bg-panel/45 p-8 text-center text-sm text-text-muted">
                          已选存储均无需额外文件上传或重映射，可直接进入下一步原子提交。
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
                              className="rounded-xl border border-border-subtle bg-bg-panel/50 p-4 space-y-3.5"
                            >
                              <div className="flex items-center justify-between gap-2">
                                <span className="font-mono text-sm font-semibold text-text-primary">
                                  {stItem.qualified_name}
                                </span>
                                {stItem.requires_data_upload && (
                                  <Badge variant="warning">本地文件型存储</Badge>
                                )}
                              </div>

                              <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
                                <div>
                                  <FieldLabel>映射策略</FieldLabel>
                                  <Select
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
                                      {
                                        value: 'STAGE_UPLOAD',
                                        label: '上传文件至远程暂存区 (SYNC-06)',
                                      },
                                      {
                                        value: 'MAP_EXISTING',
                                        label: '映射到远程已有存储 / PostGIS (SYNC-07)',
                                      },
                                    ]}
                                  />
                                </div>

                                {choice.mode === 'STAGE_UPLOAD' ? (
                                  <div>
                                    <FieldLabel>远程暂存目标路径</FieldLabel>
                                    <Input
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
                                    <FieldLabel required>
                                      目标远程存储名（例如 prod:postgis_main）
                                    </FieldLabel>
                                    <Input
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
                    </CardContent>
                  </Card>
                </div>
              )}

              {/* STEP 4: ATOMIC COMMIT */}
              {step === 4 && diffResponse && (
                <div className="mx-auto space-y-5 max-w-4xl">
                  {renderR15ConflictBanner()}

                  <Card elevated>
                    <CardHeader>
                      <CardTitle className="flex items-center gap-2">
                        <CloudUpload className="h-4 w-4 text-accent" />
                        原子同步提交确认单
                      </CardTitle>
                      <Badge variant="default" className="font-mono">
                        base_revision: {diffResponse.remote_revision}
                      </Badge>
                    </CardHeader>
                    <CardContent className="p-5 space-y-5 text-sm">
                      <div className="grid grid-cols-2 sm:grid-cols-4 gap-4">
                        <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-4">
                          <div className="text-xs text-text-muted">远程目标节点</div>
                          <div className="mt-1.5 font-semibold text-text-primary truncate">
                            {targetProfile?.name}
                          </div>
                        </div>
                        <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-4">
                          <div className="text-xs text-text-muted">待同步实体数</div>
                          <div className="mt-1.5 font-mono text-lg font-bold text-text-primary tabular-nums">
                            {checkedKeys.size}
                          </div>
                        </div>
                        <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-4">
                          <div className="text-xs text-text-muted">锁定基准版本</div>
                          <div className="mt-1.5 font-mono text-lg font-bold text-accent tabular-nums">
                            #{diffResponse.remote_revision}
                          </div>
                        </div>
                        <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-4">
                          <div className="text-xs text-text-muted">冲突处理策略</div>
                          <div className="mt-1.5">
                            <Badge variant={conflictPolicy === 'OVERWRITE' ? 'warning' : 'outline'}>
                              {conflictPolicy}
                            </Badge>
                          </div>
                        </div>
                      </div>

                      {applyResult && (
                        <div className="rounded-xl border border-status-ok/45 bg-status-ok-soft p-4 space-y-2">
                          <div className="flex items-center gap-2 font-semibold text-status-ok">
                            <CheckCircle2 className="h-5 w-5" />
                            原子提交成功 — 远程目录版本已推进至 #{applyResult.new_revision}
                          </div>
                          <div className="text-text-secondary">
                            成功应用 {applyResult.applied_count} 项，跳过 {applyResult.skipped_count} 项。
                          </div>
                          {applyResult.warnings.map((w, idx) => (
                            <div
                              key={idx}
                              className="flex items-start gap-2 text-xs text-status-warn"
                            >
                              <AlertTriangle className="h-4 w-4 shrink-0 mt-0.5" />
                              <span>{w}</span>
                            </div>
                          ))}
                        </div>
                      )}
                    </CardContent>
                  </Card>
                </div>
              )}
            </div>
          </div>

          {/* Sticky Bottom Atomic Commit Bar (visible whenever diff is active) */}
          {diffResponse && step >= 2 && (
            <div className="shrink-0 border-t border-border-default bg-bg-surface/95 backdrop-blur-sm px-6 py-3.5">
              <div className="max-w-7xl mx-auto flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2 text-xs">
                  <Badge variant={hasR15ConflictAlert ? 'warning' : 'default'} dot className="font-mono">
                    <Lock className="h-3 w-3" />
                    base_revision={diffResponse.remote_revision}
                  </Badge>
                  <Badge variant="secondary" className="font-mono tabular-nums">
                    已选 {checkedKeys.size} 项
                  </Badge>
                  {autoIncludedDeps.size > 0 && (
                    <Badge variant="info" className="font-mono">
                      +{autoIncludedDeps.size} 依赖闭包
                    </Badge>
                  )}
                  <Badge variant={conflictPolicy === 'OVERWRITE' ? 'warning' : 'outline'}>
                    策略: {conflictPolicy}
                  </Badge>
                </div>

                <div className="flex flex-wrap items-center gap-2.5">
                  <Button
                    size="md"
                    variant="ghost"
                    leftIcon={<ArrowLeft className="h-4 w-4" />}
                    onClick={() => setStep((prev) => (prev > 1 ? ((prev - 1) as 1 | 2 | 3 | 4) : 1))}
                  >
                    上一步
                  </Button>

                  <Button
                    size="md"
                    variant="outline"
                    loading={diffMutation.isPending}
                    leftIcon={<RefreshCw className="h-4 w-4" />}
                    onClick={() => diffMutation.mutate()}
                  >
                    重新比对
                  </Button>

                  {step === 2 && (
                    <Button
                      size="md"
                      variant="secondary"
                      disabled={checkedKeys.size === 0}
                      rightIcon={<ArrowRight className="h-4 w-4" />}
                      onClick={() => setStep(3)}
                    >
                      配置存储映射 ({selectedStoresNeedingMapping.length})
                    </Button>
                  )}

                  {step === 3 && (
                    <Button
                      size="md"
                      variant="primary"
                      disabled={checkedKeys.size === 0}
                      rightIcon={<ArrowRight className="h-4 w-4" />}
                      onClick={() => setStep(4)}
                    >
                      下一步：原子提交确认
                    </Button>
                  )}

                  {step === 4 ? (
                    <Button
                      size="md"
                      variant="primary"
                      loading={applyMutation.isPending}
                      disabled={checkedKeys.size === 0}
                      leftIcon={<CloudUpload className="h-4 w-4" />}
                      onClick={() => applyMutation.mutate()}
                    >
                      执行原子同步提交
                    </Button>
                  ) : (
                    step === 2 && (
                      <Button
                        size="md"
                        variant={hasR15ConflictAlert ? 'warning' : 'primary'}
                        disabled={checkedKeys.size === 0}
                        leftIcon={<CloudUpload className="h-4 w-4" />}
                        onClick={() => setStep(4)}
                      >
                        直接进入提交 ({checkedKeys.size})
                      </Button>
                    )
                  )}
                </div>
              </div>
            </div>
          )}
        </TabsContent>

        {/* TAB 2: SYNC HISTORY & OFFLINE AIR-GAP BUNDLE */}
        <TabsContent value="history" className="flex-1 overflow-auto">
          <div className="max-w-7xl mx-auto p-6 space-y-6 flex flex-col">
            <Card elevated className="shrink-0">
              <CardHeader>
                <CardTitle className="flex items-center gap-2">
                  <Package className="h-4 w-4 text-accent" />
                  离线网闸同步包导出与导入 (SYNC-13)
                </CardTitle>
                <Badge variant="success" dot>
                  支持离线隔离网络
                </Badge>
              </CardHeader>
              <CardContent className="p-5 flex flex-wrap items-center justify-between gap-4 text-sm">
                <div className="space-y-3 flex-1 min-w-[260px]">
                  <p className="text-text-secondary leading-relaxed">
                    将目录配置、配图样式与空间数据打包为签名的离线同步压缩包，便于在物理隔离的内外网环境之间安全摆渡迁移。
                  </p>
                  <div className="flex flex-wrap gap-2">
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
                            'rounded-full border px-3 py-1 text-xs cursor-pointer transition-colors',
                            active
                              ? 'border-accent bg-accent-soft text-accent font-semibold'
                              : 'border-border-default bg-bg-panel/60 text-text-secondary hover:bg-bg-hover',
                          )}
                        >
                          {ws.name}
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="flex items-center gap-2.5">
                  <Button
                    size="md"
                    variant="secondary"
                    loading={exportBundleMutation.isPending}
                    leftIcon={<Download className="h-4 w-4" />}
                    onClick={() => exportBundleMutation.mutate()}
                  >
                    导出离线同步包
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
                    size="md"
                    variant="primary"
                    loading={importBundleMutation.isPending}
                    leftIcon={<Upload className="h-4 w-4" />}
                    onClick={() => bundleFileInputRef.current?.click()}
                  >
                    导入离线同步包
                  </Button>
                </div>
              </CardContent>
              {bundleImportResult && (
                <div className="border-t border-status-ok/30 bg-status-ok-soft/45 px-5 py-3 text-sm font-medium text-status-ok">
                  离线包导入成功 → 目录版本推进至 #{bundleImportResult.new_revision}（共应用{' '}
                  {bundleImportResult.applied_count} 项实体）。
                </div>
              )}
            </Card>

            <div className="flex items-center justify-between shrink-0">
              <span className="text-sm font-semibold text-text-primary">历史同步操作记录</span>
              <RefreshButton
                loading={historyQuery.isFetching}
                onClick={() => void historyQuery.refetch()}
                label="刷新"
              />
            </div>

            <div className="min-h-[320px]">
              <DataTable
                data={historyQuery.data ?? []}
                columns={historyColumns}
                loading={historyQuery.isLoading}
                getRowId={(r) => r.id}
                emptyMessage="暂无历史同步记录，完成一次在线推送或离线包导入后会显示在这里。"
              />
            </div>
          </div>
        </TabsContent>
      </Tabs>
    </div>
  );
}
