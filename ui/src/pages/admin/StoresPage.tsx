import React, { useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  Check,
  CheckCircle2,
  Cloud,
  Database,
  Edit3,
  FolderOpen,
  Gauge,
  Globe,
  Grid2x2,
  Image as ImageIcon,
  Layers,
  Play,
  Plus,
  Search,
  ShieldCheck,
  Sparkles,
  Trash2,
  XCircle,
  Zap,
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
  StatCard,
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
import { useStudioLocale, useStudioTr } from '@/pages/studio/studioUtils';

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
        max_connections: {
          type: 'integer',
          title: 'Pool Max Connections',
          default: 16,
          minimum: 1,
          maximum: 256,
        },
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
        timeout_secs: {
          type: 'integer',
          title: 'Request Timeout (s)',
          default: 30,
          minimum: 1,
          maximum: 300,
        },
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

/* -------------------------------------------------------------------------- */
/* Categories & Figma Screen 05 Connector Gallery Taxonomy                    */
/* -------------------------------------------------------------------------- */

const CATEGORY_META: Record<
  StoreCategory,
  { labelEn: string; labelZh: string; icon: React.ReactNode }
> = {
  vector: {
    labelEn: 'Vector',
    labelZh: '矢量',
    icon: <Layers className="h-3.5 w-3.5 text-status-info" />,
  },
  raster: {
    labelEn: 'Raster',
    labelZh: '栅格',
    icon: <ImageIcon className="h-3.5 w-3.5 text-status-ok" />,
  },
  tile: {
    labelEn: 'Pre-Tiled',
    labelZh: '预切片',
    icon: <Grid2x2 className="h-3.5 w-3.5 text-accent" />,
  },
  cascade: {
    labelEn: 'Remote Cascade',
    labelZh: '远程级联',
    icon: <Globe className="h-3.5 w-3.5 text-status-warn" />,
  },
};

type ConnectorGroup = 'database' | 'vector' | 'raster' | 'cloud';

const CONNECTOR_GROUP_ORDER: ConnectorGroup[] = ['database', 'vector', 'raster', 'cloud'];

const CONNECTOR_GROUP_META: Record<
  ConnectorGroup,
  {
    labelEn: string;
    labelZh: string;
    shortLabelEn: string;
    shortLabelZh: string;
    descriptionEn: string;
    descriptionZh: string;
    icon: React.ReactNode;
    iconBoxClass: string;
  }
> = {
  database: {
    labelEn: 'Spatial Databases',
    labelZh: '空间数据库',
    shortLabelEn: 'Database',
    shortLabelZh: '数据库',
    descriptionEn: 'Transactional SQL spatial engines with native ST_AsMVT acceleration.',
    descriptionZh: '支持事务与原生 ST_AsMVT 加速的 SQL 空间数据库引擎。',
    icon: <Database className="h-4 w-4" />,
    iconBoxClass: 'bg-accent-soft text-accent border-accent/25',
  },
  vector: {
    labelEn: 'Vector Datasets',
    labelZh: '矢量数据集',
    shortLabelEn: 'Vector',
    shortLabelZh: '矢量',
    descriptionEn: 'GeoPackage, Shapefile, GeoJSON, and local vector files with spatial indexes.',
    descriptionZh: 'GeoPackage、Shapefile、GeoJSON 及带空间索引的本地矢量文件。',
    icon: <Layers className="h-4 w-4" />,
    iconBoxClass: 'bg-status-info-soft text-status-info border-status-info/25',
  },
  raster: {
    labelEn: 'Raster & Imagery',
    labelZh: '栅格与遥感影像',
    shortLabelEn: 'Raster',
    shortLabelZh: '栅格',
    descriptionEn: 'GeoTIFF / COG pyramids, multi-temporal mosaics, and GDAL extensions.',
    descriptionZh: 'GeoTIFF / COG 金字塔、多时相影像镶嵌及 GDAL 扩展驱动。',
    icon: <ImageIcon className="h-4 w-4" />,
    iconBoxClass: 'bg-status-ok-soft text-status-ok border-status-ok/25',
  },
  cloud: {
    labelEn: 'Cloud-Native & Remote',
    labelZh: '云原生与远程服务',
    shortLabelEn: 'Cloud-Native',
    shortLabelZh: '云原生',
    descriptionEn: 'GeoParquet, FlatGeobuf, PMTiles/MBTiles archives, and upstream OGC Cascade.',
    descriptionZh: 'GeoParquet、FlatGeobuf、PMTiles/MBTiles 瓦片包及上游 OGC 级联。',
    icon: <Cloud className="h-4 w-4" />,
    iconBoxClass: 'bg-status-sync-soft text-status-sync border-status-sync/25',
  },
};

function getConnectorGroup(desc: StoreTypeDescriptor): ConnectorGroup {
  if (desc.kind === 'POSTGIS') return 'database';
  if (
    desc.kind === 'GEOPARQUET' ||
    desc.kind === 'FLATGEOBUF' ||
    desc.kind === 'PMTILES' ||
    desc.kind === 'MBTILES' ||
    desc.kind === 'XYZ' ||
    desc.category === 'tile' ||
    desc.category === 'cascade'
  ) {
    return 'cloud';
  }
  if (desc.category === 'raster') return 'raster';
  return 'vector';
}

function isCloudNativeKind(kind: StoreKind): boolean {
  return (
    kind === 'COG' ||
    kind === 'GEOPARQUET' ||
    kind === 'FLATGEOBUF' ||
    kind === 'PMTILES' ||
    kind === 'MBTILES'
  );
}

const WIZARD_STEPS: Array<{
  step: 1 | 2 | 3 | 4;
  titleEn: string;
  titleZh: string;
  subtitleEn: string;
  subtitleZh: string;
}> = [
  {
    step: 1,
    titleEn: '1. Select Source Type',
    titleZh: '1. 选择数据源类型',
    subtitleEn: 'Workspace & driver connector',
    subtitleZh: '工作区与驱动连接器',
  },
  {
    step: 2,
    titleEn: '2. Connection Params',
    titleZh: '2. 填写连接参数',
    subtitleEn: 'Path, database & credentials',
    subtitleZh: '路径、数据库与凭据',
  },
  {
    step: 3,
    titleEn: '3. Test & Create Store',
    titleZh: '3. 测速并创建存储',
    subtitleEn: 'Connectivity check & register',
    subtitleZh: '连通性校验与注册',
  },
  {
    step: 4,
    titleEn: '4. Publish Layers',
    titleZh: '4. 批量发布图层',
    subtitleEn: 'One-click OGC layer publishing',
    subtitleZh: '一键发布为 OGC 图层',
  },
];

interface NativeSelectionConfig {
  selected: boolean;
  publishedName: string;
  declaredSrs: string;
  defaultStyleId: string;
  tileCacheEnabled: boolean;
}

type PageViewMode = 'stores' | 'wizard';

export function StoresPage() {
  const tr = useStudioTr();
  const isZh = useStudioLocale() === 'zh-CN';
  const { '*': routeRest } = useParams();
  const navigate = useNavigate();
  const platform = usePlatform();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const setSelectedEntity = useWorkbenchStore((s) => s.setSelectedEntity);

  const [pageMode, setPageMode] = useState<PageViewMode>('stores');
  const [search, setSearch] = useState('');
  const [workspaceFilter, setWorkspaceFilter] = useState<string>('ALL');
  const [categoryFilter, setCategoryFilter] = useState<string>('ALL');

  // Connector Gallery filters (shared across Quick-Start Gallery & Wizard Step 1)
  const [galleryGroup, setGalleryGroup] = useState<'ALL' | ConnectorGroup>('ALL');
  const [gallerySearch, setGallerySearch] = useState('');

  // Per-store quick connection latency probe results
  const [storeLatencyMap, setStoreLatencyMap] = useState<Record<string, ConnectionTestResult>>({});
  const [probingStoreId, setProbingStoreId] = useState<string | null>(null);

  // 4-Step Wizard state (Steps 1 -> 4)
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
  const [nativeSearch, setNativeSearch] = useState('');
  const [batchDefaultStyle, setBatchDefaultStyle] = useState('__auto__');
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

  const selectedWorkspace = useMemo(
    () => workspaces.find((w) => w.id === wizWorkspaceId) ?? null,
    [workspaces, wizWorkspaceId],
  );

  // Auto-select default workspace when wizard workspace is empty
  useEffect(() => {
    if (!wizWorkspaceId && workspaces.length > 0) {
      const def = workspaces.find((w) => w.is_default) ?? workspaces[0];
      if (def) setWizWorkspaceId(def.id);
    }
  }, [workspaces, wizWorkspaceId]);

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
      if (!wizKind) throw new Error(tr('Select store kind', '请选择数据存储类型'));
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
      toast.success(tr('Data store created', '数据存储已创建'), `${store.name} (${store.kind})`);
      setCreatedStore(store);
      if (testResult) {
        setStoreLatencyMap((prev) => ({ ...prev, [store.id]: testResult }));
      }
      invalidateStoresAndLayers();
      setWizardStep(4);
      await loadNativeLayersForStore(store);
    },
  });

  const updateStoreMutation = useMutation({
    mutationFn: () => {
      if (!editingStore) throw new Error(tr('No store selected', '未选择数据存储'));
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
      toast.success(tr('Store updated', '数据存储已更新'), st.name);
      if (editTestResult) {
        setStoreLatencyMap((prev) => ({ ...prev, [st.id]: editTestResult }));
      }
      invalidateStoresAndLayers();
      setEditingStore(null);
    },
  });

  const deleteStoreMutation = useMutation({
    mutationFn: ({ id, cascade }: { id: string; cascade: boolean }) =>
      apiClient.stores.delete(id, cascade),
    onSuccess: () => {
      toast.success(tr('Store deleted', '数据存储已删除'), deleteTarget?.name);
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
        throw new Error(
          tr('Select at least one native layer to publish', '请至少选择一个原生图层进行发布'),
        );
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
        tr('Layers published', '图层已发布'),
        tr(
          `Published ${published.length} layer(s) successfully.`,
          `已成功发布 ${published.length} 个图层。`,
        ),
      );
      invalidateStoresAndLayers();
      setPublishStore(null);
      setPageMode('stores');
    },
  });

  const loadNativeLayersForStore = async (store: Store) => {
    setLoadingNative(true);
    setNativeSearch('');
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

  const resetWizardState = (preselect?: StoreTypeDescriptor) => {
    const defaultWs = workspaces.find((w) => w.is_default) ?? workspaces[0];
    setWizWorkspaceId(defaultWs?.id ?? '');
    setWizDescription('');
    setWizEnabled(true);
    setWizErrors({});
    setTestResult(null);
    setCreatedStore(null);
    setNativeLayers([]);
    setNativeConfigs({});
    setNativeSearch('');
    setBatchDefaultStyle('__auto__');

    if (preselect && preselect.available) {
      setWizKind(preselect.kind);
      setWizParams(buildDefaultValuesFromSchema(preselect.json_schema));
      setWizName(`${preselect.kind.toLowerCase()}_store`);
      setWizardStep(defaultWs ? 2 : 1);
    } else {
      setWizKind(null);
      setWizParams({});
      setWizName('');
      setWizardStep(1);
    }
  };

  const openWizard = (preselect?: StoreTypeDescriptor) => {
    if (preselect && !preselect.available) {
      toast.warning(
        tr(`${preselect.name} unavailable`, `${preselect.name} 暂不可用`),
        preselect.requires_feature
          ? tr(
              `Rebuild server with Cargo feature "${preselect.requires_feature}" to enable this store.`,
              `请使用 Cargo 特性 "${preselect.requires_feature}" 重新编译服务端以启用此存储。`,
            )
          : tr('Driver unavailable in current build.', '当前构建版本暂未启用该驱动。'),
      );
      return;
    }
    resetWizardState(preselect);
    setPageMode('wizard');
  };

  const handleSelectKind = (desc: StoreTypeDescriptor) => {
    if (!desc.available) {
      toast.warning(
        tr(`${desc.name} unavailable`, `${desc.name} 暂不可用`),
        desc.requires_feature
          ? tr(
              `Rebuild server with Cargo feature "${desc.requires_feature}" to enable this store.`,
              `请使用 Cargo 特性 "${desc.requires_feature}" 重新编译服务端以启用此存储。`,
            )
          : tr('Driver unavailable in current build.', '当前构建版本暂未启用该驱动。'),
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

  const handleQuickProbeStore = (st: Store) => {
    setProbingStoreId(st.id);
    testConnMutation.mutate(
      { kind: st.kind, connection_params: st.connection_params },
      {
        onSuccess: (res) => {
          setStoreLatencyMap((prev) => ({ ...prev, [st.id]: res }));
          if (res.ok) {
            toast.success(
              tr(`${st.name} connected`, `${st.name} 连接成功`),
              `${res.latency_ms.toFixed(1)} ms — ${res.message}`,
            );
          } else {
            toast.error(
              tr(`${st.name} connection failed`, `${st.name} 连接失败`),
              res.message,
            );
          }
          setProbingStoreId(null);
        },
        onError: (err) => {
          const fallback: ConnectionTestResult = {
            ok: false,
            latency_ms: 0,
            message: err instanceof Error ? err.message : tr('Connection failed', '连接失败'),
          };
          setStoreLatencyMap((prev) => ({ ...prev, [st.id]: fallback }));
          setProbingStoreId(null);
        },
      },
    );
  };

  const openEditStore = (store: Store) => {
    setEditingStore(store);
    setEditName(store.name);
    setEditDescription(store.description ?? '');
    setEditEnabled(store.enabled);
    setEditParams({ ...store.connection_params });
    setEditTestResult(storeLatencyMap[store.id] ?? null);
  };

  const openPublishForExisting = async (store: Store) => {
    setPublishStore(store);
    setNativeLayers([]);
    setNativeConfigs({});
    setBatchDefaultStyle('__auto__');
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

  const kpiStats = useMemo(() => {
    const enabledCount = stores.filter((s) => s.enabled).length;
    const healthyCount = stores.filter((s) => s.health_status === 'healthy').length;
    const issueCount = stores.filter(
      (s) => s.health_status === 'degraded' || s.health_status === 'error',
    ).length;
    const availableDrivers = storeTypes.filter((t) => t.available).length;
    const linkedWs = new Set(stores.map((s) => s.workspace_id)).size;
    return { enabledCount, healthyCount, issueCount, availableDrivers, linkedWs };
  }, [stores, storeTypes]);

  const filteredConnectorGroups = useMemo(() => {
    const q = gallerySearch.trim().toLowerCase();
    return CONNECTOR_GROUP_ORDER.filter(
      (grp) => galleryGroup === 'ALL' || galleryGroup === grp,
    )
      .map((grp) => {
        const items = storeTypes.filter((desc) => {
          if (getConnectorGroup(desc) !== grp) return false;
          if (!q) return true;
          return (
            desc.name.toLowerCase().includes(q) ||
            desc.kind.toLowerCase().includes(q) ||
            desc.description.toLowerCase().includes(q)
          );
        });
        return { group: grp, items };
      })
      .filter((section) => section.items.length > 0);
  }, [storeTypes, galleryGroup, gallerySearch]);

  const connectorGroupCounts = useMemo(() => {
    const counts: Record<ConnectorGroup, number> = {
      database: 0,
      vector: 0,
      raster: 0,
      cloud: 0,
    };
    for (const desc of storeTypes) {
      counts[getConnectorGroup(desc)] += 1;
    }
    return counts;
  }, [storeTypes]);

  const columns = useMemo<ColumnDef<Store, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: tr('Store Name', '存储名称'),
        cell: ({ row }) => {
          const st = row.original;
          const cat = CATEGORY_META[st.category];
          return (
            <div className="flex items-center gap-2.5 min-w-0">
              <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-border-subtle bg-bg-panel">
                {cat.icon}
              </div>
              <span className="font-medium text-sm text-text-primary truncate">{st.name}</span>
            </div>
          );
        },
      },
      {
        accessorKey: 'workspace_id',
        header: tr('Workspace', '所属工作区'),
        cell: ({ row }) => (
          <Badge variant="outline">
            {row.original.workspace_name ??
              wsNameById.get(row.original.workspace_id) ??
              row.original.workspace_id}
          </Badge>
        ),
      },
      {
        accessorKey: 'kind',
        header: tr('Driver', '驱动类型'),
        cell: ({ row }) => {
          const catMeta = CATEGORY_META[row.original.category];
          return (
            <div className="flex items-center gap-2">
              <Badge variant="secondary">{row.original.kind}</Badge>
              <span className="text-xs text-text-muted">
                {catMeta ? tr(catMeta.labelEn, catMeta.labelZh) : row.original.category}
              </span>
            </div>
          );
        },
      },
      {
        accessorKey: 'enabled',
        header: tr('Status', '状态'),
        cell: ({ row }) => (
          <StatusPill
            enabled={row.original.enabled}
            trueLabel={tr('Enabled', '已启用')}
            falseLabel={tr('Disabled', '已停用')}
          />
        ),
      },
      {
        accessorKey: 'health_status',
        header: tr('Health', '连通健康度'),
        cell: ({ row }) => {
          const st = row.original;
          const probe = storeLatencyMap[st.id];
          const h = st.health_status ?? 'unknown';
          const variant =
            h === 'healthy'
              ? 'success'
              : h === 'degraded'
                ? 'warning'
                : h === 'error'
                  ? 'destructive'
                  : 'secondary';
          const healthLabel =
            h === 'healthy'
              ? tr('Healthy', '正常')
              : h === 'degraded'
                ? tr('Degraded', '降级')
                : h === 'error'
                  ? tr('Error', '异常')
                  : tr('Unknown', '未知');
          return (
            <div className="flex items-center gap-1.5">
              <Badge variant={variant} dot>
                {healthLabel}
              </Badge>
              {probe && (
                <Badge
                  variant={probe.ok ? 'success' : 'destructive'}
                  className="tabular-nums"
                  title={probe.message}
                >
                  {probe.ok ? `${probe.latency_ms.toFixed(1)} ms` : tr('Error', '异常')}
                </Badge>
              )}
            </div>
          );
        },
      },
      {
        accessorKey: 'updated_at',
        header: tr('Updated', '更新时间'),
        cell: ({ row }) => (
          <span className="text-xs text-text-muted">
            {formatTimestamp(row.original.updated_at)}
          </span>
        ),
      },
      {
        id: 'actions',
        header: tr('Actions', '操作'),
        enableSorting: false,
        cell: ({ row }) => {
          const st = row.original;
          const isProbing = probingStoreId === st.id && testConnMutation.isPending;
          return (
            <div className="flex items-center gap-1.5" onClick={(e) => e.stopPropagation()}>
              <Button
                size="xs"
                variant="outline"
                loading={isProbing}
                leftIcon={<Zap className="h-3.5 w-3.5 text-status-ok" />}
                onClick={() => handleQuickProbeStore(st)}
                title={tr('Test connection latency', '测试连接延迟')}
              >
                {tr('Test', '测速')}
              </Button>
              <Button
                size="xs"
                variant="subtle"
                leftIcon={<Layers className="h-3.5 w-3.5" />}
                onClick={() => void openPublishForExisting(st)}
              >
                {tr('Publish', '发布图层')}
              </Button>
              <Button
                size="xs"
                variant="ghost"
                onClick={() => openEditStore(st)}
                title={tr('Edit store', '编辑存储')}
              >
                <Edit3 className="h-3.5 w-3.5" />
              </Button>
              <Button
                size="xs"
                variant="ghost"
                className="text-status-err hover:text-status-err"
                onClick={() => {
                  setDeleteTarget(st);
                  setDeleteCascade(false);
                }}
                title={tr('Delete store', '删除存储')}
              >
                <Trash2 className="h-3.5 w-3.5" />
              </Button>
            </div>
          );
        },
      },
    ],
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [wsNameById, storeLatencyMap, probingStoreId, testConnMutation.isPending, tr],
  );

  const selectedNativeCount = useMemo(
    () => Object.values(nativeConfigs).filter((c) => c.selected).length,
    [nativeConfigs],
  );

  const publishedNativeCount = useMemo(
    () => nativeLayers.filter((nl) => nl.already_published).length,
    [nativeLayers],
  );

  const filteredNativeLayers = useMemo(() => {
    const q = nativeSearch.trim().toLowerCase();
    if (!q) return nativeLayers;
    return nativeLayers.filter(
      (nl) =>
        nl.native_name.toLowerCase().includes(q) ||
        nl.kind.toLowerCase().includes(q) ||
        (nl.geometry_type ?? '').toLowerCase().includes(q),
    );
  }, [nativeLayers, nativeSearch]);

  const applyBatchStyleToSelected = (styleValue: string) => {
    setBatchDefaultStyle(styleValue);
    const resolved = styleValue === '__auto__' ? '' : styleValue;
    setNativeConfigs((prev) => {
      const next = { ...prev };
      for (const key of Object.keys(next)) {
        const cur = next[key];
        if (cur?.selected) {
          next[key] = { ...cur, defaultStyleId: resolved };
        }
      }
      return next;
    });
  };

  const applyBatchCacheToSelected = (enabled: boolean) => {
    setNativeConfigs((prev) => {
      const next = { ...prev };
      for (const key of Object.keys(next)) {
        const cur = next[key];
        if (cur?.selected) {
          next[key] = { ...cur, tileCacheEnabled: enabled };
        }
      }
      return next;
    });
  };

  const renderConnectorGallery = (mode: 'quick-launch' | 'wizard-select') => (
    <div className="space-y-5">
      {/* Category Tabs + Search */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-1">
          <Button
            size="sm"
            variant={galleryGroup === 'ALL' ? 'primary' : 'ghost'}
            onClick={() => setGalleryGroup('ALL')}
          >
            {tr('All', '全部')} ({storeTypes.length})
          </Button>
          {CONNECTOR_GROUP_ORDER.map((grp) => {
            const meta = CONNECTOR_GROUP_META[grp];
            return (
              <Button
                key={grp}
                size="sm"
                variant={galleryGroup === grp ? 'primary' : 'ghost'}
                onClick={() => setGalleryGroup(grp)}
              >
                {tr(meta.shortLabelEn, meta.shortLabelZh)} ({connectorGroupCounts[grp]})
              </Button>
            );
          })}
        </div>
        <div className="w-64">
          <Input
            leftIcon={<Search className="h-4 w-4" />}
            placeholder={tr('Filter connectors or formats...', '筛选连接器或格式...')}
            value={gallerySearch}
            clearable
            onClear={() => setGallerySearch('')}
            onChange={(e) => setGallerySearch(e.target.value)}
          />
        </div>
      </div>

      {filteredConnectorGroups.length === 0 ? (
        <div className="rounded-xl border border-border-subtle bg-bg-panel/50 p-10 text-center text-sm text-text-muted">
          {tr(
            `No connectors match "${gallerySearch}". Try clearing the search filter.`,
            `没有匹配「${gallerySearch}」的连接器，请尝试清空搜索关键词。`,
          )}
        </div>
      ) : (
        <div className="space-y-6">
          {filteredConnectorGroups.map(({ group, items }) => {
            const meta = CONNECTOR_GROUP_META[group];
            return (
              <div key={group} className="space-y-3">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-3 min-w-0">
                    <div
                      className={cn(
                        'flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border',
                        meta.iconBoxClass,
                      )}
                    >
                      {meta.icon}
                    </div>
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <h3 className="text-sm font-semibold text-text-primary">
                          {tr(meta.labelEn, meta.labelZh)}
                        </h3>
                        <Badge variant="secondary">{items.length}</Badge>
                      </div>
                      <p className="text-xs text-text-muted truncate mt-0.5">
                        {tr(meta.descriptionEn, meta.descriptionZh)}
                      </p>
                    </div>
                  </div>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 gap-4">
                  {items.map((desc) => {
                    const isSelected = mode === 'wizard-select' && wizKind === desc.kind;
                    const cloudNative = isCloudNativeKind(desc.kind);
                    return (
                      <button
                        key={desc.kind}
                        type="button"
                        onClick={() =>
                          mode === 'quick-launch' ? openWizard(desc) : handleSelectKind(desc)
                        }
                        className={cn(
                          'group relative flex flex-col items-start rounded-xl border p-4 text-left transition-all cursor-pointer',
                          isSelected
                            ? 'border-accent bg-accent-soft/25 ring-1 ring-accent/40 shadow-xs'
                            : 'border-border-subtle bg-bg-surface hover:border-border-strong hover:bg-bg-hover/40',
                          !desc.available && 'opacity-60',
                        )}
                      >
                        {isSelected && (
                          <span className="absolute right-3 top-3 flex h-5 w-5 items-center justify-center rounded-full bg-accent text-text-inverse shadow-xs">
                            <Check className="h-3.5 w-3.5" />
                          </span>
                        )}

                        <div className="flex w-full items-start gap-3 pr-6">
                          <div
                            className={cn(
                              'flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border',
                              meta.iconBoxClass,
                            )}
                          >
                            {CATEGORY_META[desc.category].icon}
                          </div>
                          <div className="min-w-0">
                            <div className="text-sm font-semibold text-text-primary leading-snug">
                              {desc.name}
                            </div>
                            <div className="mt-1.5">
                              <Badge
                                variant={desc.available ? 'outline' : 'warning'}
                                className="font-mono"
                              >
                                {desc.available ? desc.kind : desc.requires_feature ?? 'OFF'}
                              </Badge>
                            </div>
                          </div>
                        </div>

                        <p className="mt-3 text-xs text-text-secondary line-clamp-2 leading-relaxed">
                          {desc.description}
                        </p>

                        <div className="mt-3.5 flex flex-wrap items-center gap-1.5 pt-2.5 border-t border-border-subtle/70 w-full">
                          {desc.supports_transactions && (
                            <Badge variant="success">WFS-T</Badge>
                          )}
                          {desc.supports_native_mvt && (
                            <Badge variant="info">{tr('Native MVT', '原生 MVT')}</Badge>
                          )}
                          {cloudNative && (
                            <Badge variant="sync">{tr('Cloud-Native', '云原生')}</Badge>
                          )}
                          {desc.category === 'cascade' && (
                            <Badge variant="warning">{tr('OGC Cascade', 'OGC 级联')}</Badge>
                          )}
                          {mode === 'quick-launch' && desc.available && (
                            <span className="ml-auto inline-flex items-center gap-1 text-xs font-medium text-accent opacity-0 group-hover:opacity-100 transition-opacity">
                              {tr('Connect', '立即接入')}
                              <ArrowRight className="h-3.5 w-3.5" />
                            </span>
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
    </div>
  );

  const renderNativeLayersPanel = (targetStore: Store) => (
    <div className="space-y-3.5">
      {/* Discovery Summary & Quick Actions */}
      <div className="rounded-xl border border-border-subtle bg-bg-panel/70 p-3.5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="flex flex-wrap items-center gap-2 text-xs text-text-secondary">
            <span>
              {isZh ? (
                <>
                  已在{' '}
                  <code className="font-mono font-semibold text-accent">{targetStore.name}</code>{' '}
                  中发现{' '}
                  <strong className="text-text-primary tabular-nums">{nativeLayers.length}</strong>{' '}
                  个原生数据集
                </>
              ) : (
                <>
                  Discovered{' '}
                  <strong className="text-text-primary tabular-nums">{nativeLayers.length}</strong>{' '}
                  native dataset(s) in{' '}
                  <code className="font-mono font-semibold text-accent">{targetStore.name}</code>
                </>
              )}
            </span>
            <Badge variant="default" dot className="tabular-nums">
              {tr(`${selectedNativeCount} selected`, `已选 ${selectedNativeCount} 项`)}
            </Badge>
            {publishedNativeCount > 0 && (
              <Badge variant="info" className="tabular-nums">
                {tr(
                  `${publishedNativeCount} already published`,
                  `已发布 ${publishedNativeCount} 项`,
                )}
              </Badge>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              size="xs"
              variant="outline"
              onClick={() =>
                setNativeConfigs((prev) => {
                  const next = { ...prev };
                  for (const nl of nativeLayers) {
                    const cur = next[nl.native_name];
                    if (cur) next[nl.native_name] = { ...cur, selected: !nl.already_published };
                  }
                  return next;
                })
              }
            >
              {tr('Unpublished Only', '仅选未发布')}
            </Button>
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
              {tr('Select All', '全选')}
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
              {tr('Clear', '清空')}
            </Button>
            <RefreshButton
              loading={loadingNative}
              label={tr('Rescan', '重新扫描')}
              onClick={() => void loadNativeLayersForStore(targetStore)}
            />
          </div>
        </div>

        {/* Batch Filter & Defaults Bar */}
        <div className="flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-border-subtle">
          <div className="w-64">
            <Input
              leftIcon={<Search className="h-4 w-4" />}
              placeholder={tr('Filter native datasets...', '筛选原生数据集...')}
              value={nativeSearch}
              clearable
              onClear={() => setNativeSearch('')}
              onChange={(e) => setNativeSearch(e.target.value)}
            />
          </div>
          <div className="flex flex-wrap items-center gap-2.5 text-sm">
            <span className="text-xs font-medium text-text-muted">
              {tr('Batch apply to selected:', '批量应用到已选项：')}
            </span>
            <div className="w-48">
              <Select
                size="sm"
                value={batchDefaultStyle}
                onValueChange={applyBatchStyleToSelected}
                options={[
                  { value: '__auto__', label: tr('Auto default style', '自动匹配默认样式') },
                  ...styles.map((s) => ({ value: s.id, label: s.name })),
                ]}
              />
            </div>
            <Button
              size="xs"
              variant="outline"
              disabled={selectedNativeCount === 0}
              onClick={() => applyBatchCacheToSelected(true)}
            >
              {tr('Enable Tile Cache', '开启瓦片缓存')}
            </Button>
            <Button
              size="xs"
              variant="ghost"
              disabled={selectedNativeCount === 0}
              onClick={() => applyBatchCacheToSelected(false)}
            >
              {tr('Disable Cache', '关闭缓存')}
            </Button>
          </div>
        </div>
      </div>

      {/* Native Layers Batch Table */}
      <div className="max-h-[400px] overflow-auto rounded-xl border border-border-subtle bg-bg-surface shadow-xs">
        <table className="w-full border-collapse text-left text-sm">
          <thead className="sticky top-0 z-10 bg-bg-panel border-b border-border-default text-xs font-semibold text-text-muted">
            <tr>
              <th className="px-3.5 py-3 w-12">{tr('Publish', '发布')}</th>
              <th className="px-3.5 py-3">{tr('Native Dataset', '原生数据集')}</th>
              <th className="px-3.5 py-3">{tr('Published Name', '发布图层名')}</th>
              <th className="px-3.5 py-3">{tr('Declared SRS', '声明坐标系')}</th>
              <th className="px-3.5 py-3">{tr('Default Style', '默认样式')}</th>
              <th className="px-3.5 py-3 text-center">{tr('Tile Cache', '瓦片缓存')}</th>
            </tr>
          </thead>
          <tbody>
            {loadingNative ? (
              <tr>
                <td colSpan={6} className="py-10 text-center text-sm text-text-muted">
                  {tr('Scanning native layers in data store...', '正在扫描数据存储中的原生图层...')}
                </td>
              </tr>
            ) : filteredNativeLayers.length === 0 ? (
              <tr>
                <td colSpan={6} className="py-10 text-center text-sm text-text-muted">
                  {nativeLayers.length === 0
                    ? tr(
                        'No native layers returned by this store. You can also configure layers manually in Layer Management.',
                        '该存储暂未返回原生图层，您也可以在「图层管理」页面手动配置。',
                      )
                    : tr(
                        'No native datasets match the current search filter.',
                        '没有符合当前搜索条件的原生数据集。',
                      )}
                </td>
              </tr>
            ) : (
              filteredNativeLayers.map((nl) => {
                const cfg = nativeConfigs[nl.native_name] ?? {
                  selected: false,
                  publishedName: nl.native_name,
                  declaredSrs: nl.native_srs || 'EPSG:4326',
                  defaultStyleId: '',
                  tileCacheEnabled: false,
                };
                return (
                  <tr
                    key={nl.native_name}
                    className={cn(
                      'border-b border-border-subtle/70 transition-colors',
                      cfg.selected ? 'bg-accent-soft/15 hover:bg-accent-soft/25' : 'hover:bg-bg-hover/50',
                    )}
                  >
                    <td className="px-3.5 py-2.5">
                      <input
                        type="checkbox"
                        checked={cfg.selected}
                        onChange={(e) =>
                          setNativeConfigs((prev) => ({
                            ...prev,
                            [nl.native_name]: { ...cfg, selected: e.target.checked },
                          }))
                        }
                        className="accent-accent cursor-pointer h-4 w-4"
                      />
                    </td>
                    <td className="px-3.5 py-2.5">
                      <div className="font-mono text-sm font-medium text-text-primary">{nl.native_name}</div>
                      <div className="flex flex-wrap items-center gap-2 mt-1 text-xs text-text-muted">
                        <Badge variant="outline">{nl.kind}</Badge>
                        {nl.geometry_type && <span>{nl.geometry_type}</span>}
                        {nl.feature_count_estimate !== undefined && (
                          <span className="tabular-nums">
                            {tr(
                              `~${nl.feature_count_estimate.toLocaleString()} features`,
                              `约 ${nl.feature_count_estimate.toLocaleString()} 个要素`,
                            )}
                          </span>
                        )}
                        {nl.already_published && (
                          <Badge variant="info">{tr('Published', '已发布')}</Badge>
                        )}
                      </div>
                    </td>
                    <td className="px-3 py-2">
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
                    <td className="px-3 py-2 w-36">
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
                    <td className="px-3 py-2 w-44">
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
                          { value: '__auto__', label: tr('Auto default style', '自动匹配默认样式') },
                          ...styles.map((s) => ({ value: s.id, label: s.name })),
                        ]}
                      />
                    </td>
                    <td className="px-3 py-2 text-center">
                      <input
                        type="checkbox"
                        checked={cfg.tileCacheEnabled}
                        onChange={(e) =>
                          setNativeConfigs((prev) => ({
                            ...prev,
                            [nl.native_name]: { ...cfg, tileCacheEnabled: e.target.checked },
                          }))
                        }
                        className="accent-accent cursor-pointer h-3.5 w-3.5"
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
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title={tr('Data Stores & Publishing Wizard', '数据存储与发布向导')}
        subtitle={tr(
          'Connect PostGIS spatial databases, GeoPackage, Shapefile, GeoParquet, COG imagery, PMTiles archives, or remote OGC cascades with a 4-step publishing wizard.',
          '连接 PostGIS 空间数据库、GeoPackage、Shapefile、GeoParquet、COG 影像、PMTiles 瓦片包或远程 OGC 级联服务，支持四步向导一键建层。',
        )}
        icon={<Database className="h-5 w-5" />}
        badge={
          <Badge variant="secondary">
            {tr(`${stores.length} stores`, `共 ${stores.length} 个存储`)}
          </Badge>
        }
        actions={
          <>
            <Button
              size="md"
              variant="outline"
              leftIcon={<FolderOpen className="h-4 w-4" />}
              onClick={() => navigate('/import')}
            >
              {tr('Quick Import Local Files', '快速导入本地文件')}
            </Button>
            <RefreshButton
              loading={storesQuery.isFetching}
              onClick={invalidateStoresAndLayers}
              label={tr('Refresh', '刷新')}
            />
            {pageMode === 'wizard' ? (
              <Button
                size="md"
                variant="secondary"
                leftIcon={<ArrowLeft className="h-4 w-4" />}
                onClick={() => setPageMode('stores')}
              >
                {tr('Back to Stores', '返回存储列表')}
              </Button>
            ) : (
              <Button
                size="md"
                variant="primary"
                leftIcon={<Plus className="h-4 w-4" />}
                onClick={() => openWizard()}
              >
                {tr('New Data Store', '新建数据存储')}
              </Button>
            )}
          </>
        }
      />

      <div className="flex-1 overflow-y-auto">
        <div className="max-w-7xl mx-auto p-6 space-y-6">
          {/* Top KPI Strip */}
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-5">
            <StatCard
              label={tr('Registered Stores', '已注册数据存储')}
              value={stores.length}
              sublabel={tr(
                `${kpiStats.enabledCount} active · ${stores.length - kpiStats.enabledCount} disabled`,
                `${kpiStats.enabledCount} 个运行中 · ${stores.length - kpiStats.enabledCount} 个已停用`,
              )}
              icon={<Database className="h-5 w-5" />}
              tone="accent"
            />
            <StatCard
              label={tr('Healthy Connections', '健康连接数')}
              value={kpiStats.healthyCount}
              sublabel={
                kpiStats.issueCount > 0
                  ? tr(
                      `${kpiStats.issueCount} degraded or error`,
                      `${kpiStats.issueCount} 个连接存在降级或异常`,
                    )
                  : tr('All connections healthy', '当前全部连接状态正常')
              }
              icon={<CheckCircle2 className="h-5 w-5" />}
              tone={kpiStats.issueCount > 0 ? 'warn' : 'ok'}
            />
            <StatCard
              label={tr('Available Drivers', '可用空间驱动')}
              value={`${kpiStats.availableDrivers}/${storeTypes.length}`}
              sublabel={tr(
                'Database · Vector · Raster · Cloud-Native',
                '数据库 · 矢量 · 遥感栅格 · 云原生',
              )}
              icon={<Cloud className="h-5 w-5" />}
              tone="info"
            />
            <StatCard
              label={tr('Linked Workspaces', '覆盖工作区')}
              value={kpiStats.linkedWs}
              sublabel={tr(
                `Across ${workspaces.length} total workspaces`,
                `分布于共 ${workspaces.length} 个工作区`,
              )}
              icon={<Sparkles className="h-5 w-5" />}
              tone="sync"
            />
          </div>

          {/* Studio View Switcher */}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="inline-flex items-center gap-1 rounded-xl border border-border-subtle bg-bg-panel p-1">
              <Button
                size="md"
                variant={pageMode === 'stores' ? 'primary' : 'ghost'}
                leftIcon={<Database className="h-4 w-4" />}
                onClick={() => setPageMode('stores')}
              >
                {tr(`Registered Stores (${stores.length})`, `已注册数据存储 (${stores.length})`)}
              </Button>
              <Button
                size="md"
                variant={pageMode === 'wizard' ? 'primary' : 'ghost'}
                leftIcon={<Sparkles className="h-4 w-4" />}
                onClick={() => {
                  if (pageMode !== 'wizard') {
                    openWizard();
                  }
                }}
              >
                {tr('4-Step Wizard & Driver Gallery', '四步连接向导与驱动市场')}
              </Button>
            </div>
            {pageMode === 'stores' && (
              <span className="text-sm text-text-secondary">
                {tr(
                  'Tip: Click any driver card below to launch the 4-step connection wizard.',
                  '提示：点击下方任意驱动卡片即可直接进入四步连接向导。',
                )}
              </span>
            )}
          </div>

          {/* MODE A: Registered Stores + Quick-Launch Connector Gallery */}
          {pageMode === 'stores' && (
            <div className="space-y-6">
              <Card>
                <CardHeader className="flex-wrap gap-3">
                  <div className="flex flex-wrap items-center gap-3 flex-1 min-w-0">
                    <div className="w-72">
                      <Input
                        leftIcon={<Search className="h-4 w-4" />}
                        placeholder={tr(
                          'Search store name, workspace, or driver...',
                          '搜索存储名称、工作区或驱动类型...',
                        )}
                        value={search}
                        clearable
                        onClear={() => setSearch('')}
                        onChange={(e) => setSearch(e.target.value)}
                      />
                    </div>
                    <div className="w-52">
                      <Select
                        value={workspaceFilter}
                        onValueChange={setWorkspaceFilter}
                        options={[
                          { value: 'ALL', label: tr('All Workspaces', '全部工作区') },
                          ...workspaces.map((w) => ({ value: w.id, label: w.name })),
                        ]}
                      />
                    </div>
                  </div>
                  <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-1">
                    {(['ALL', 'vector', 'raster', 'tile', 'cascade'] as const).map((cat) => (
                      <Button
                        key={cat}
                        size="xs"
                        variant={categoryFilter === cat ? 'primary' : 'ghost'}
                        onClick={() => setCategoryFilter(cat)}
                      >
                        {cat === 'ALL'
                          ? tr('All', '全部')
                          : tr(CATEGORY_META[cat].labelEn, CATEGORY_META[cat].labelZh)}
                      </Button>
                    ))}
                  </div>
                </CardHeader>

                <CardContent className="p-0">
                  {!storesQuery.isLoading && stores.length === 0 ? (
                    <div className="flex flex-col items-center justify-center py-12 px-6 text-center space-y-4">
                      <div className="flex h-14 w-14 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                        <Database className="h-7 w-7" />
                      </div>
                      <div className="space-y-1.5">
                        <h3 className="text-base font-semibold text-text-primary">
                          {tr('No Data Stores Configured', '还没有配置任何数据存储')}
                        </h3>
                        <p className="text-sm text-text-secondary max-w-lg leading-relaxed">
                          {tr(
                            'Drag local spatial files into the Import Center for instant publishing, or launch the 4-step wizard to connect PostGIS databases and remote OGC services.',
                            '您可以直接把本地空间文件拖入导入中心自动建层，或通过四步连接向导接入 PostGIS 空间数据库与远程 OGC 服务。',
                          )}
                        </p>
                      </div>
                      <div className="flex flex-wrap items-center justify-center gap-3 pt-1">
                        <Button
                          size="md"
                          variant="primary"
                          leftIcon={<FolderOpen className="h-4 w-4" />}
                          onClick={() => navigate('/import')}
                        >
                          {tr('Quick Import Local Files', '一键导入本地文件')}
                        </Button>
                        <Button
                          size="md"
                          variant="secondary"
                          leftIcon={<Plus className="h-4 w-4" />}
                          onClick={() => openWizard()}
                        >
                          {tr('Launch Connection Wizard', '启动存储连接向导')}
                        </Button>
                      </div>
                    </div>
                  ) : (
                    <DataTable
                      data={filteredStores}
                      columns={columns}
                      loading={storesQuery.isLoading}
                      maxHeight={400}
                      className="border-0 rounded-none rounded-b-xl"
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
                      emptyMessage={tr(
                        'No data stores match the current filter. Clear the search or create a connection from the driver gallery below.',
                        '当前筛选条件下暂无数据存储，请清空搜索词或从下方驱动市场新建连接。',
                      )}
                    />
                  )}
                </CardContent>
              </Card>

              {/* Quick-Start Connector Gallery */}
              <Card>
                <CardHeader>
                  <div className="flex items-center gap-3">
                    <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-accent-soft text-accent border border-accent/20">
                      <Sparkles className="h-5 w-5" />
                    </div>
                    <div>
                      <CardTitle>{tr('Spatial Data Source Drivers', '空间数据源驱动库')}</CardTitle>
                      <p className="text-xs text-text-secondary mt-0.5">
                        {tr(
                          'Pure-Rust native drivers covering spatial databases, vector files, raster imagery, and cloud-native formats. Click any card to connect.',
                          '纯 Rust 原生驱动，涵盖空间数据库、矢量文件、遥感影像与云原生格式，点击任意卡片即可立即接入。',
                        )}
                      </p>
                    </div>
                  </div>
                  <Badge variant="outline">
                    {tr(`${kpiStats.availableDrivers} drivers ready`, `${kpiStats.availableDrivers} 个驱动就绪`)}
                  </Badge>
                </CardHeader>
                <CardContent className="p-6">{renderConnectorGallery('quick-launch')}</CardContent>
              </Card>
            </div>
          )}

          {/* MODE B: Full Figma Screen 05 4-Step Data Store Wizard */}
          {pageMode === 'wizard' && (
            <div className="space-y-6">
              {/* 4-Step Visual Progress Stepper */}
              <div className="rounded-xl border border-border-subtle bg-bg-surface p-5 shadow-xs">
                <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
                  {WIZARD_STEPS.map((item) => {
                    const isActive = wizardStep === item.step;
                    const isCompleted = wizardStep > item.step;
                    const canJumpBack = isCompleted && wizardStep < 4;
                    return (
                      <button
                        key={item.step}
                        type="button"
                        disabled={!canJumpBack}
                        onClick={() => canJumpBack && setWizardStep(item.step)}
                        className={cn(
                          'flex items-center gap-3.5 rounded-xl border px-4 py-3 text-left transition-all',
                          isActive
                            ? 'border-accent bg-accent-soft/30 ring-1 ring-accent/30'
                            : isCompleted
                              ? 'border-status-ok/35 bg-status-ok-soft/60 hover:bg-status-ok-soft cursor-pointer'
                              : 'border-border-subtle bg-bg-panel/50 opacity-75',
                          !canJumpBack && 'cursor-default',
                        )}
                      >
                        <div
                          className={cn(
                            'flex h-8 w-8 shrink-0 items-center justify-center rounded-full text-sm font-semibold tabular-nums',
                            isActive
                              ? 'bg-accent text-text-inverse shadow-xs'
                              : isCompleted
                                ? 'bg-status-ok text-text-inverse'
                                : 'border border-border-default bg-bg-surface text-text-muted',
                          )}
                        >
                          {isCompleted ? <Check className="h-4 w-4" /> : item.step}
                        </div>
                        <div className="min-w-0">
                          <div
                            className={cn(
                              'text-sm font-semibold truncate',
                              isActive
                                ? 'text-accent'
                                : isCompleted
                                  ? 'text-status-ok'
                                  : 'text-text-secondary',
                            )}
                          >
                            {tr(item.titleEn, item.titleZh)}
                          </div>
                          <div className="text-xs text-text-muted truncate mt-0.5">
                            {tr(item.subtitleEn, item.subtitleZh)}
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Step Body Container */}
              <Card>
                <CardHeader>
                  <div className="flex items-center gap-2.5 min-w-0">
                    <Badge variant="default">
                      {tr(`Step ${wizardStep} / 4`, `第 ${wizardStep} / 4 步`)}
                    </Badge>
                    <CardTitle className="truncate">
                      {wizardStep === 1
                        ? tr(
                            'Select Target Workspace & Data Source Connector',
                            '选择目标工作区与数据源连接器',
                          )
                        : wizardStep === 2
                          ? tr(
                              `Configure ${selectedDescriptor?.name ?? 'Data Store'} Connection Parameters`,
                              `配置 ${selectedDescriptor?.name ?? '数据存储'} 连接参数`,
                            )
                          : wizardStep === 3
                            ? tr('Test Connection Latency & Create Store', '测试连接延迟并创建存储')
                            : tr(
                                `Batch Publish Layers from ${createdStore?.name ?? 'Data Store'}`,
                                `从 ${createdStore?.name ?? '数据存储'} 批量发布图层`,
                              )}
                    </CardTitle>
                  </div>
                  {selectedDescriptor && (
                    <Badge variant="secondary" className="font-mono">
                      {selectedDescriptor.kind}
                    </Badge>
                  )}
                </CardHeader>

                <CardContent className="p-6 space-y-6">
                  {/* STEP 1: Workspace + Categorized Connector Gallery */}
                  {wizardStep === 1 && (
                    <div className="space-y-6">
                      <div className="rounded-xl border border-border-subtle bg-bg-panel/70 p-5 flex flex-wrap items-end justify-between gap-4">
                        <div className="w-full max-w-md">
                          <FieldLabel
                            required
                            hint={tr(
                              'The new store will belong to this workspace',
                              '新建的数据存储将归属于此工作区',
                            )}
                          >
                            {tr('Target Workspace', '目标工作区')}
                          </FieldLabel>
                          <Select
                            value={wizWorkspaceId}
                            onValueChange={setWizWorkspaceId}
                            placeholder={tr('Select a workspace...', '请选择工作区...')}
                            options={workspaces.map((w) => ({
                              value: w.id,
                              label: w.name,
                              description: w.namespace_uri,
                            }))}
                          />
                          {workspaces.length === 0 && (
                            <div className="mt-2.5 flex items-center gap-2.5 text-xs text-status-warn">
                              <span>
                                {tr(
                                  'Please create a workspace before adding a data store.',
                                  '请先创建一个工作区后再添加数据存储。',
                                )}
                              </span>
                              <Button
                                size="xs"
                                variant="outline"
                                onClick={() => navigate('/workspaces')}
                              >
                                {tr('Create Workspace', '前往创建工作区')}
                              </Button>
                            </div>
                          )}
                        </div>

                        {selectedWorkspace && (
                          <div className="flex flex-wrap items-center gap-2 text-xs text-text-muted">
                            <code className="rounded-md border border-border-subtle bg-bg-surface px-2.5 py-1.5 font-mono text-xs text-text-secondary">
                              {selectedWorkspace.namespace_uri}
                            </code>
                            {selectedWorkspace.is_default && (
                              <Badge variant="default">{tr('Default', '默认')}</Badge>
                            )}
                            {selectedWorkspace.isolated && (
                              <Badge variant="warning">{tr('Isolated', '隔离')}</Badge>
                            )}
                          </div>
                        )}
                      </div>

                      {renderConnectorGallery('wizard-select')}
                    </div>
                  )}

                  {/* STEP 2: Store Metadata + Dynamic JsonSchemaForm */}
                  {wizardStep === 2 && selectedDescriptor && (
                    <div className="grid grid-cols-1 lg:grid-cols-5 gap-6">
                      <div className="lg:col-span-2 space-y-4">
                        {/* Selected Driver Summary */}
                        <div className="rounded-xl border border-accent/30 bg-accent-soft/20 p-4 flex items-start justify-between gap-3">
                          <div className="min-w-0 space-y-1.5">
                            <div className="flex items-center gap-2">
                              <span className="text-sm font-semibold text-text-primary">
                                {selectedDescriptor.name}
                              </span>
                              <Badge variant="default" className="font-mono">
                                {selectedDescriptor.kind}
                              </Badge>
                            </div>
                            <p className="text-xs text-text-secondary leading-relaxed">
                              {selectedDescriptor.description}
                            </p>
                          </div>
                          <Button size="xs" variant="outline" onClick={() => setWizardStep(1)}>
                            {tr('Change', '更换')}
                          </Button>
                        </div>

                        <div>
                          <FieldLabel required htmlFor="wiz-store-name">
                            {tr('Store Name', '数据存储名称')}
                          </FieldLabel>
                          <Input
                            id="wiz-store-name"
                            value={wizName}
                            placeholder={tr('e.g. postgis_prod', '例如 postgis_prod')}
                            onChange={(e) => setWizName(e.target.value)}
                          />
                        </div>

                        <div>
                          <FieldLabel htmlFor="wiz-store-desc">
                            {tr('Description', '备注说明')}
                          </FieldLabel>
                          <Textarea
                            id="wiz-store-desc"
                            value={wizDescription}
                            placeholder={tr(
                              'Describe the purpose or source location of this store (optional)...',
                              '填写此数据存储的业务用途或数据源位置说明（选填）...',
                            )}
                            onChange={(e) => setWizDescription(e.target.value)}
                          />
                        </div>

                        <div className="rounded-xl border border-border-subtle bg-bg-panel/60 p-4">
                          <Switch
                            checked={wizEnabled}
                            onCheckedChange={setWizEnabled}
                            label={tr('Enable immediately after creation', '创建后立即启用')}
                            description={tr(
                              'Disabled stores remain in the catalog without serving external OGC requests.',
                              '停用状态的存储将保留在目录中，但不响应外部 OGC 查询。',
                            )}
                          />
                        </div>

                        {platform.isDesktop() && (
                          <div className="rounded-xl border border-accent/30 bg-accent-soft/30 p-3.5 text-xs text-text-secondary leading-relaxed">
                            {tr(
                              'Desktop Workstation Mode: File path inputs on the right support native file dialogs for zero-copy local reads.',
                              '桌面工作站模式：右侧文件路径输入框支持原生弹窗直选本地文件，零拷贝读取。',
                            )}
                          </div>
                        )}
                      </div>

                      <div className="lg:col-span-3">
                        <Card>
                          <CardHeader>
                            <CardTitle>
                              {tr(
                                `${selectedDescriptor.name} Connection Parameters`,
                                `${selectedDescriptor.name} 连接参数`,
                              )}
                            </CardTitle>
                            <Badge variant="secondary" className="font-mono">
                              {selectedDescriptor.kind}
                            </Badge>
                          </CardHeader>
                          <CardContent className="p-5">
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

                  {/* STEP 3: Connection Speed Benchmark & Create Store */}
                  {wizardStep === 3 && selectedDescriptor && (
                    <div className="space-y-5">
                      <div className="grid grid-cols-2 md:grid-cols-4 gap-4 rounded-xl border border-border-subtle bg-bg-panel/60 p-5 text-sm">
                        <div>
                          <div className="text-xs text-text-muted">
                            {tr('Target Workspace', '目标工作区')}
                          </div>
                          <div className="mt-1 font-semibold text-text-primary">
                            {wsNameById.get(wizWorkspaceId) ?? wizWorkspaceId}
                          </div>
                        </div>
                        <div>
                          <div className="text-xs text-text-muted">
                            {tr('Store Name', '存储名称')}
                          </div>
                          <div className="mt-1 font-mono font-semibold text-text-primary">
                            {wizName}
                          </div>
                        </div>
                        <div>
                          <div className="text-xs text-text-muted">
                            {tr('Connector Driver', '连接驱动')}
                          </div>
                          <div className="mt-1 flex items-center gap-1.5">
                            <span className="font-medium text-text-primary">
                              {selectedDescriptor.name}
                            </span>
                          </div>
                        </div>
                        <div>
                          <div className="text-xs text-text-muted">
                            {tr('Initial Status', '初始状态')}
                          </div>
                          <div className="mt-1">
                            <StatusPill
                              enabled={wizEnabled}
                              trueLabel={tr('Enabled', '已启用')}
                              falseLabel={tr('Disabled', '已停用')}
                            />
                          </div>
                        </div>
                      </div>

                      {/* Speed Test & Security Banner */}
                      <div className="rounded-xl border border-border-subtle bg-bg-surface p-5 space-y-4">
                        <div className="flex flex-wrap items-center justify-between gap-3">
                          <div className="flex items-center gap-3">
                            <Button
                              variant="secondary"
                              loading={testConnMutation.isPending}
                              leftIcon={<Play className="h-4 w-4 text-status-ok" />}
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
                                        message:
                                          err instanceof Error
                                            ? err.message
                                            : tr('Connection test failed', '连接测试失败'),
                                      }),
                                  },
                                );
                              }}
                            >
                              {tr('Test Connectivity & Latency', '测试连通性与响应延迟')}
                            </Button>
                            {testResult?.ok && (
                              <span className="inline-flex items-center gap-1.5 rounded-full border border-status-ok/40 bg-status-ok-soft px-3 py-1 text-xs font-semibold text-status-ok tabular-nums">
                                <Gauge className="h-3.5 w-3.5" />
                                {testResult.latency_ms.toFixed(1)} ms
                              </span>
                            )}
                          </div>

                          <div className="flex items-center gap-2 text-xs text-text-muted">
                            <ShieldCheck className="h-4 w-4 text-status-ok shrink-0" />
                            <span>
                              {tr(
                                'Sensitive credentials such as passwords are encrypted at rest with AES-256-GCM and redacted on read.',
                                '密码等敏感凭据采用 AES-256-GCM 静态加密存储且读取脱敏。',
                              )}
                            </span>
                          </div>
                        </div>

                        {testResult && (
                          <div
                            className={cn(
                              'rounded-xl border p-4 text-sm space-y-2',
                              testResult.ok
                                ? 'border-status-ok/40 bg-status-ok-soft'
                                : 'border-status-err/40 bg-status-err-soft',
                            )}
                          >
                            <div className="flex flex-wrap items-center justify-between gap-2">
                              <div className="flex items-center gap-2 font-semibold text-text-primary">
                                {testResult.ok ? (
                                  <CheckCircle2 className="h-4 w-4 text-status-ok" />
                                ) : (
                                  <XCircle className="h-4 w-4 text-status-err" />
                                )}
                                <span>
                                  {testResult.ok
                                    ? tr('Connection Verified', '连接验证通过')
                                    : tr('Connection Test Failed', '连接测试失败')}
                                </span>
                              </div>

                              {testResult.ok && (
                                <div className="flex flex-wrap items-center gap-2">
                                  <Badge variant="success" dot className="tabular-nums">
                                    <Gauge className="h-3 w-3" />
                                    {tr(
                                      `Latency ${testResult.latency_ms.toFixed(1)} ms`,
                                      `延迟 ${testResult.latency_ms.toFixed(1)} ms`,
                                    )}
                                  </Badge>
                                  {testResult.detected_layers !== undefined && (
                                    <Badge variant="info" className="tabular-nums">
                                      {tr(
                                        `${testResult.detected_layers} dataset(s) found`,
                                        `发现 ${testResult.detected_layers} 个数据集`,
                                      )}
                                    </Badge>
                                  )}
                                </div>
                              )}
                            </div>
                            <div className="text-text-secondary">{testResult.message}</div>
                            {testResult.server_version && (
                              <div className="text-xs font-mono text-text-muted">
                                {tr('Engine version:', '引擎版本:')} {testResult.server_version}
                              </div>
                            )}
                          </div>
                        )}
                      </div>
                    </div>
                  )}

                  {/* STEP 4: Batch Native Layer Publishing Panel */}
                  {wizardStep === 4 && createdStore && renderNativeLayersPanel(createdStore)}
                </CardContent>
              </Card>

              {/* Wizard Action Footer */}
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border-subtle bg-bg-surface px-5 py-4 shadow-xs">
                <div>
                  {wizardStep > 1 && wizardStep < 4 ? (
                    <Button
                      variant="ghost"
                      leftIcon={<ArrowLeft className="h-4 w-4" />}
                      onClick={() =>
                        setWizardStep((s) => (s > 1 ? ((s - 1) as 1 | 2 | 3 | 4) : s))
                      }
                    >
                      {tr('Back', '上一步')}
                    </Button>
                  ) : (
                    <Button variant="ghost" onClick={() => setPageMode('stores')}>
                      {wizardStep === 4
                        ? tr('Skip & Back to List', '暂不发布，返回列表')
                        : tr('Cancel', '取消')}
                    </Button>
                  )}
                </div>

                <div className="flex items-center gap-2.5">
                  {wizardStep > 1 && wizardStep < 4 && (
                    <Button variant="ghost" onClick={() => setPageMode('stores')}>
                      {tr('Cancel', '取消')}
                    </Button>
                  )}

                  {wizardStep === 1 && (
                    <Button
                      variant="primary"
                      disabled={!wizWorkspaceId || !wizKind}
                      rightIcon={<ArrowRight className="h-4 w-4" />}
                      onClick={() => setWizardStep(2)}
                    >
                      {tr('Next: Configure Parameters', '下一步：配置参数')}
                    </Button>
                  )}

                  {wizardStep === 2 && (
                    <Button
                      variant="primary"
                      rightIcon={<ArrowRight className="h-4 w-4" />}
                      onClick={() => {
                        if (!wizName.trim()) {
                          toast.error(
                            tr('Validation Error', '校验提示'),
                            tr('Please enter a data store name', '请先填写数据存储名称'),
                          );
                          return;
                        }
                        if (selectedDescriptor) {
                          const errs = validateJsonSchemaValue(
                            selectedDescriptor.json_schema,
                            wizParams,
                          );
                          if (Object.keys(errs).length > 0) {
                            setWizErrors(errs);
                            toast.error(
                              tr('Connection Parameter Validation Failed', '连接参数校验未通过'),
                              tr(
                                'Please check the highlighted required fields.',
                                '请检查高亮提示的必填字段。',
                              ),
                            );
                            return;
                          }
                        }
                        setWizardStep(3);
                      }}
                    >
                      {tr('Next: Test & Confirm', '下一步：测速与确认')}
                    </Button>
                  )}

                  {wizardStep === 3 && (
                    <Button
                      variant="primary"
                      loading={createStoreMutation.isPending}
                      rightIcon={<ArrowRight className="h-4 w-4" />}
                      onClick={() => createStoreMutation.mutate()}
                    >
                      {tr('Create Store & Scan Layers', '创建存储并扫描图层')}
                    </Button>
                  )}

                  {wizardStep === 4 && createdStore && (
                    <Button
                      variant="primary"
                      loading={publishMutation.isPending}
                      disabled={selectedNativeCount === 0}
                      leftIcon={<Layers className="h-4 w-4" />}
                      onClick={() => publishMutation.mutate(createdStore)}
                    >
                      {selectedNativeCount === 1
                        ? tr('Publish 1 Selected Layer', '一键发布选中的 1 个图层')
                        : tr(
                            `Batch Publish ${selectedNativeCount} Selected Layers`,
                            `批量发布选中的 ${selectedNativeCount} 个图层`,
                          )}
                    </Button>
                  )}
                </div>
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Edit Existing Store Dialog */}
      <Dialog open={Boolean(editingStore)} onOpenChange={(o) => !o && setEditingStore(null)}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>
              {tr('Edit Store:', '编辑存储：')} {editingStore?.name}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Update store metadata or connection parameters. Write-only secret fields left blank preserve their encrypted value.',
                '更新数据存储元信息或连接参数。只写敏感字段留空时将保留原有加密凭据。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div>
                <FieldLabel required>{tr('Store Name', '存储名称')}</FieldLabel>
                <Input value={editName} onChange={(e) => setEditName(e.target.value)} />
              </div>
              <div className="flex items-end pb-1">
                <Switch
                  checked={editEnabled}
                  onCheckedChange={setEditEnabled}
                  label={tr('Enabled', '已启用')}
                />
              </div>
            </div>
            <div>
              <FieldLabel>{tr('Description', '备注说明')}</FieldLabel>
              <Textarea
                value={editDescription}
                onChange={(e) => setEditDescription(e.target.value)}
              />
            </div>

            {editDescriptor && (
              <Card>
                <CardHeader>
                  <CardTitle>
                    {tr('Connection Parameters', '连接参数')} ({editDescriptor.kind})
                  </CardTitle>
                  <Button
                    size="xs"
                    variant="outline"
                    loading={testConnMutation.isPending}
                    leftIcon={<Play className="h-3 w-3 text-status-ok" />}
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
                              message:
                                err instanceof Error ? err.message : tr('Test failed', '测试失败'),
                            }),
                        },
                      );
                    }}
                  >
                    {tr('Test Connection', '测试连接')}
                  </Button>
                </CardHeader>
                <CardContent className="p-3.5 space-y-3">
                  <JsonSchemaForm
                    schema={editDescriptor.json_schema}
                    value={editParams}
                    onChange={setEditParams}
                  />
                  {editTestResult && (
                    <div
                      className={cn(
                        'flex flex-wrap items-center justify-between gap-2 rounded-lg border px-3 py-2 text-xs',
                        editTestResult.ok
                          ? 'border-status-ok/40 bg-status-ok-soft'
                          : 'border-status-err/40 bg-status-err-soft',
                      )}
                    >
                      <span className="text-text-primary font-medium">
                        {editTestResult.ok
                          ? editTestResult.message
                          : tr(
                              `Failed: ${editTestResult.message}`,
                              `失败：${editTestResult.message}`,
                            )}
                      </span>
                      {editTestResult.ok && (
                        <Badge variant="success" dot className="tabular-nums">
                          <Gauge className="h-3 w-3" />
                          {editTestResult.latency_ms.toFixed(1)} ms
                        </Badge>
                      )}
                    </div>
                  )}
                </CardContent>
              </Card>
            )}
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setEditingStore(null)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={updateStoreMutation.isPending}
              onClick={() => updateStoreMutation.mutate()}
            >
              {tr('Save Store', '保存存储')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Publish Native Layers Dialog for Existing Store */}
      <Dialog open={Boolean(publishStore)} onOpenChange={(o) => !o && setPublishStore(null)}>
        <DialogContent size="xl">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Layers className="h-4 w-4 text-accent" />
              {tr('Batch Publish Native Layers', '批量发布原生图层')} — {publishStore?.name}
            </DialogTitle>
            <DialogDescription>
              {isZh ? (
                <>
                  选择未发布的表、视图或栅格覆盖，发布到工作区{' '}
                  {publishStore
                    ? wsNameById.get(publishStore.workspace_id) ?? publishStore.workspace_id
                    : ''}
                  。
                </>
              ) : (
                <>
                  Select unpublished tables, views, or coverages to publish into workspace{' '}
                  {publishStore
                    ? wsNameById.get(publishStore.workspace_id) ?? publishStore.workspace_id
                    : ''}
                  .
                </>
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody>{publishStore && renderNativeLayersPanel(publishStore)}</DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setPublishStore(null)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={publishMutation.isPending}
              disabled={selectedNativeCount === 0 || !publishStore}
              leftIcon={<Layers className="h-3.5 w-3.5" />}
              onClick={() => publishStore && publishMutation.mutate(publishStore)}
            >
              {selectedNativeCount === 1
                ? tr('One-Step Publish (1 Layer)', '一键发布 (1 个图层)')
                : tr(
                    `Batch Publish (${selectedNativeCount} Layers)`,
                    `批量发布 (${selectedNativeCount} 个图层)`,
                  )}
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
              {tr('Delete Store:', '删除存储：')} {deleteTarget?.name}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Removing this store disconnects it from the catalog. Source data files/databases are never deleted.',
                '移除该存储仅将其从目录中断开，不会删除原始数据文件或数据库内容。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div className="rounded-lg border border-status-warn/40 bg-status-warn-soft p-3 text-xs text-text-secondary">
              {tr(
                'Published layers referencing this store will stop serving OGC requests unless cascaded or reassigned.',
                '引用此存储的已发布图层将停止响应 OGC 请求，除非级联删除或重新绑定。',
              )}
            </div>
            <div className="rounded-lg border border-border-subtle bg-bg-panel/60 p-3">
              <Switch
                checked={deleteCascade}
                onCheckedChange={setDeleteCascade}
                label={tr('Cascade delete published layers', '级联删除关联的已发布图层')}
                description={tr(
                  'Also remove all layers referencing this store.',
                  '同时移除所有引用该存储的图层。',
                )}
              />
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="destructive"
              loading={deleteStoreMutation.isPending}
              onClick={() =>
                deleteTarget &&
                deleteStoreMutation.mutate({ id: deleteTarget.id, cascade: deleteCascade })
              }
            >
              {tr('Delete Store', '删除存储')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
