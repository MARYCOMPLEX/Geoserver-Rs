import { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  Database,
  Edit3,
  FolderOpen,
  Globe,
  Grid2x2,
  Image as ImageIcon,
  Layers,
  Play,
  Plus,
  Search,
  Sparkles,
  Trash2,
  XCircle,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type ConnectionTestResult,
  type NativeLayerMeta,
  type PublishLayerRequest,
  type Store,
  type StoreCategory,
  type StoreKind,
  type StoreTypeDescriptor,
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
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  JsonSchemaForm,
  Select,
  Switch,
  Textarea,
  buildDefaultValuesFromSchema,
  cn,
  validateJsonSchemaValue,
  type ColumnDef,
} from '@/components/ui';
import {
  AdminPageHeader,
  FieldLabel,
  RefreshButton,
  StatusPill,
  createIdempotencyKey,
  formatTimestamp,
} from './shared';

/* -------------------------------------------------------------------------- */
/* Fallback Store Type Schemas (used only when backend /stores/types offline) */
/* -------------------------------------------------------------------------- */

const FALLBACK_STORE_TYPES: StoreTypeDescriptor[] = [
  {
    kind: 'POSTGIS',
    name: 'PostGIS Database',
    category: 'vector',
    description: 'PostgreSQL / PostGIS transactional spatial database with native ST_AsMVT fast-path.',
    available: true,
    supports_transactions: true,
    supports_native_mvt: true,
    json_schema: {
      type: 'object',
      required: ['host', 'port', 'database', 'user'],
      properties: {
        host: { type: 'string', title: 'Host', default: '127.0.0.1', placeholder: '127.0.0.1' },
        port: { type: 'integer', title: 'Port', default: 5432, minimum: 1, maximum: 65535 },
        database: { type: 'string', title: 'Database', placeholder: 'geodata' },
        schema: { type: 'string', title: 'Schema', default: 'public' },
        user: { type: 'string', title: 'Username', placeholder: 'gis_user' },
        password: { type: 'string', title: 'Password', format: 'password', writeOnly: true },
        ssl_mode: {
          type: 'string',
          title: 'TLS Mode',
          default: 'prefer',
          enum: ['disable', 'prefer', 'require', 'verify-full'],
        },
        max_connections: { type: 'integer', title: 'Pool Max Connections', default: 16, minimum: 1, maximum: 256 },
      },
    },
  },
  {
    kind: 'GPKG',
    name: 'GeoPackage (.gpkg)',
    category: 'vector',
    description: 'OGC GeoPackage SQLite container supporting R-tree spatial index and WFS-T writes.',
    available: true,
    supports_transactions: true,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'GeoPackage File Path',
          format: 'file-path',
          placeholder: '/data/sample_geodata.gpkg',
          fileFilters: [{ name: 'GeoPackage', extensions: ['gpkg'] }],
        },
        read_only: { type: 'boolean', title: 'Read-Only Mode', default: false },
      },
    },
  },
  {
    kind: 'SHP',
    name: 'ESRI Shapefile (.shp)',
    category: 'vector',
    description: 'Shapefile vector dataset with automatic .prj CRS & GBK/UTF-8 .cpg detection.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'Shapefile Path (.shp)',
          format: 'file-path',
          placeholder: '/data/cities.shp',
          fileFilters: [{ name: 'Shapefile', extensions: ['shp'] }],
        },
        charset: {
          type: 'string',
          title: 'DBF Character Encoding',
          default: 'AUTO',
          enum: ['AUTO', 'UTF-8', 'GB18030', 'GBK', 'ISO-8859-1'],
        },
      },
    },
  },
  {
    kind: 'SHP_DIR',
    name: 'Directory of Shapefiles',
    category: 'vector',
    description: 'Publish all Shapefiles inside a local directory from a single store.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'Directory Path',
          format: 'dir-path',
          placeholder: '/data/shapefiles',
        },
        charset: { type: 'string', title: 'Default Encoding', default: 'AUTO' },
      },
    },
  },
  {
    kind: 'GEOJSON',
    name: 'GeoJSON / GeoJSONSeq',
    category: 'vector',
    description: 'Streaming RFC 7946 GeoJSON or newline-delimited GeoJSONSeq file.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'GeoJSON File Path',
          format: 'file-path',
          placeholder: '/data/provinces.geojson',
          fileFilters: [{ name: 'GeoJSON', extensions: ['geojson', 'json', 'geojsonl'] }],
        },
      },
    },
  },
  {
    kind: 'FLATGEOBUF',
    name: 'FlatGeobuf (.fgb)',
    category: 'vector',
    description: 'Cloud-native spatial-indexed binary vector format (local or object store).',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'FlatGeobuf Path or URI',
          format: 'file-path',
          placeholder: '/data/parcels.fgb',
          fileFilters: [{ name: 'FlatGeobuf', extensions: ['fgb'] }],
        },
      },
    },
  },
  {
    kind: 'GEOPARQUET',
    name: 'GeoParquet (.parquet)',
    category: 'vector',
    description: 'Columnar GeoParquet 1.1 with bbox row-group pruning and column projection.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'GeoParquet Path or URI',
          format: 'file-path',
          placeholder: '/data/buildings.parquet',
          fileFilters: [{ name: 'GeoParquet', extensions: ['parquet', 'geoparquet'] }],
        },
      },
    },
  },
  {
    kind: 'COG',
    name: 'Cloud-Optimized GeoTIFF / GeoTIFF',
    category: 'raster',
    description: 'Pure-Rust GeoTIFF & COG reader with mmap / range requests and pyramid overviews.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'GeoTIFF / COG Path',
          format: 'file-path',
          placeholder: '/data/dem.tif',
          fileFilters: [{ name: 'GeoTIFF', extensions: ['tif', 'tiff', 'cog'] }],
        },
        overview_policy: {
          type: 'string',
          title: 'Overview Policy',
          default: 'QUALITY',
          enum: ['QUALITY', 'SPEED', 'NONE'],
        },
      },
    },
  },
  {
    kind: 'MOSAIC',
    name: 'Image Mosaic',
    category: 'raster',
    description: 'Multi-granule raster mosaic indexed by footprint, time, and elevation dimensions.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'Mosaic Directory Path',
          format: 'dir-path',
          placeholder: '/data/imagery_mosaic',
        },
        sort_order: {
          type: 'string',
          title: 'Granule Merge Policy',
          default: 'NEWEST_FIRST',
          enum: ['NEWEST_FIRST', 'OLDEST_FIRST', 'BY_NAME'],
        },
      },
    },
  },
  {
    kind: 'PMTILES',
    name: 'PMTiles Archive (.pmtiles)',
    category: 'tile',
    description: 'Pre-tiled single-file vector or raster archive served with zero re-rendering.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: true,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'PMTiles Archive Path',
          format: 'file-path',
          placeholder: '/data/basemap.pmtiles',
          fileFilters: [{ name: 'PMTiles', extensions: ['pmtiles'] }],
        },
      },
    },
  },
  {
    kind: 'MBTILES',
    name: 'MBTiles Archive (.mbtiles)',
    category: 'tile',
    description: 'SQLite-backed raster or vector tile archive served directly via WMTS/XYZ.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: true,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: {
          type: 'string',
          title: 'MBTiles Archive Path',
          format: 'file-path',
          placeholder: '/data/tiles.mbtiles',
          fileFilters: [{ name: 'MBTiles', extensions: ['mbtiles'] }],
        },
      },
    },
  },
  {
    kind: 'WMS_CASCADE',
    name: 'Remote WMS Cascade',
    category: 'cascade',
    description: 'Proxy and reproject layers from an upstream OGC WMS server (SSRF-guarded).',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['capabilities_url'],
      properties: {
        capabilities_url: {
          type: 'string',
          title: 'Capabilities URL',
          format: 'uri',
          placeholder: 'https://gis.internal.example/wms?service=WMS&request=GetCapabilities',
        },
        username: { type: 'string', title: 'Username (optional)' },
        password: { type: 'string', title: 'Password (optional)', format: 'password', writeOnly: true },
        timeout_secs: { type: 'integer', title: 'Request Timeout (s)', default: 30, minimum: 1, maximum: 300 },
      },
    },
  },
  {
    kind: 'WMTS_CASCADE',
    name: 'Remote WMTS Cascade',
    category: 'cascade',
    description: 'Cascade tiles from an upstream WMTS 1.0 service with local L1/L2 caching.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['capabilities_url'],
      properties: {
        capabilities_url: {
          type: 'string',
          title: 'WMTS Capabilities URL',
          format: 'uri',
          placeholder: 'https://gis.internal.example/wmts?request=GetCapabilities',
        },
        api_key: { type: 'string', title: 'API Key / Header Token', format: 'secret', writeOnly: true },
      },
    },
  },
  {
    kind: 'WFS_CASCADE',
    name: 'Remote WFS Cascade',
    category: 'cascade',
    description: 'Consume an upstream WFS 1.1/2.0 service as a local vector data store.',
    available: true,
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['capabilities_url'],
      properties: {
        capabilities_url: {
          type: 'string',
          title: 'WFS Capabilities URL',
          format: 'uri',
          placeholder: 'https://gis.internal.example/wfs?service=WFS&request=GetCapabilities',
        },
        username: { type: 'string', title: 'Username (optional)' },
        password: { type: 'string', title: 'Password (optional)', format: 'password', writeOnly: true },
      },
    },
  },
  {
    kind: 'GDAL',
    name: 'GDAL / OGR Extended Store',
    category: 'raster',
    description: 'Extended formats (FileGDB, NetCDF, ECW, JP2, LERC) via optional gdal-ext feature.',
    available: false,
    requires_feature: 'gdal-ext',
    supports_transactions: false,
    supports_native_mvt: false,
    json_schema: {
      type: 'object',
      required: ['path'],
      properties: {
        path: { type: 'string', title: 'Dataset Path', format: 'file-path' },
      },
    },
  },
];

