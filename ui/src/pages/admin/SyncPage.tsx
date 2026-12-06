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
            dot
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

  const renderR15ConflictBanner = () => {
    if (!diffResponse) return null;

    if (hasR15ConflictAlert) {
      return (
        <div className="rounded-xl border border-status-warn/60 bg-status-warn-soft p-4 space-y-3 shadow-xs">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex items-start gap-3 min-w-0 flex-1">
              <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-status-warn/45 bg-status-warn/15 text-status-warn">
                <ShieldAlert className="h-5 w-5" />
              </div>
              <div className="space-y-1 min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-xs font-bold tracking-tight text-status-warn">
                    HTTP 409 CONFLICT · R15 Optimistic Lock Protection
                  </span>
                  <Badge variant="warning" dot className="font-mono">
                    base_revision = {diffResponse.remote_revision}
                  </Badge>
                  {conflictItems.length > 0 && (
                    <Badge variant="warning">
                      {conflictItems.length} Conflicting Entity(ies)
                    </Badge>
                  )}
                  {revisionConflictError && (
                    <Badge variant="destructive">HTTP 409 CAS Abort</Badge>
                  )}
                </div>
                <p className="text-xs text-text-primary leading-relaxed">
                  {revisionConflictError ??
                    'Concurrent remote catalog modifications detected against your locked base_revision. R15 optimistic concurrency guard prevents silent remote overwrites (SYNC-09).'}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2 shrink-0">
              <Button
                size="sm"
                variant="warning"
                loading={diffMutation.isPending}
                leftIcon={<GitMerge className="h-3.5 w-3.5" />}
                onClick={handleThreeWayMergeRefresh}
              >
                Three-Way Merge &amp; Re-Diff
              </Button>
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
        </div>
      );
    }

    return (
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-accent/35 bg-accent-soft/35 px-4 py-3 text-xs">
        <div className="flex flex-wrap items-center gap-2">
          <Lock className="h-4 w-4 text-accent shrink-0" />
          <span className="font-semibold text-text-primary">
            R15 Optimistic Lock Armed
          </span>
          <Badge variant="default" className="font-mono">
            base_revision = {diffResponse.remote_revision}
          </Badge>
          <span className="text-[11px] text-text-secondary">
            Remote server validates revision atomically and aborts with HTTP 409 if modified concurrently.
          </span>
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
    );
  };

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title="Local-to-Remote Sync & Publish Wizard"
        subtitle="Entity content-hash diff tree, dependency closure remapping, unified diff inspection, and atomic commit with R15 HTTP 409 base_revision lock."
        icon={<CloudUpload className="h-4 w-4" />}
        badge={
          diffResponse ? (
            <Badge variant={hasR15ConflictAlert ? 'warning' : 'default'} dot className="font-mono">
              base_revision: {diffResponse.remote_revision}
            </Badge>
          ) : (
            <Badge variant="sync" dot>
              R15 CAS Protected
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
        <TabsList variant="underline" className="shrink-0 bg-bg-surface px-4">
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
          {/* Top 4-Step Sync Pipeline Status Bar */}
          <div className="shrink-0 border-b border-border-subtle bg-bg-surface/90 px-4 py-3">
            <div className="grid grid-cols-2 lg:grid-cols-4 gap-2.5">
              {[
                {
                  s: 1 as const,
                  title: 'Target & Scope',
                  meta: targetProfile ? targetProfile.name : 'Select remote',
                },
                {
                  s: 2 as const,
                  title: 'Hash Diff & Closure',
                  meta: diffResponse ? `${checkedKeys.size} selected` : 'Fingerprint diff',
                },
                {
                  s: 3 as const,
                  title: 'Store Remapping',
                  meta: diffResponse
                    ? `${selectedStoresNeedingMapping.length} store(s)`
                    : 'Staging / PostGIS',
                },
                {
                  s: 4 as const,
                  title: 'Atomic Commit',
                  meta: diffResponse ? `rev #${diffResponse.remote_revision}` : 'R15 CAS guard',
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
                      'flex items-center gap-2.5 rounded-xl border px-3 py-2 text-left transition-all cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed',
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
                        'flex h-6 w-6 shrink-0 items-center justify-center rounded-full font-mono text-[11px] font-bold',
                        isActive
                          ? 'bg-accent text-text-inverse'
                          : isWarn
                            ? 'bg-status-warn text-text-inverse'
                            : isDone
                              ? 'bg-status-ok text-text-inverse'
                              : 'bg-bg-elevated text-text-muted border border-border-default',
                      )}
                    >
                      {isDone && !isActive ? <Check className="h-3.5 w-3.5" /> : item.s}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="text-xs font-semibold text-text-primary truncate">
                        {item.title}
                      </div>
                      <div className="text-[10px] font-mono text-text-muted truncate">
                        {item.meta}
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Wizard Main Body */}
          <div className="flex-1 overflow-auto p-4 space-y-4">
            {/* STEP 1 */}
            {step === 1 && (
              <div className="mx-auto grid grid-cols-1 lg:grid-cols-2 gap-4 max-w-5xl">
                <Card elevated>
                  <CardHeader className="py-3">
                    <CardTitle className="flex items-center gap-2 text-xs">
                      <Server className="h-3.5 w-3.5 text-accent" />
                      Target Remote GeoServer-RS Profile
                    </CardTitle>
                    <Button size="xs" variant="outline" onClick={() => setRemoteModalOpen(true)}>
                      + Add Remote Server
                    </Button>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    {remoteProfiles.length === 0 ? (
                      <div className="rounded-xl border-2 border-dashed border-border-default bg-bg-panel/40 p-6 text-center text-xs text-text-muted space-y-2.5">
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
                                'w-full rounded-xl border p-3.5 text-left transition-all cursor-pointer',
                                selected
                                  ? 'border-accent bg-accent-soft/40 gs-glow-accent'
                                  : 'border-border-subtle bg-bg-panel/40 hover:bg-bg-hover/70 hover:border-border-default',
                              )}
                            >
                              <div className="flex items-center justify-between gap-2">
                                <span className="text-xs font-semibold text-text-primary">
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

                <Card elevated>
                  <CardHeader className="py-3">
                    <CardTitle className="text-xs">Local Catalog Sync Scope</CardTitle>
                    <Badge variant="secondary">
                      {selectedWorkspaceIds.length === 0
                        ? 'All Workspaces'
                        : `${selectedWorkspaceIds.length} workspace(s)`}
                    </Badge>
                  </CardHeader>
                  <CardContent className="space-y-4">
                    <p className="text-xs text-text-muted leading-relaxed">
                      Select specific workspaces to synchronize, or leave unselected to compute a full catalog entity fingerprint diff against the remote instance.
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
                              'rounded-full border px-3 py-1 text-xs cursor-pointer transition-colors',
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

                    <div className="rounded-xl border border-border-subtle bg-bg-panel/60 px-3.5 py-2.5 font-mono text-[11px] text-text-muted flex flex-wrap items-center justify-between gap-2">
                      <span>Local Snapshot Inventory</span>
                      <span className="text-text-secondary tabular-nums">
                        {workspaces.length} ws · {stores.length} stores · {layers.length} layers ·{' '}
                        {styles.length} styles
                      </span>
                    </div>

                    <div className="flex justify-end">
                      <Button
                        variant="primary"
                        loading={diffMutation.isPending}
                        disabled={!targetProfile}
                        rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                        onClick={() => diffMutation.mutate()}
                      >
                        Compute Remote Diff Tree
                      </Button>
                    </div>
                  </CardContent>
                </Card>
              </div>
            )}

            {/* STEP 2: LEFT HASH DIFF TREE + RIGHT DEPENDENCY CLOSURE & .gs-code-surface UNIFIED DIFF */}
            {step === 2 && diffResponse && (
              <div className="space-y-4">
                {renderR15ConflictBanner()}

                <div className="grid grid-cols-1 xl:grid-cols-12 gap-4 items-start">
                  {/* LEFT PANE: Entity Content-Hash Diff Tree */}
                  <Card elevated className="xl:col-span-6 overflow-hidden flex flex-col">
                    <CardHeader className="py-2.5 flex-wrap gap-2 bg-bg-panel/60">
                      <CardTitle className="flex items-center gap-2 text-xs">
                        <GitCompareArrows className="h-3.5 w-3.5 text-accent" />
                        Entity Content-Hash Diff Tree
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
                    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-panel/35 px-3 py-2">
                      <div className="flex flex-wrap items-center gap-1">
                        {(
                          [
                            { id: 'ALL', label: 'All' },
                            { id: 'ADD', label: '+ Add' },
                            { id: 'MODIFY', label: '~ Modify' },
                            { id: 'CONFLICT', label: '! Conflict' },
                            { id: 'DELETE', label: '- Delete' },
                          ] as const
                        ).map((f) => (
                          <button
                            key={f.id}
                            type="button"
                            onClick={() => setActionFilter(f.id)}
                            className={cn(
                              'rounded-full px-2.5 py-0.5 text-[11px] font-medium transition-colors cursor-pointer border',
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
                        <div className="w-40">
                          <Input
                            inputSize="sm"
                            leftIcon={<Search className="h-3 w-3" />}
                            placeholder="Filter entities..."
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
                          {hideUnchanged ? 'Show Unchanged' : 'Hide Unchanged'}
                        </Button>
                      </div>
                    </div>

                    {/* Grouped Entity Diff Tree Body */}
                    <div className="max-h-[520px] overflow-auto divide-y divide-border-subtle">
                      {groupedVisibleDiffs.length === 0 ? (
                        <div className="p-10 text-center text-xs text-text-muted">
                          {diffItems.every((i) => i.action === 'UNCHANGED')
                            ? 'Local and remote catalogs are completely in sync (0 differences).'
                            : 'No catalog entities match the current filter.'}
                        </div>
                      ) : (
                        groupedVisibleDiffs.map((group) => (
                          <div key={group.type}>
                            <div className="sticky top-0 z-10 flex items-center justify-between bg-bg-panel/95 px-3.5 py-1.5 text-[11px] font-semibold uppercase tracking-wider text-text-muted border-b border-border-subtle/70 backdrop-blur-xs">
                              <span className="flex items-center gap-1.5">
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
                                      'flex items-start gap-2.5 px-3.5 py-2.5 text-xs transition-colors cursor-pointer',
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
                                      className="mt-1 accent-accent cursor-pointer shrink-0"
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

                                    <div className="min-w-0 flex-1 space-y-1">
                                      <div className="flex flex-wrap items-center justify-between gap-2">
                                        <span className="font-mono font-semibold text-text-primary truncate">
                                          {it.qualified_name}
                                        </span>
                                        <div className="flex items-center gap-1.5 shrink-0">
                                          {it.local_fingerprint && (
                                            <span className="font-mono text-[10px] text-text-subtle">
                                              #{it.local_fingerprint.slice(0, 8)}
                                            </span>
                                          )}
                                          {diffActionBadge(it.action)}
                                        </div>
                                      </div>

                                      <div className="flex flex-wrap items-center gap-1.5">
                                        {isAutoDep && (
                                          <Badge variant="info" className="text-[10px] py-0">
                                            <Link2 className="h-2.5 w-2.5" />
                                            Required Dependency
                                          </Badge>
                                        )}
                                        {it.requires_data_upload && (
                                          <Badge variant="warning" className="text-[10px] py-0">
                                            Data Upload Needed
                                          </Badge>
                                        )}
                                        {it.dependencies.length > 0 && (
                                          <span className="font-mono text-[10px] text-text-muted truncate">
                                            deps: {it.dependencies.join(', ')}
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
                  <div className="xl:col-span-6 space-y-4">
                    {/* Card 1: Dependency Closure & Store Remapping */}
                    <Card elevated>
                      <CardHeader className="py-2.5 bg-bg-panel/60">
                        <CardTitle className="flex items-center gap-2 text-xs">
                          <Link2 className="h-3.5 w-3.5 text-accent" />
                          Dependency Closure &amp; Remapping Inspector
                        </CardTitle>
                        <div className="flex items-center gap-1.5">
                          <Badge variant="info" className="font-mono">
                            {autoIncludedDeps.size} auto-closure
                          </Badge>
                          <Badge variant="outline" className="font-mono">
                            {selectedStoresNeedingMapping.length} store remap(s)
                          </Badge>
                        </div>
                      </CardHeader>

                      <CardContent className="p-3.5 space-y-3 text-xs">
                        {selectedDiffItem ? (
                          <>
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <div className="flex items-center gap-2 min-w-0">
                                {entityTypeIcon(selectedDiffItem.entity_type)}
                                <span className="font-mono font-semibold text-text-primary truncate">
                                  {selectedDiffItem.qualified_name}
                                </span>
                                <Badge variant="outline" className="font-mono text-[10px]">
                                  {selectedDiffItem.entity_type}
                                </Badge>
                              </div>
                              {diffActionBadge(selectedDiffItem.action)}
                            </div>

                            {/* Fingerprint Hash Compare */}
                            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                              <div className="rounded-lg border border-border-subtle bg-bg-panel/60 px-3 py-2">
                                <div className="text-[10px] uppercase tracking-wider text-text-muted">
                                  Local Content Hash
                                </div>
                                <div className="mt-0.5 font-mono text-[11px] text-status-ok truncate">
                                  {selectedDiffItem.local_fingerprint ?? '— (removed locally)'}
                                </div>
                              </div>
                              <div className="rounded-lg border border-border-subtle bg-bg-panel/60 px-3 py-2">
                                <div className="text-[10px] uppercase tracking-wider text-text-muted">
                                  Remote Hash (rev #{diffResponse.remote_revision})
                                </div>
                                <div className="mt-0.5 font-mono text-[11px] text-status-sync truncate">
                                  {selectedDiffItem.remote_fingerprint ?? '— (not on remote)'}
                                </div>
                              </div>
                            </div>

                            {/* Upstream / Downstream Dependency Closure */}
                            <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                              <div className="rounded-lg border border-border-subtle bg-bg-panel/40 p-2.5 space-y-1.5">
                                <div className="text-[10px] font-semibold uppercase tracking-wider text-text-muted">
                                  Upstream Dependencies ({selectedDiffItem.dependencies.length})
                                </div>
                                {selectedDiffItem.dependencies.length === 0 ? (
                                  <div className="text-[11px] text-text-subtle">
                                    No upstream catalog dependencies.
                                  </div>
                                ) : (
                                  <div className="flex flex-wrap gap-1">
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
                                          className="inline-flex items-center gap-1 rounded-full border border-accent/35 bg-accent-soft/50 px-2 py-0.5 font-mono text-[10px] text-accent hover:bg-accent-soft cursor-pointer"
                                        >
                                          <Link2 className="h-2.5 w-2.5" />
                                          {dep}
                                        </button>
                                      );
                                    })}
                                  </div>
                                )}
                              </div>

                              <div className="rounded-lg border border-border-subtle bg-bg-panel/40 p-2.5 space-y-1.5">
                                <div className="text-[10px] font-semibold uppercase tracking-wider text-text-muted">
                                  Required By Downstream ({downstreamDependents.length})
                                </div>
                                {downstreamDependents.length === 0 ? (
                                  <div className="text-[11px] text-text-subtle">
                                    Leaf entity (safe to uncheck independently).
                                  </div>
                                ) : (
                                  <div className="flex flex-wrap gap-1">
                                    {downstreamDependents.map((dep) => (
                                      <button
                                        key={dep.qualified_name}
                                        type="button"
                                        onClick={() =>
                                          setSelectedDiffKey(
                                            `${dep.entity_type}:${dep.qualified_name}`,
                                          )
                                        }
                                        className="inline-flex items-center gap-1 rounded-full border border-border-default bg-bg-surface px-2 py-0.5 font-mono text-[10px] text-text-secondary hover:border-accent cursor-pointer"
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
                              <div className="rounded-xl border border-status-warn/35 bg-status-warn-soft/35 p-3 space-y-2">
                                <div className="flex items-center justify-between gap-2">
                                  <span className="flex items-center gap-1.5 text-[11px] font-semibold text-text-primary">
                                    <Database className="h-3.5 w-3.5 text-status-warn" />
                                    Inline Store Target Remapping (SYNC-06 / SYNC-07)
                                  </span>
                                  {selectedDiffItem.requires_data_upload && (
                                    <Badge variant="warning" className="text-[10px]">
                                      Local File Store
                                    </Badge>
                                  )}
                                </div>
                                {(() => {
                                  const choice = storeMappings[selectedDiffItem.qualified_name] ?? {
                                    mode: 'STAGE_UPLOAD' as StoreMappingMode,
                                    remoteStoreName: '',
                                    stagingPath: `staging/${selectedDiffItem.qualified_name.replace(/[:/\\]/g, '_')}`,
                                  };
                                  return (
                                    <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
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
                                          { value: 'STAGE_UPLOAD', label: 'Stage File Upload' },
                                          { value: 'MAP_EXISTING', label: 'Map Existing PostGIS' },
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
                          <div className="py-4 text-center text-text-muted">
                            Select an entity in the diff tree to inspect its dependency closure and unified diff.
                          </div>
                        )}
                      </CardContent>
                    </Card>

                    {/* Card 2: .gs-code-surface Red/Green Line-Level Unified Diff Preview */}
                    <Card elevated className="overflow-hidden">
                      <CardHeader className="py-2.5 bg-bg-panel/60">
                        <CardTitle className="flex items-center gap-2 text-xs">
                          <FileCode2 className="h-3.5 w-3.5 text-accent" />
                          Unified Diff Preview
                        </CardTitle>
                        {unifiedDiff && (
                          <div className="flex items-center gap-1.5 font-mono">
                            <Badge variant="success">+{unifiedDiff.additions}</Badge>
                            <Badge variant="destructive">-{unifiedDiff.deletions}</Badge>
                          </div>
                        )}
                      </CardHeader>

                      <div className="p-3">
                        <div className="gs-code-surface rounded-xl overflow-hidden text-xs leading-5">
                          {unifiedDiff ? (
                            <div className="max-h-80 overflow-auto py-1.5">
                              {unifiedDiff.lines.map((line, idx) => (
                                <div
                                  key={idx}
                                  className={cn(
                                    'flex items-start px-2.5 py-0.5 font-mono text-[11px]',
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
                                  <span className="w-7 shrink-0 select-none pr-1.5 text-right text-[10px] text-text-subtle tabular-nums">
                                    {line.oldLine ?? ''}
                                  </span>
                                  <span className="w-7 shrink-0 select-none pr-2 text-right text-[10px] text-text-subtle tabular-nums">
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
                            <div className="p-6 text-center text-xs text-text-muted font-sans">
                              Select a diff item to view line-level additions and removals.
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
              <div className="mx-auto space-y-4 max-w-4xl">
                {renderR15ConflictBanner()}

                <Card elevated>
                  <CardHeader className="py-3">
                    <CardTitle className="flex items-center gap-2 text-xs">
                      <Database className="h-3.5 w-3.5 text-accent" />
                      Local File Store Mapping (Remote Staging Upload vs. Existing PostGIS)
                    </CardTitle>
                    <Badge variant="outline" className="font-mono">
                      {selectedStoresNeedingMapping.length} store(s)
                    </Badge>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    {selectedStoresNeedingMapping.length === 0 ? (
                      <div className="rounded-xl border border-dashed border-border-default bg-bg-panel/45 p-6 text-center text-xs text-text-muted">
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
                            className="rounded-xl border border-border-subtle bg-bg-panel/50 p-3.5 space-y-3"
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
                                    {
                                      value: 'STAGE_UPLOAD',
                                      label: 'Upload File to Remote Staging Area (SYNC-06)',
                                    },
                                    {
                                      value: 'MAP_EXISTING',
                                      label: 'Map to Existing Remote Store / PostGIS (SYNC-07)',
                                    },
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
                                  <FieldLabel required>
                                    Target Remote Store (e.g. prod:postgis_main)
                                  </FieldLabel>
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
                  </CardContent>
                </Card>
              </div>
            )}

            {/* STEP 4: ATOMIC COMMIT */}
            {step === 4 && diffResponse && (
              <div className="mx-auto space-y-4 max-w-4xl">
                {renderR15ConflictBanner()}

                <Card elevated>
                  <CardHeader className="py-3">
                    <CardTitle className="flex items-center gap-2 text-xs">
                      <CloudUpload className="h-3.5 w-3.5 text-accent" />
                      Atomic Sync Commit Plan
                    </CardTitle>
                    <Badge variant="default" className="font-mono">
                      base_revision: {diffResponse.remote_revision}
                    </Badge>
                  </CardHeader>
                  <CardContent className="space-y-4 text-xs">
                    <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
                      <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-3">
                        <div className="text-[10px] uppercase tracking-wider text-text-muted">
                          Remote Target
                        </div>
                        <div className="mt-1 font-semibold text-text-primary truncate">
                          {targetProfile?.name}
                        </div>
                      </div>
                      <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-3">
                        <div className="text-[10px] uppercase tracking-wider text-text-muted">
                          Selected Entities
                        </div>
                        <div className="mt-1 font-mono text-base font-bold text-text-primary tabular-nums">
                          {checkedKeys.size}
                        </div>
                      </div>
                      <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-3">
                        <div className="text-[10px] uppercase tracking-wider text-text-muted">
                          Locked Revision
                        </div>
                        <div className="mt-1 font-mono text-base font-bold text-accent tabular-nums">
                          #{diffResponse.remote_revision}
                        </div>
                      </div>
                      <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-3">
                        <div className="text-[10px] uppercase tracking-wider text-text-muted">
                          Conflict Policy
                        </div>
                        <div className="mt-1">
                          <Badge variant={conflictPolicy === 'OVERWRITE' ? 'warning' : 'outline'}>
                            {conflictPolicy}
                          </Badge>
                        </div>
                      </div>
                    </div>

                    {applyResult && (
                      <div className="rounded-xl border border-status-ok/45 bg-status-ok-soft p-3.5 space-y-1.5">
                        <div className="flex items-center gap-2 font-semibold text-status-ok">
                          <CheckCircle2 className="h-4 w-4" />
                          Commit Succeeded — Remote Revision Advanced to #{applyResult.new_revision}
                        </div>
                        <div className="text-text-secondary">
                          Applied {applyResult.applied_count} item(s), skipped{' '}
                          {applyResult.skipped_count} item(s).
                        </div>
                        {applyResult.warnings.map((w, idx) => (
                          <div
                            key={idx}
                            className="flex items-start gap-1.5 text-[11px] text-status-warn"
                          >
                            <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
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

          {/* Sticky Bottom Atomic Commit Bar (visible whenever diff is active) */}
          {diffResponse && step >= 2 && (
            <div className="shrink-0 border-t border-border-default bg-bg-surface/95 backdrop-blur-sm px-4 py-3 flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2 text-xs">
                <Badge variant={hasR15ConflictAlert ? 'warning' : 'default'} dot className="font-mono">
                  <Lock className="h-3 w-3" />
                  base_revision={diffResponse.remote_revision}
                </Badge>
                <Badge variant="secondary" className="font-mono tabular-nums">
                  {checkedKeys.size} entity(ies)
                </Badge>
                {autoIncludedDeps.size > 0 && (
                  <Badge variant="info" className="font-mono">
                    +{autoIncludedDeps.size} closure deps
                  </Badge>
                )}
                <Badge variant={conflictPolicy === 'OVERWRITE' ? 'warning' : 'outline'}>
                  Policy: {conflictPolicy}
                </Badge>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  size="sm"
                  variant="ghost"
                  leftIcon={<ArrowLeft className="h-3.5 w-3.5" />}
                  onClick={() => setStep((prev) => (prev > 1 ? ((prev - 1) as 1 | 2 | 3 | 4) : 1))}
                >
                  Back
                </Button>

                <Button
                  size="sm"
                  variant="outline"
                  loading={diffMutation.isPending}
                  leftIcon={<RefreshCw className="h-3.5 w-3.5" />}
                  onClick={() => diffMutation.mutate()}
                >
                  Re-Diff
                </Button>

                {step === 2 && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={checkedKeys.size === 0}
                    rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                    onClick={() => setStep(3)}
                  >
                    Store Mappings ({selectedStoresNeedingMapping.length})
                  </Button>
                )}

                {step === 3 && (
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={checkedKeys.size === 0}
                    rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                    onClick={() => setStep(4)}
                  >
                    Review Atomic Commit
                  </Button>
                )}

                {step === 4 ? (
                  <Button
                    size="sm"
                    variant="primary"
                    loading={applyMutation.isPending}
                    disabled={checkedKeys.size === 0}
                    leftIcon={<CloudUpload className="h-3.5 w-3.5" />}
                    onClick={() => applyMutation.mutate()}
                  >
                    Execute Atomic Sync Commit
                  </Button>
                ) : (
                  step === 2 && (
                    <Button
                      size="sm"
                      variant={hasR15ConflictAlert ? 'warning' : 'primary'}
                      disabled={checkedKeys.size === 0}
                      leftIcon={<CloudUpload className="h-3.5 w-3.5" />}
                      onClick={() => setStep(4)}
                    >
                      Atomic Commit ({checkedKeys.size})
                    </Button>
                  )
                )}
              </div>
            </div>
          )}
        </TabsContent>

        {/* TAB 2: SYNC HISTORY & OFFLINE AIR-GAP BUNDLE */}
        <TabsContent value="history" className="flex-1 flex flex-col overflow-hidden p-4 gap-4">
          <Card elevated className="shrink-0">
            <CardHeader className="py-3">
              <CardTitle className="flex items-center gap-2 text-xs">
                <Package className="h-3.5 w-3.5 text-accent" />
                Offline Air-Gap Sync Bundle Export / Import (SYNC-13)
              </CardTitle>
              <Badge variant="success" dot>
                Air-Gapped Package
              </Badge>
            </CardHeader>
            <CardContent className="flex flex-wrap items-center justify-between gap-3 text-xs">
              <div className="space-y-2 flex-1 min-w-[260px]">
                <p className="text-text-muted">
                  Export signed catalog + style + spatial dataset packages for air-gapped physical transfer between disconnected networks.
                </p>
                <div className="flex flex-wrap gap-1.5">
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
                          'rounded-full border px-2.5 py-0.5 text-[11px] cursor-pointer transition-colors',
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
              <div className="border-t border-status-ok/30 bg-status-ok-soft/45 px-4 py-2.5 text-xs font-medium text-status-ok">
                Imported bundle successfully → revision #{bundleImportResult.new_revision} (
                {bundleImportResult.applied_count} entities applied).
              </div>
            )}
          </Card>

          <div className="flex items-center justify-between shrink-0">
            <span className="text-xs font-semibold uppercase tracking-wider text-text-secondary">
              Synchronization History
            </span>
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