const CATEGORY_META: Record<StoreCategory, { label: string; icon: React.ReactNode }> = {
  vector: { label: 'Vector', icon: <Database className="h-3.5 w-3.5 text-status-info" /> },
  raster: { label: 'Raster', icon: <ImageIcon className="h-3.5 w-3.5 text-status-ok" /> },
  tile: { label: 'Pre-Tiled', icon: <Grid2x2 className="h-3.5 w-3.5 text-accent" /> },
  cascade: { label: 'Remote Cascade', icon: <Globe className="h-3.5 w-3.5 text-status-warn" /> },
};

interface NativeSelectionConfig {
  selected: boolean;
  publishedName: string;
  declaredSrs: string;
  defaultStyleId: string;
  tileCacheEnabled: boolean;
}

export function StoresPage() {
  const { '*': routeRest } = useParams();
  const navigate = useNavigate();
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [search, setSearch] = useState('');
  const [workspaceFilter, setWorkspaceFilter] = useState<string>('ALL');
  const [categoryFilter, setCategoryFilter] = useState<string>('ALL');

  // Wizard state (Steps 1 -> 4)
  const [wizardOpen, setWizardOpen] = useState(false);
  const [wizardStep, setWizardStep] = useState<1 | 2 | 3 | 4>(1);
  const [wizWorkspaceId, setWizWorkspaceId] = useState<string>('');
  const [wizKind, setWizKind] = useState<StoreKind | null>(null);
  const [wizName, setWizName] = useState('');
  const [wizDescription, setWizDescription] = useState('');
  const [wizEnabled, setWizEnabled] = useState(true);
  const [wizParams, setWizParams] = useState<Record<string, unknown>>({});
  const [wizErrors, setWizErrors] = useState<Record<string, string>>({});
  const [testResult, setTestResult] = useState<ConnectionTestResult | null>(null);
  const [createdStore, setCreatedStore] = useState<Store | null>(null);
  const [nativeLayers, setNativeLayers] = useState<NativeLayerMeta[]>([]);
  const [nativeConfigs, setNativeConfigs] = useState<Record<string, NativeSelectionConfig>>({});
  const [loadingNative, setLoadingNative] = useState(false);

  // Edit existing store dialog
  const [editingStore, setEditingStore] = useState<Store | null>(null);
  const [editName, setEditName] = useState('');
  const [editDescription, setEditDescription] = useState('');
  const [editEnabled, setEditEnabled] = useState(true);
  const [editParams, setEditParams] = useState<Record<string, unknown>>({});
  const [editTestResult, setEditTestResult] = useState<ConnectionTestResult | null>(null);

  // Publish native layers dialog for an existing store
  const [publishStore, setPublishStore] = useState<Store | null>(null);

  // Delete dialog
  const [deleteTarget, setDeleteTarget] = useState<Store | null>(null);
  const [deleteCascade, setDeleteCascade] = useState(false);
  const lastAppliedRouteRef = useRef<string | null>(null);

  const workspacesQuery = useQuery({
    queryKey: queryKeys.workspaces(activeInstanceId, { page_size: 500 }),
    queryFn: () => apiClient.workspaces.list({ page_size: 500 }),
  });

  const storeTypesQuery = useQuery({
    queryKey: queryKeys.storeTypes(activeInstanceId),
    queryFn: () => apiClient.stores.listTypes(),
    retry: false,
  });

  const storesQuery = useQuery({
    queryKey: queryKeys.stores(activeInstanceId, { page_size: 1000 }),
    queryFn: () => apiClient.stores.list({ page_size: 1000 }),
  });

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 300 }),
    queryFn: () => apiClient.styles.list({ page_size: 300 }),
  });

  const workspaces = workspacesQuery.data?.items ?? [];
  const stores = storesQuery.data?.items ?? [];
  const styles = stylesQuery.data?.items ?? [];
  const storeTypes = useMemo(() => {
    const remote = storeTypesQuery.data;
    return remote && remote.length > 0 ? remote : FALLBACK_STORE_TYPES;
  }, [storeTypesQuery.data]);

  const wsNameById = useMemo(
    () => new Map(workspaces.map((w) => [w.id, w.name])),
    [workspaces],
  );

  const selectedDescriptor = useMemo(
    () => storeTypes.find((t) => t.kind === wizKind) ?? null,
    [storeTypes, wizKind],
  );

  // Deep-link `/stores/:id` once per route param
  useEffect(() => {
    const deepId = routeRest?.split('/')[0]?.trim() ?? '';
    if (!deepId) {
      lastAppliedRouteRef.current = null;
      return;
    }
    if (stores.length === 0 || lastAppliedRouteRef.current === deepId) return;
    const match = stores.find((s) => s.id === deepId || s.name === deepId);
    if (match) {
      lastAppliedRouteRef.current = deepId;
      openEditStore(match);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [routeRest, stores.length]);

  const invalidateStoresAndLayers = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'stores'] });
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'layers'] });
    void queryClient.invalidateQueries({ queryKey: queryKeys.systemStatus(activeInstanceId) });
  };

  const testConnMutation = useMutation({
    mutationFn: (payload: { kind: StoreKind; connection_params: Record<string, unknown> }) =>
      apiClient.stores.testConnection(payload),
  });

  const createStoreMutation = useMutation({
    mutationFn: () => {
      if (!wizKind) throw new Error('Select store kind');
      return apiClient.stores.create({
        workspace_id: wizWorkspaceId,
        name: wizName.trim(),
        kind: wizKind,
        enabled: wizEnabled,
        description: wizDescription.trim() || undefined,
        connection_params: wizParams,
      });
    },
    onSuccess: async (store) => {
      toast.success('Data store created', `${store.name} (${store.kind})`);
      setCreatedStore(store);
      invalidateStoresAndLayers();
      setWizardStep(4);
      await loadNativeLayersForStore(store);
    },
  });

  const updateStoreMutation = useMutation({
    mutationFn: () => {
      if (!editingStore) throw new Error('No store selected');
      return apiClient.stores.update(
        editingStore.id,
        {
          name: editName.trim(),
          enabled: editEnabled,
          description: editDescription.trim() || undefined,
          connection_params: editParams,
        },
        editingStore.etag,
      );
    },
    onSuccess: (st) => {
      toast.success('Store updated', st.name);
      invalidateStoresAndLayers();
      setEditingStore(null);
    },
  });

  const deleteStoreMutation = useMutation({
    mutationFn: ({ id, cascade }: { id: string; cascade: boolean }) =>
      apiClient.stores.delete(id, cascade),
    onSuccess: () => {
      toast.success('Store deleted', deleteTarget?.name);
      invalidateStoresAndLayers();
      setDeleteTarget(null);
    },
  });

  const publishMutation = useMutation({
    mutationFn: async (targetStore: Store) => {
      const requests: PublishLayerRequest[] = [];
      for (const nl of nativeLayers) {
        const cfg = nativeConfigs[nl.native_name];
        if (!cfg?.selected) continue;
        requests.push({
          workspace_id: targetStore.workspace_id,
          store_id: targetStore.id,
          native_name: nl.native_name,
          name: cfg.publishedName.trim() || nl.native_name,
          declared_srs: cfg.declaredSrs.trim() || nl.native_srs || 'EPSG:4326',
          projection_policy: 'FORCE_DECLARED',
          default_style_id: cfg.defaultStyleId || undefined,
          enabled: true,
          advertised: true,
          queryable: true,
          tile_cache_enabled: cfg.tileCacheEnabled,
        });
      }
      if (requests.length === 0) {
        throw new Error('Select at least one native layer to publish');
      }
      if (requests.length === 1 && requests[0]) {
        const single = await apiClient.layers.publish(requests[0]);
        return [single];
      }
      const res = await apiClient.stores.batchPublish(
        targetStore.id,
        requests,
        createIdempotencyKey('batch-publish'),
      );
      return res.published;
    },
    onSuccess: (published) => {
      toast.success(
        'Layers published',
        `Published ${published.length} layer(s) successfully.`,
      );
      invalidateStoresAndLayers();
      setWizardOpen(false);
      setPublishStore(null);
    },
  });

  const loadNativeLayersForStore = async (store: Store) => {
    setLoadingNative(true);
    try {
      const list = await apiClient.stores.listNativeLayers(store.id);
      setNativeLayers(list);
      const initial: Record<string, NativeSelectionConfig> = {};
      for (const item of list) {
        initial[item.native_name] = {
          selected: !item.already_published,
          publishedName: item.native_name,
          declaredSrs: item.native_srs || 'EPSG:4326',
          defaultStyleId: '',
          tileCacheEnabled: item.kind === 'TILE',
        };
      }
      setNativeConfigs(initial);
    } catch {
      setNativeLayers([]);
    } finally {
      setLoadingNative(false);
    }
  };

  const openWizard = () => {
    const defaultWs = workspaces.find((w) => w.is_default) ?? workspaces[0];
    setWizardStep(1);
    setWizWorkspaceId(defaultWs?.id ?? '');
    setWizKind(null);
    setWizName('');
    setWizDescription('');
    setWizEnabled(true);
    setWizParams({});
    setWizErrors({});
    setTestResult(null);
    setCreatedStore(null);
    setNativeLayers([]);
    setNativeConfigs({});
    setWizardOpen(true);
  };

  const handleSelectKind = (desc: StoreTypeDescriptor) => {
    if (!desc.available) {
      toast.warning(
        `${desc.name} unavailable`,
        desc.requires_feature
          ? `Rebuild server with Cargo feature "${desc.requires_feature}" to enable this store.`
          : 'Driver unavailable in current build.',
      );
      return;
    }
    setWizKind(desc.kind);
    setWizParams(buildDefaultValuesFromSchema(desc.json_schema));
    setWizErrors({});
    setTestResult(null);
    if (!wizName) {
      setWizName(`${desc.kind.toLowerCase()}_store`);
    }
  };

  const openEditStore = (store: Store) => {
    setEditingStore(store);
    setEditName(store.name);
    setEditDescription(store.description ?? '');
    setEditEnabled(store.enabled);
    setEditParams({ ...store.connection_params });
    setEditTestResult(null);
  };

  const openPublishForExisting = async (store: Store) => {
    setPublishStore(store);
    setNativeLayers([]);
    setNativeConfigs({});
    await loadNativeLayersForStore(store);
  };

  const filteredStores = useMemo(() => {
    const q = search.trim().toLowerCase();
    return stores.filter((st) => {
      if (workspaceFilter !== 'ALL' && st.workspace_id !== workspaceFilter) return false;
      if (categoryFilter !== 'ALL' && st.category !== categoryFilter) return false;
      if (!q) return true;
      return (
        st.name.toLowerCase().includes(q) ||
        st.kind.toLowerCase().includes(q) ||
        (st.workspace_name ?? wsNameById.get(st.workspace_id) ?? '').toLowerCase().includes(q)
      );
    });
  }, [stores, search, workspaceFilter, categoryFilter, wsNameById]);

  const columns = useMemo<ColumnDef<Store, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: 'Store Name',
        cell: ({ row }) => {
          const st = row.original;
          const cat = CATEGORY_META[st.category];
          return (
            <div className="flex items-center gap-2 min-w-0">
              {cat.icon}
              <span className="font-medium text-text-primary truncate">{st.name}</span>
            </div>
          );
        },
      },
      {
        accessorKey: 'workspace_id',
        header: 'Workspace',
        cell: ({ row }) => (
          <Badge variant="outline">
            {row.original.workspace_name ?? wsNameById.get(row.original.workspace_id) ?? row.original.workspace_id}
          </Badge>
        ),
      },
      {
        accessorKey: 'kind',
        header: 'Driver / Kind',
        cell: ({ row }) => (
          <div className="flex items-center gap-1.5">
            <Badge variant="secondary">{row.original.kind}</Badge>
            <span className="text-[11px] text-text-muted">{row.original.category}</span>
          </div>
        ),
      },
      {
        accessorKey: 'enabled',
        header: 'State',
        cell: ({ row }) => <StatusPill enabled={row.original.enabled} />,
      },
      {
        accessorKey: 'health_status',
        header: 'Health',
        cell: ({ row }) => {
          const h = row.original.health_status ?? 'unknown';
          const variant =
            h === 'healthy'
              ? 'success'
              : h === 'degraded'
                ? 'warning'
                : h === 'error'
                  ? 'destructive'
                  : 'secondary';
          return (
            <Badge variant={variant} dot>
              {h}
            </Badge>
          );
        },
      },
      {
        accessorKey: 'updated_at',
        header: 'Updated',
        cell: ({ row }) => (
          <span className="text-[11px] text-text-muted">{formatTimestamp(row.original.updated_at)}</span>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        enableSorting: false,
        cell: ({ row }) => {
          const st = row.original;
          return (
            <div className="flex items-center gap-1" onClick={(e) => e.stopPropagation()}>
              <Button
                size="xs"
                variant="subtle"
                leftIcon={<Layers className="h-3 w-3" />}
                onClick={() => void openPublishForExisting(st)}
              >
                Publish Layers
              </Button>
              <Button size="xs" variant="ghost" onClick={() => openEditStore(st)} title="Edit store">
                <Edit3 className="h-3 w-3" />
              </Button>
              <Button
                size="xs"
                variant="ghost"
                className="text-status-err hover:text-status-err"
                onClick={() => {
                  setDeleteTarget(st);
                  setDeleteCascade(false);
                }}
                title="Delete store"
              >
                <Trash2 className="h-3 w-3" />
              </Button>
            </div>
          );
        },
      },
    ],
    [wsNameById],
  );

  const selectedNativeCount = useMemo(
    () => Object.values(nativeConfigs).filter((c) => c.selected).length,
    [nativeConfigs],
  );

  const renderNativeLayersTable = (targetStore: Store) => (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-xs text-text-secondary">
          Discovered <strong className="text-text-primary">{nativeLayers.length}</strong> native dataset(s) in{' '}
          <code className="font-mono text-accent">{targetStore.name}</code>. Select layers for one-step or batch publish.
        </div>
        <div className="flex items-center gap-1.5">
          <Button
            size="xs"
            variant="outline"
            onClick={() =>
              setNativeConfigs((prev) => {
                const next = { ...prev };
                for (const k of Object.keys(next)) {
                  const cur = next[k];
                  if (cur) next[k] = { ...cur, selected: true };
                }
                return next;
              })
            }
          >
            Select All
          </Button>
          <Button
            size="xs"
            variant="ghost"
            onClick={() =>
              setNativeConfigs((prev) => {
                const next = { ...prev };
                for (const k of Object.keys(next)) {
                  const cur = next[k];
                  if (cur) next[k] = { ...cur, selected: false };
                }
                return next;
              })
            }
          >
            Deselect All
          </Button>
          <RefreshButton
            loading={loadingNative}
            label="Rescan"
            onClick={() => void loadNativeLayersForStore(targetStore)}
          />
        </div>
      </div>

      <div className="max-h-[340px] overflow-auto rounded-md border border-border-subtle bg-bg-surface">
        <table className="w-full border-collapse text-left text-xs">
          <thead className="sticky top-0 bg-bg-panel border-b border-border-default text-[11px] uppercase text-text-muted">
            <tr>
              <th className="px-2.5 py-2 w-8">Pub</th>
              <th className="px-2.5 py-2">Native Name</th>
              <th className="px-2.5 py-2">Published Name</th>
              <th className="px-2.5 py-2">Declared SRS</th>
              <th className="px-2.5 py-2">Default Style</th>
              <th className="px-2.5 py-2 text-center">Cache</th>
            </tr>
          </thead>
          <tbody>
            {loadingNative ? (
              <tr>
                <td colSpan={6} className="py-8 text-center text-text-muted">
                  Scanning native layers from store...
                </td>
              </tr>
            ) : nativeLayers.length === 0 ? (
              <tr>
                <td colSpan={6} className="py-8 text-center text-text-muted">
                  No native layers returned by this store. You can also publish manually from the Layers page.
                </td>
              </tr>
            ) : (
              nativeLayers.map((nl) => {
                const cfg = nativeConfigs[nl.native_name] ?? {
                  selected: false,
                  publishedName: nl.native_name,
                  declaredSrs: nl.native_srs || 'EPSG:4326',
                  defaultStyleId: '',
                  tileCacheEnabled: false,
                };
                return (
                  <tr key={nl.native_name} className="border-b border-border-subtle/70 hover:bg-bg-hover/50">
                    <td className="px-2.5 py-1.5">
                      <input
                        type="checkbox"
                        checked={cfg.selected}
                        onChange={(e) =>
                          setNativeConfigs((prev) => ({
                            ...prev,
                            [nl.native_name]: { ...cfg, selected: e.target.checked },
                          }))
                        }
                        className="accent-accent cursor-pointer"
                      />
                    </td>
                    <td className="px-2.5 py-1.5">
                      <div className="font-mono font-medium text-text-primary">{nl.native_name}</div>
                      <div className="flex items-center gap-1.5 mt-0.5 text-[10px] text-text-muted">
                        <Badge variant="outline" className="text-[9px] py-0">
                          {nl.kind}
                        </Badge>
                        {nl.geometry_type && <span>{nl.geometry_type}</span>}
                        {nl.feature_count_estimate !== undefined && (
                          <span className="tabular-nums">~{nl.feature_count_estimate.toLocaleString()} feats</span>
                        )}
                        {nl.already_published && (
                          <Badge variant="info" className="text-[9px] py-0">
                            Published
                          </Badge>
                        )}
                      </div>
                    </td>
                    <td className="px-2.5 py-1.5">
                      <Input
                        inputSize="sm"
                        value={cfg.publishedName}
                        onChange={(e) =>
                          setNativeConfigs((prev) => ({
                            ...prev,
                            [nl.native_name]: { ...cfg, publishedName: e.target.value },
                          }))
                        }
                      />
                    </td>
                    <td className="px-2.5 py-1.5 w-32">
                      <Input
                        inputSize="sm"
                        className="font-mono"
                        value={cfg.declaredSrs}
                        onChange={(e) =>
                          setNativeConfigs((prev) => ({
                            ...prev,
                            [nl.native_name]: { ...cfg, declaredSrs: e.target.value },
                          }))
                        }
                      />
                    </td>
                    <td className="px-2.5 py-1.5 w-40">
                      <Select
                        size="sm"
                        value={cfg.defaultStyleId || '__auto__'}
                        onValueChange={(v) =>
                          setNativeConfigs((prev) => ({
                            ...prev,
                            [nl.native_name]: {
                              ...cfg,
                              defaultStyleId: v === '__auto__' ? '' : v,
                            },
                          }))
                        }
                        options={[
                          { value: '__auto__', label: 'Auto default style' },
                          ...styles.map((s) => ({ value: s.id, label: s.name })),
                        ]}
                      />
                    </td>
                    <td className="px-2.5 py-1.5 text-center">
                      <input
                        type="checkbox"
                        checked={cfg.tileCacheEnabled}
                        onChange={(e) =>
                          setNativeConfigs((prev) => ({
                            ...prev,
                            [nl.native_name]: { ...cfg, tileCacheEnabled: e.target.checked },
                          }))
                        }
                        className="accent-accent cursor-pointer"
                      />
                    </td>
                  </tr>
                );
              })
            )}
          </tbody>
        </table>
      </div>
    </div>
  );

  const editDescriptor = editingStore
    ? storeTypes.find((t) => t.kind === editingStore.kind) ?? null
    : null;

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Data Stores & Publish Wizard"
        subtitle="Connect PostGIS, GeoPackage, Shapefile, GeoParquet, COG, PMTiles, and remote OGC Cascade stores with dynamic schema forms."
        icon={<Database className="h-4 w-4" />}
        badge={<Badge variant="secondary">{stores.length} stores</Badge>}
        actions={
          <>
            <Button
              size="sm"
              variant="outline"
              leftIcon={<FolderOpen className="h-3.5 w-3.5" />}
              onClick={() => navigate('/import')}
            >
              Quick File Import
            </Button>
            <RefreshButton loading={storesQuery.isFetching} onClick={invalidateStoresAndLayers} />
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={openWizard}
            >
              New Store Wizard
            </Button>
          </>
        }
      />

      <div className="flex flex-1 flex-col gap-3 overflow-hidden p-4">
        {/* Filter bar */}
        <div className="flex flex-wrap items-center gap-2">
          <div className="w-64">
            <Input
              inputSize="sm"
              leftIcon={<Search className="h-3.5 w-3.5" />}
              placeholder="Search stores or driver..."
              value={search}
              clearable
              onClear={() => setSearch('')}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
          <div className="w-48">
            <Select
              size="sm"
              value={workspaceFilter}
              onValueChange={setWorkspaceFilter}
              options={[
                { value: 'ALL', label: 'All Workspaces' },
                ...workspaces.map((w) => ({ value: w.id, label: w.name })),
              ]}
            />
          </div>
          <div className="flex items-center gap-1 rounded-md border border-border-subtle bg-bg-panel p-0.5">
            {(['ALL', 'vector', 'raster', 'tile', 'cascade'] as const).map((cat) => (
              <Button
                key={cat}
                size="xs"
                variant={categoryFilter === cat ? 'primary' : 'ghost'}
                onClick={() => setCategoryFilter(cat)}
              >
                {cat === 'ALL' ? 'All' : CATEGORY_META[cat].label}
              </Button>
            ))}
          </div>
        </div>

        <div className="flex-1 overflow-hidden">
          <DataTable
            data={filteredStores}
            columns={columns}
            loading={storesQuery.isLoading}
            getRowId={(r) => r.id}
            onRowClick={(st) =>
              setSelectedEntity({
                kind: 'store',
                id: st.id,
                name: st.name,
                workspaceId: st.workspace_id,
                workspaceName: st.workspace_name ?? wsNameById.get(st.workspace_id),
              })
            }
            onRowDoubleClick={(st) => openEditStore(st)}
            emptyMessage="No data stores registered yet. Launch the New Store Wizard to connect a database or spatial dataset."
          />
        </div>
      </div>

      {/* Multi-Step Store Creation & Layer Publish Wizard */}
      <Dialog open={wizardOpen} onOpenChange={setWizardOpen}>
        <DialogContent size="xl">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-accent" />
              New Data Store & Publish Wizard
            </DialogTitle>
            <DialogDescription>
              Step {wizardStep} of 4 —{' '}
              {wizardStep === 1
                ? 'Choose target workspace and store driver'
                : wizardStep === 2
                  ? 'Configure driver connection parameters'
                  : wizardStep === 3
                    ? 'Test connectivity and create store'
                    : 'Select native layers for one-step or batch publish'}
            </DialogDescription>
          </DialogHeader>

          {/* Stepper Bar */}
          <div className="flex items-center gap-2 border-b border-border-subtle bg-bg-panel/60 px-4 py-2 text-xs">
            {[
              { step: 1, label: '1. Store Kind' },
              { step: 2, label: '2. Parameters' },
              { step: 3, label: '3. Test & Create' },
              { step: 4, label: '4. Publish Layers' },
            ].map((item) => (
              <div
                key={item.step}
                className={cn(
                  'flex items-center gap-1.5 rounded px-2 py-1 font-medium',
                  wizardStep === item.step
                    ? 'bg-accent-soft text-accent'
                    : wizardStep > item.step
                      ? 'text-status-ok'
                      : 'text-text-muted',
                )}
              >
                {wizardStep > item.step && <CheckCircle2 className="h-3.5 w-3.5" />}
                <span>{item.label}</span>
              </div>
            ))}
          </div>

          <DialogBody className="space-y-4 min-h-[380px]">
            {/* STEP 1: Select Workspace & Store Kind */}
            {wizardStep === 1 && (
              <div className="space-y-4">
                <div className="max-w-sm">
                  <FieldLabel required>Target Workspace</FieldLabel>
                  <Select
                    value={wizWorkspaceId}
                    onValueChange={setWizWorkspaceId}
                    placeholder="Select workspace..."
                    options={workspaces.map((w) => ({
                      value: w.id,
                      label: w.name,
                      description: w.namespace_uri,
                    }))}
                  />
                  {workspaces.length === 0 && (
                    <p className="mt-1 text-[11px] text-status-warn">
                      Create a workspace first before adding a store.
                    </p>
                  )}
                </div>

                {(['vector', 'raster', 'tile', 'cascade'] as StoreCategory[]).map((cat) => {
                  const items = storeTypes.filter((t) => t.category === cat);
                  if (items.length === 0) return null;
                  return (
                    <div key={cat} className="space-y-2">
                      <div className="flex items-center gap-1.5 text-xs font-semibold text-text-secondary">
                        {CATEGORY_META[cat].icon}
                        <span>{CATEGORY_META[cat].label} Stores</span>
                      </div>
                      <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
                        {items.map((desc) => {
                          const selected = wizKind === desc.kind;
                          return (
                            <button
                              key={desc.kind}
                              type="button"
                              onClick={() => handleSelectKind(desc)}
                              className={cn(
                                'flex flex-col items-start rounded-md border p-3 text-left transition-colors cursor-pointer',
                                selected
                                  ? 'border-accent bg-accent-soft/50'
                                  : 'border-border-subtle bg-bg-surface hover:border-border-strong hover:bg-bg-hover/50',
                                !desc.available && 'opacity-55',
                              )}
                            >
                              <div className="flex w-full items-center justify-between gap-1">
                                <span className="text-xs font-semibold text-text-primary">
                                  {desc.name}
                                </span>
                                <Badge variant={desc.available ? 'outline' : 'warning'} className="text-[9px]">
                                  {desc.available ? desc.kind : desc.requires_feature ?? 'OFF'}
                                </Badge>
                              </div>
                              <p className="mt-1 text-[11px] text-text-muted line-clamp-2">
                                {desc.description}
                              </p>
                              <div className="mt-2 flex items-center gap-1.5">
                                {desc.supports_transactions && (
                                  <Badge variant="success" className="text-[9px] py-0">
                                    WFS-T
                                  </Badge>
                                )}
                                {desc.supports_native_mvt && (
                                  <Badge variant="info" className="text-[9px] py-0">
                                    Native MVT
                                  </Badge>
                                )}
                              </div>
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}

            {/* STEP 2: Configure Parameters via JsonSchemaForm */}
            {wizardStep === 2 && selectedDescriptor && (
              <div className="grid grid-cols-1 lg:grid-cols-5 gap-4">
                <div className="lg:col-span-2 space-y-3">
                  <div>
                    <FieldLabel required>Store Name</FieldLabel>
                    <Input
                      value={wizName}
                      placeholder="e.g. postgis_prod"
                      onChange={(e) => setWizName(e.target.value)}
                    />
                  </div>
                  <div>
                    <FieldLabel>Description</FieldLabel>
                    <Textarea
                      value={wizDescription}
                      placeholder="Optional store description..."
                      onChange={(e) => setWizDescription(e.target.value)}
                    />
                  </div>
                  <div className="rounded-md border border-border-subtle bg-bg-panel/50 p-3">
                    <Switch
                      checked={wizEnabled}
                      onCheckedChange={setWizEnabled}
                      label="Enable Store Immediately"
                      description="Disabled stores remain in the catalog without serving OGC requests."
                    />
                  </div>
                  {platform.isDesktop() && (
                    <div className="rounded-md border border-accent/30 bg-accent-soft/40 p-2.5 text-[11px] text-text-secondary">
                      Desktop Workstation detected: file and directory fields include native zero-copy file picker buttons.
                    </div>
                  )}
                </div>

                <div className="lg:col-span-3">
                  <Card>
                    <CardHeader className="py-2.5">
                      <CardTitle className="text-xs">
                        {selectedDescriptor.name} Connection Parameters
                      </CardTitle>
                      <Badge variant="secondary">{selectedDescriptor.kind}</Badge>
                    </CardHeader>
                    <CardContent className="p-3.5">
                      <JsonSchemaForm
                        schema={selectedDescriptor.json_schema}
                        value={wizParams}
                        errors={wizErrors}
                        onChange={(next) => {
                          setWizParams(next);
                          setWizErrors({});
                          setTestResult(null);
                        }}
                      />
                    </CardContent>
                  </Card>
                </div>
              </div>
            )}

            {/* STEP 3: Test Connection & Create Store */}
            {wizardStep === 3 && selectedDescriptor && (
              <div className="space-y-4">
                <Card>
                  <CardHeader className="py-2.5">
                    <CardTitle className="text-xs">Configuration Summary</CardTitle>
                    <Badge variant="default">{selectedDescriptor.kind}</Badge>
                  </CardHeader>
                  <CardContent className="grid grid-cols-2 md:grid-cols-4 gap-3 text-xs">
                    <div>
                      <div className="text-[11px] text-text-muted">Workspace</div>
                      <div className="font-medium">{wsNameById.get(wizWorkspaceId) ?? wizWorkspaceId}</div>
                    </div>
                    <div>
                      <div className="text-[11px] text-text-muted">Store Name</div>
                      <div className="font-mono font-medium">{wizName}</div>
                    </div>
                    <div>
                      <div className="text-[11px] text-text-muted">Driver</div>
                      <div>{selectedDescriptor.name}</div>
                    </div>
                    <div>
                      <div className="text-[11px] text-text-muted">Enabled</div>
                      <StatusPill enabled={wizEnabled} />
                    </div>
                  </CardContent>
                </Card>

                <div className="flex items-center gap-3">
                  <Button
                    variant="secondary"
                    loading={testConnMutation.isPending}
                    leftIcon={<Play className="h-3.5 w-3.5" />}
                    onClick={() => {
                      if (!wizKind) return;
                      testConnMutation.mutate(
                        { kind: wizKind, connection_params: wizParams },
                        {
                          onSuccess: (res) => setTestResult(res),
                          onError: (err) =>
                            setTestResult({
                              ok: false,
                              latency_ms: 0,
                              message: err instanceof Error ? err.message : 'Connection failed',
                            }),
                        },
                      );
                    }}
                  >
                    Test Connection
                  </Button>
                  <span className="text-xs text-text-muted">
                    Secrets are encrypted at rest with AES-256-GCM and never returned by API reads (SEC-12).
                  </span>
                </div>

                {testResult && (
                  <div
                    className={cn(
                      'rounded-md border p-3.5 text-xs space-y-1.5',
                      testResult.ok
                        ? 'border-status-ok/40 bg-status-ok/10'
                        : 'border-status-err/40 bg-status-err/10',
                    )}
                  >
                    <div className="flex items-center gap-2 font-semibold">
                      {testResult.ok ? (
                        <CheckCircle2 className="h-4 w-4 text-status-ok" />
                      ) : (
                        <XCircle className="h-4 w-4 text-status-err" />
                      )}
                      <span>{testResult.ok ? 'Connection Verified' : 'Connection Test Failed'}</span>
                      {testResult.latency_ms > 0 && (
                        <Badge variant="outline" className="tabular-nums">
                          {testResult.latency_ms.toFixed(1)} ms
                        </Badge>
                      )}
                    </div>
                    <div className="text-text-secondary">{testResult.message}</div>
                    <div className="flex items-center gap-4 text-[11px] text-text-muted">
                      {testResult.server_version && <span>Engine: {testResult.server_version}</span>}
                      {testResult.detected_layers !== undefined && (
                        <span>Detected native datasets: {testResult.detected_layers}</span>
                      )}
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* STEP 4: Native Layer Selection & One-Step / Batch Publish */}
            {wizardStep === 4 && createdStore && renderNativeLayersTable(createdStore)}
          </DialogBody>

          <DialogFooter className="justify-between">
            <div>
              {wizardStep > 1 && wizardStep < 4 && (
                <Button
                  variant="ghost"
                  leftIcon={<ArrowLeft className="h-3.5 w-3.5" />}
                  onClick={() => setWizardStep((s) => (s > 1 ? ((s - 1) as 1 | 2 | 3 | 4) : s))}
                >
                  Back
                </Button>
              )}
            </div>
            <div className="flex items-center gap-2">
              <Button variant="ghost" onClick={() => setWizardOpen(false)}>
                {wizardStep === 4 ? 'Finish Without Publishing' : 'Cancel'}
              </Button>

              {wizardStep === 1 && (
                <Button
                  variant="primary"
                  disabled={!wizWorkspaceId || !wizKind}
                  rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                  onClick={() => setWizardStep(2)}
                >
                  Configure Parameters
                </Button>
              )}

              {wizardStep === 2 && (
                <Button
                  variant="primary"
                  rightIcon={<ArrowRight className="h-3.5 w-3.5" />}
                  onClick={() => {
                    if (!wizName.trim()) {
                      toast.error('Validation error', 'Store name is required');
                      return;
                    }
                    if (selectedDescriptor) {
                      const errs = validateJsonSchemaValue(selectedDescriptor.json_schema, wizParams);
                      if (Object.keys(errs).length > 0) {
                        setWizErrors(errs);
                        toast.error('Invalid connection parameters', 'Please fix highlighted fields.');
                        return;
                      }
                    }
                    setWizardStep(3);
                  }}
                >
                  Review & Test
                </Button>
              )}

              {wizardStep === 3 && (
                <Button
                  variant="primary"
                  loading={createStoreMutation.isPending}
                  onClick={() => createStoreMutation.mutate()}
                >
                  Create Store & Discover Layers
                </Button>
              )}

              {wizardStep === 4 && createdStore && (
                <Button
                  variant="primary"
                  loading={publishMutation.isPending}
                  disabled={selectedNativeCount === 0}
                  onClick={() => publishMutation.mutate(createdStore)}
                >
                  {selectedNativeCount === 1
                    ? 'One-Step Publish (1 Layer)'
                    : `Batch Publish (${selectedNativeCount} Layers)`}
                </Button>
              )}
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Edit Existing Store Dialog */}
      <Dialog open={Boolean(editingStore)} onOpenChange={(o) => !o && setEditingStore(null)}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>Edit Store: {editingStore?.name}</DialogTitle>
            <DialogDescription>
              Update store metadata or connection parameters. Write-only secret fields left blank preserve their encrypted value.
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div>
                <FieldLabel required>Store Name</FieldLabel>
                <Input value={editName} onChange={(e) => setEditName(e.target.value)} />
              </div>
              <div className="flex items-end pb-1">
                <Switch
                  checked={editEnabled}
                  onCheckedChange={setEditEnabled}
                  label="Enabled"
                />
              </div>
            </div>
            <div>
              <FieldLabel>Description</FieldLabel>
              <Textarea value={editDescription} onChange={(e) => setEditDescription(e.target.value)} />
            </div>

            {editDescriptor && (
              <Card>
                <CardHeader className="py-2">
                  <CardTitle className="text-xs">Connection Parameters ({editDescriptor.kind})</CardTitle>
                  <Button
                    size="xs"
                    variant="outline"
                    loading={testConnMutation.isPending}
                    leftIcon={<Play className="h-3 w-3" />}
                    onClick={() => {
                      if (!editingStore) return;
                      testConnMutation.mutate(
                        { kind: editingStore.kind, connection_params: editParams },
                        {
                          onSuccess: (res) => setEditTestResult(res),
                          onError: (err) =>
                            setEditTestResult({
                              ok: false,
                              latency_ms: 0,
                              message: err instanceof Error ? err.message : 'Test failed',
                            }),
                        },
                      );
                    }}
                  >
                    Test Connection
                  </Button>
                </CardHeader>
                <CardContent className="p-3.5 space-y-3">
                  <JsonSchemaForm
                    schema={editDescriptor.json_schema}
                    value={editParams}
                    onChange={setEditParams}
                  />
                  {editTestResult && (
                    <Badge variant={editTestResult.ok ? 'success' : 'destructive'}>
                      {editTestResult.ok
                        ? `OK (${editTestResult.latency_ms.toFixed(1)} ms) — ${editTestResult.message}`
                        : `Failed: ${editTestResult.message}`}
                    </Badge>
                  )}
                </CardContent>
              </Card>
            )}
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setEditingStore(null)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={updateStoreMutation.isPending}
              onClick={() => updateStoreMutation.mutate()}
            >
              Save Store
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Publish Native Layers Dialog for Existing Store */}
      <Dialog open={Boolean(publishStore)} onOpenChange={(o) => !o && setPublishStore(null)}>
        <DialogContent size="xl">
          <DialogHeader>
            <DialogTitle>Publish Native Layers from {publishStore?.name}</DialogTitle>
            <DialogDescription>
              Select unpublished tables, views, or coverages to publish into workspace{' '}
              {publishStore ? wsNameById.get(publishStore.workspace_id) ?? publishStore.workspace_id : ''}.
            </DialogDescription>
          </DialogHeader>
          <DialogBody>{publishStore && renderNativeLayersTable(publishStore)}</DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setPublishStore(null)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={publishMutation.isPending}
              disabled={selectedNativeCount === 0 || !publishStore}
              onClick={() => publishStore && publishMutation.mutate(publishStore)}
            >
              Publish Selected ({selectedNativeCount})
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Delete Store Confirmation */}
      <Dialog open={Boolean(deleteTarget)} onOpenChange={(o) => !o && setDeleteTarget(null)}>
        <DialogContent size="sm">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2 text-status-err">
              <AlertTriangle className="h-4 w-4" />
              Delete Store: {deleteTarget?.name}
            </DialogTitle>
            <DialogDescription>
              Removing this store disconnects it from the catalog. Source data files/databases are never deleted.
            </DialogDescription>
          </DialogHeader>
          <DialogBody>
            <Switch
              checked={deleteCascade}
              onCheckedChange={setDeleteCascade}
              label="Cascade delete published layers"
              description="Also remove all layers referencing this store."
            />
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
              Cancel
            </Button>
            <Button
              variant="destructive"
              loading={deleteStoreMutation.isPending}
              onClick={() =>
                deleteTarget && deleteStoreMutation.mutate({ id: deleteTarget.id, cascade: deleteCascade })
              }
            >
              Delete Store
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
