import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useSearchParams } from 'react-router-dom';
import { useQuery } from '@tanstack/react-query';
import maplibregl, { type Map as MapLibreMap, type StyleSpecification } from 'maplibre-gl';
import maplibreWorkerUrl from 'maplibre-gl/dist/maplibre-gl-csp-worker.js?url';
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Box,
  Check,
  ChevronLeft,
  Columns2,
  Compass,
  Copy,
  Crosshair,
  Edit3,
  Eye,
  EyeOff,
  FolderInput,
  Grid3x3,
  Info,
  Layers,
  Link2,
  Maximize2,
  Minus,
  MousePointerClick,
  Palette,
  Plus,
  RefreshCw,
  Server,
  Table2,
  Upload,
  X,
} from 'lucide-react';
import { apiClient, queryKeys, type Layer } from '@/api';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import {
  detectWebGLCapability,
  zoomToOgcScaleDenominator,
} from '@/components/map/MapLibreCanvas';
import {
  Badge,
  Button,
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  Select,
  Slider,
  SplitPane,
  cn,
} from '@/components/ui';
import { MapAttributePanel, type MapFeature } from './MapAttributePanel';
import {
  buildLayerServiceEndpoints,
  buildWmsGetFeatureInfoUrl,
  computeGeometryBbox,
  mercatorBboxFromLngLat,
  normalizeBoundingBoxTuple,
  useStudioTr,
} from './studioUtils';

maplibregl.setWorkerUrl(maplibreWorkerUrl);

const LOCAL_CJK_IDEOGRAPH_FONT =
  "'PingFang SC', 'Noto Sans SC Variable', 'Noto Sans SC', 'Noto Sans CJK SC', 'Source Han Sans SC', 'Microsoft YaHei', sans-serif";

const LAYER_PALETTE = ['#38BDF8', '#34D399', '#FBBF24', '#A78BFA', '#FB7185'] as const;

interface LayerStackItem {
  layerId: string;
  qualifiedName: string;
  title: string;
  kind: Layer['kind'];
  workspaceName?: string;
  visible: boolean;
  opacity: number; // 0..1
  styleName: string;
  color: string;
}

interface IdentifyRecord {
  id: string;
  layerName: string;
  isRaster: boolean;
  properties: Record<string, unknown>;
  geometry?: Record<string, unknown> | null;
}

interface IdentifyResult {
  lng: number;
  lat: number;
  crs: string;
  loading: boolean;
  source: 'wms-gfi' | 'vector-rendered' | 'raw-text';
  records: IdentifyRecord[];
  rawText?: string;
  error?: string;
}

type SwipeComparisonKind = 'vector-vs-wms' | 'style-vs-style';

function buildMapStyle(opts: {
  theme: 'dark' | 'light';
  mode: 'vector' | 'wms';
  visibleLayers: LayerStackItem[];
  overrideStyleName?: string;
  highlightFeature?: MapFeature | null;
  revisionToken: number;
}): StyleSpecification {
  const sources: StyleSpecification['sources'] = {};
  const layers: StyleSpecification['layers'] = [
    {
      id: 'gs-studio-bg',
      type: 'background',
      paint: {
        'background-color': opts.theme === 'dark' ? '#0A101A' : '#E6EEF6',
      },
    },
  ];

  // Subtle offline graticule canvas grid using GeoJSON (100% offline, zero CDN)
  const graticuleFeatures: Array<{
    type: 'Feature';
    geometry: { type: 'LineString'; coordinates: number[][] };
    properties: Record<string, never>;
  }> = [];
  for (let lon = -180; lon <= 180; lon += 30) {
    graticuleFeatures.push({
      type: 'Feature',
      geometry: { type: 'LineString', coordinates: [[lon, -80], [lon, 80]] },
      properties: {},
    });
  }
  for (let lat = -60; lat <= 60; lat += 30) {
    graticuleFeatures.push({
      type: 'Feature',
      geometry: { type: 'LineString', coordinates: [[-180, lat], [180, lat]] },
      properties: {},
    });
  }
  sources['gs-offline-graticule'] = {
    type: 'geojson',
    data: {
      type: 'FeatureCollection',
      features: graticuleFeatures,
    },
  };
  layers.push({
    id: 'gs-offline-graticule-lines',
    type: 'line',
    source: 'gs-offline-graticule',
    paint: {
      'line-color': opts.theme === 'dark' ? '#1B2537' : '#CBD5E1',
      'line-width': 0.8,
      'line-dasharray': [2, 3],
    },
  });

  opts.visibleLayers.forEach((item, idx) => {
    const srcId = `gs-lyr-${idx}`;
    const styleParam = opts.overrideStyleName !== undefined ? opts.overrideStyleName : item.styleName;
    if (opts.mode === 'vector' && item.kind === 'VECTOR') {
      sources[srcId] = {
        type: 'vector',
        tiles: [apiClient.ogc.mvtTileUrl(item.qualifiedName)],
        minzoom: 0,
        maxzoom: 20,
      };
      const sourceLayer = item.qualifiedName.includes(':')
        ? (item.qualifiedName.split(':')[1] ?? item.qualifiedName)
        : item.qualifiedName;
      const color = item.color || (LAYER_PALETTE[idx % LAYER_PALETTE.length] ?? '#38BDF8');

      layers.push({
        id: `${srcId}-fill`,
        type: 'fill',
        source: srcId,
        'source-layer': sourceLayer,
        filter: ['==', ['geometry-type'], 'Polygon'],
        paint: {
          'fill-color': color,
          'fill-opacity': Number((item.opacity * 0.42).toFixed(2)),
          'fill-outline-color': color,
        },
      });
      layers.push({
        id: `${srcId}-line`,
        type: 'line',
        source: srcId,
        'source-layer': sourceLayer,
        filter: ['==', ['geometry-type'], 'LineString'],
        paint: {
          'line-color': color,
          'line-width': 2,
          'line-opacity': item.opacity,
        },
      });
      layers.push({
        id: `${srcId}-point`,
        type: 'circle',
        source: srcId,
        'source-layer': sourceLayer,
        filter: ['==', ['geometry-type'], 'Point'],
        paint: {
          'circle-radius': 5,
          'circle-color': color,
          'circle-opacity': item.opacity,
          'circle-stroke-color': opts.theme === 'dark' ? '#080C12' : '#FFFFFF',
          'circle-stroke-width': 1.5,
        },
      });
    } else {
      const wmsUrl = apiClient.ogc
        .wmsGetMapUrl({
          layers: item.qualifiedName,
          styles: styleParam,
          crs: 'EPSG:3857',
          bbox: '{bbox-epsg-3857}',
          width: 256,
          height: 256,
          format: 'image/png',
          transparent: true,
          workspace: item.workspaceName,
        })
        .replace(/%7Bbbox-epsg-3857%7D/gi, '{bbox-epsg-3857}');
      const cacheBusted = `${wmsUrl}&_r=${opts.revisionToken}`;
      sources[srcId] = {
        type: 'raster',
        tiles: [cacheBusted],
        tileSize: 256,
      };
      layers.push({
        id: `${srcId}-wms`,
        type: 'raster',
        source: srcId,
        paint: {
          'raster-opacity': item.opacity,
        },
      });
    }
  });

  if (opts.highlightFeature?.geometry) {
    const highlightData = {
      type: 'FeatureCollection',
      features: [
        {
          type: 'Feature',
          geometry: opts.highlightFeature.geometry,
          properties: opts.highlightFeature.properties ?? {},
        },
      ],
    };
    sources['gs-highlight-feature'] = {
      type: 'geojson',
      data: highlightData as unknown as Extract<
        StyleSpecification['sources'][string],
        { type: 'geojson' }
      >['data'],
    };
    layers.push(
      {
        id: 'gs-highlight-fill',
        type: 'fill',
        source: 'gs-highlight-feature',
        paint: { 'fill-color': '#FBBF24', 'fill-opacity': 0.28 },
      },
      {
        id: 'gs-highlight-line',
        type: 'line',
        source: 'gs-highlight-feature',
        paint: { 'line-color': '#FBBF24', 'line-width': 3 },
      },
      {
        id: 'gs-highlight-point',
        type: 'circle',
        source: 'gs-highlight-feature',
        filter: ['==', ['geometry-type'], 'Point'],
        paint: {
          'circle-radius': 7,
          'circle-color': '#FBBF24',
          'circle-stroke-color': opts.theme === 'dark' ? '#080C12' : '#FFFFFF',
          'circle-stroke-width': 2,
        },
      },
    );
  }

  return {
    version: 8,
    name: 'GeoServer-RS Studio Map',
    sources,
    layers,
  };
}

export function MapStudioPage() {
  const tr = useStudioTr();
  const navigate = useNavigate();
  const [searchParams] = useSearchParams();
  const platform = usePlatform();

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const theme = useWorkbenchStore((s) => s.theme);
  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const mapPreviewMode = useWorkbenchStore((s) => s.mapPreviewMode);
  const setMapPreviewMode = useWorkbenchStore((s) => s.setMapPreviewMode);
  const serverRasterFallback = useWorkbenchStore((s) => s.serverRasterFallback);
  const setSoftwareWebGLDetected = useWorkbenchStore((s) => s.setSoftwareWebGLDetected);
  const setServerRasterFallback = useWorkbenchStore((s) => s.setServerRasterFallback);
  const viewportStatus = useWorkbenchStore((s) => s.viewportStatus);
  const setViewportStatus = useWorkbenchStore((s) => s.setViewportStatus);

  const layersQuery = useQuery({
    queryKey: queryKeys.layers(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.layers.list({ page_size: 200 }),
    retry: false,
  });

  const storesQuery = useQuery({
    queryKey: queryKeys.stores(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.stores.list({ page_size: 200 }),
    retry: false,
  });

  const stylesQuery = useQuery({
    queryKey: queryKeys.styles(activeInstanceId, { page_size: 200 }),
    queryFn: () => apiClient.styles.list({ page_size: 200 }),
    retry: false,
  });

  const catalogLayers = layersQuery.data?.items ?? [];
  const catalogStyles = stylesQuery.data?.items ?? [];

  // Layer stack state (visibility, opacity, z-order, style override, palette dot)
  const [layerStack, setLayerStack] = useState<LayerStackItem[]>([]);
  const [activeLayerId, setActiveLayerId] = useState<string | null>(null);
  const [layersDrawerOpen, setLayersDrawerOpen] = useState(true);
  const [attributeOpen, setAttributeOpen] = useState(true);
  const [attributeHeight, setAttributeHeight] = useState(256);
  const [urlsDialogOpen, setUrlsDialogOpen] = useState(false);
  const [copiedQuickKey, setCopiedQuickKey] = useState<string | null>(null);

  // Preview, Swipe, 2.5D Pitch, Tile Grid, CRS & Fallback BBOX
  const [gpuInfo, setGpuInfo] = useState(() => detectWebGLCapability());
  const [tileGridOverlay, setTileGridOverlay] = useState(false);
  const [pitch25D, setPitch25D] = useState(false);
  const [displayCrs, setDisplayCrs] = useState<'EPSG:3857' | 'EPSG:4326' | 'EPSG:4490'>('EPSG:3857');
  const [liveBbox, setLiveBbox] = useState<[number, number, number, number]>([72, 16, 136, 54]);
  const [revisionToken, setRevisionToken] = useState(1);

  // Swipe state
  const [swipePercent, setSwipePercent] = useState(50);
  const [swipeDragging, setSwipeDragging] = useState(false);
  const [swipeComparison, setSwipeComparison] = useState<SwipeComparisonKind>('vector-vs-wms');
  const [swipeLeftStyle, setSwipeLeftStyle] = useState('');
  const [swipeRightStyle, setSwipeRightStyle] = useState('');

  // Identify, Feature Highlight, Geometry Pick & External WFS-T Edit state
  const [identifyEnabled, setIdentifyEnabled] = useState(true);
  const [identifyResult, setIdentifyResult] = useState<IdentifyResult | null>(null);
  const [highlightedFeature, setHighlightedFeature] = useState<MapFeature | null>(null);
  const [pickingGeometry, setPickingGeometry] = useState(false);
  const [pickedCoordinate, setPickedCoordinate] = useState<{ lng: number; lat: number } | null>(null);
  const [externalEditRequest, setExternalEditRequest] = useState<{
    feature: MapFeature;
    nonce: number;
  } | null>(null);

  const primaryMapContainerRef = useRef<HTMLDivElement>(null);
  const swipeRightMapContainerRef = useRef<HTMLDivElement>(null);
  const swipeStageRef = useRef<HTMLDivElement>(null);
  const primaryMapRef = useRef<MapLibreMap | null>(null);
  const swipeRightMapRef = useRef<MapLibreMap | null>(null);
  const syncingRef = useRef(false);
  const lastAppliedRequestedLayerRef = useRef<string | null>(null);

  // Detect WebGL capability on mount (Review B4)
  useEffect(() => {
    const cap = detectWebGLCapability();
    setGpuInfo(cap);
    if (!cap.supported || cap.isSoftware) {
      setSoftwareWebGLDetected(true);
    }
  }, [setSoftwareWebGLDetected]);

  // Populate layer stack from catalog + apply URL param / sidebar selection only when it changes
  useEffect(() => {
    if (catalogLayers.length === 0) return;
    const requestedParam =
      searchParams.get('layer') ??
      (selectedEntity?.kind === 'layer' ? selectedEntity.name : null);
    const isNewRequest =
      Boolean(requestedParam) && requestedParam !== lastAppliedRequestedLayerRef.current;

    if (!requestedParam) {
      lastAppliedRequestedLayerRef.current = null;
    }

    setLayerStack((prev) => {
      if (prev.length > 0) {
        const existingIds = new Set(prev.map((i) => i.layerId));
        const extras: LayerStackItem[] = catalogLayers
          .filter((l) => !existingIds.has(l.id))
          .map((l, extraIdx) => ({
            layerId: l.id,
            qualifiedName: l.qualified_name || l.name,
            title: l.title || l.name,
            kind: l.kind,
            workspaceName: l.workspace_name,
            visible: false,
            opacity: 1,
            styleName: l.default_style_name ?? '',
            color: LAYER_PALETTE[(prev.length + extraIdx) % LAYER_PALETTE.length] ?? '#38BDF8',
          }));
        if (isNewRequest && requestedParam) {
          return [...prev, ...extras].map((item) =>
            item.qualifiedName === requestedParam || item.title === requestedParam
              ? { ...item, visible: true }
              : item,
          );
        }
        return extras.length > 0 ? [...prev, ...extras] : prev;
      }

      return catalogLayers.map((l, idx) => {
        const qName = l.qualified_name || l.name;
        const matchesParam = requestedParam
          ? qName === requestedParam || l.name === requestedParam
          : idx === 0;
        return {
          layerId: l.id,
          qualifiedName: qName,
          title: l.title || l.name,
          kind: l.kind,
          workspaceName: l.workspace_name,
          visible: matchesParam,
          opacity: 1,
          styleName: l.default_style_name ?? '',
          color: LAYER_PALETTE[idx % LAYER_PALETTE.length] ?? '#38BDF8',
        };
      });
    });

    if (isNewRequest && requestedParam) {
      const hit = catalogLayers.find(
        (l) => l.qualified_name === requestedParam || l.name === requestedParam,
      );
      if (hit) {
        lastAppliedRequestedLayerRef.current = requestedParam;
        setActiveLayerId(hit.id);
      }
    } else {
      setActiveLayerId((prev) => prev ?? (catalogLayers[0]?.id ?? null));
    }
  }, [catalogLayers, searchParams, selectedEntity]);

  const visibleLayers = useMemo(() => layerStack.filter((l) => l.visible), [layerStack]);
  const activeLayerObj = useMemo(
    () =>
      catalogLayers.find((l) => l.id === activeLayerId) ??
      catalogLayers.find((l) => visibleLayers[0] && l.id === visibleLayers[0].layerId) ??
      catalogLayers[0] ??
      null,
    [catalogLayers, activeLayerId, visibleLayers],
  );

  const activeLayerStackItem = useMemo(
    () => layerStack.find((l) => l.layerId === activeLayerObj?.id) ?? visibleLayers[0] ?? null,
    [layerStack, activeLayerObj, visibleLayers],
  );

  const activeStoreObj = useMemo(
    () => storesQuery.data?.items?.find((s) => s.id === activeLayerObj?.store_id) ?? null,
    [storesQuery.data, activeLayerObj],
  );

  const usePlainServerRaster = !gpuInfo.supported || serverRasterFallback;
  const isSwipeMode = mapPreviewMode === 'swipe';
  const isTileGridMode = mapPreviewMode === 'tile-grid';
  const showTileGrid = isTileGridMode || tileGridOverlay;

  const effectivePrimaryMode: 'vector' | 'wms' =
    mapPreviewMode === 'vector' || (isSwipeMode && swipeComparison === 'vector-vs-wms')
      ? 'vector'
      : 'wms';

  const primaryStyle = useMemo(
    () =>
      buildMapStyle({
        theme,
        mode: effectivePrimaryMode,
        visibleLayers,
        overrideStyleName: isSwipeMode && swipeComparison === 'style-vs-style' ? swipeLeftStyle : undefined,
        highlightFeature: highlightedFeature,
        revisionToken,
      }),
    [theme, effectivePrimaryMode, visibleLayers, isSwipeMode, swipeComparison, swipeLeftStyle, highlightedFeature, revisionToken],
  );

  const swipeRightStyleSpec = useMemo(
    () =>
      buildMapStyle({
        theme,
        mode: 'wms',
        visibleLayers,
        overrideStyleName: swipeComparison === 'style-vs-style' ? swipeRightStyle : undefined,
        highlightFeature: highlightedFeature,
        revisionToken,
      }),
    [theme, visibleLayers, swipeComparison, swipeRightStyle, highlightedFeature, revisionToken],
  );

  // Execute WMS GetFeatureInfo + fallback to MapLibre queryRenderedFeatures
  const runIdentify = useCallback(
    async (params: {
      lng: number;
      lat: number;
      bbox4326: [number, number, number, number];
      width: number;
      height: number;
      x: number;
      y: number;
      renderedFeatures?: Array<{ layer?: { id?: string }; properties?: Record<string, unknown> }>;
    }) => {
      const targetLayers =
        visibleLayers.length > 0
          ? visibleLayers
          : activeLayerObj
            ? [
                {
                  layerId: activeLayerObj.id,
                  qualifiedName: activeLayerObj.qualified_name || activeLayerObj.name,
                  title: activeLayerObj.title || activeLayerObj.name,
                  kind: activeLayerObj.kind,
                  workspaceName: activeLayerObj.workspace_name,
                  visible: true,
                  opacity: 1,
                  styleName: activeLayerObj.default_style_name ?? '',
                  color: LAYER_PALETTE[0],
                },
              ]
            : [];

      if (targetLayers.length === 0) {
        toast.info(tr('No visible layers to identify', '当前无可查询的可见图层'));
        return;
      }

      setIdentifyResult({
        lng: params.lng,
        lat: params.lat,
        crs: displayCrs,
        loading: true,
        source: 'wms-gfi',
        records: [],
      });

      const layerNames = targetLayers.map((l) => l.qualifiedName).join(',');
      const isAnyRaster = targetLayers.some((l) => l.kind === 'RASTER');
      const bboxStr = `${params.bbox4326[0].toFixed(6)},${params.bbox4326[1].toFixed(6)},${params.bbox4326[2].toFixed(6)},${params.bbox4326[3].toFixed(6)}`;

      try {
        const gfiUrl = buildWmsGetFeatureInfoUrl({
          layers: layerNames,
          queryLayers: layerNames,
          bbox: bboxStr,
          width: params.width,
          height: params.height,
          x: params.x,
          y: params.y,
          crs: 'EPSG:4326',
          version: '1.1.1',
          infoFormat: 'application/json',
          featureCount: 15,
        });

        // Strip baseUrl prefix so apiClient.request applies auth headers safely
        const activeBase = useInstanceStore.getState().getActiveTarget().baseUrl.replace(/\/+$/, '');
        const relPath = activeBase && gfiUrl.startsWith(activeBase) ? gfiUrl.slice(activeBase.length) : gfiUrl;

        const raw = await apiClient.request<string>(relPath, {
          responseType: 'text',
          silent: true,
        });

        try {
          const parsed = JSON.parse(raw) as {
            features?: Array<{
              id?: string | number;
              properties?: Record<string, unknown>;
              geometry?: Record<string, unknown> | null;
            }>;
          };
          const feats = Array.isArray(parsed.features) ? parsed.features : [];
          if (feats.length > 0) {
            const records: IdentifyRecord[] = feats.map((f, idx) => {
              const props = f.properties ?? {};
              const keys = Object.keys(props);
              const looksRaster =
                isAnyRaster ||
                keys.some((k) => /^(GRAY_INDEX|BAND|RED_BAND|GREEN_BAND|BLUE_BAND|PIXEL|VALUE)/i.test(k));
              return {
                id: String(f.id ?? `gfi-${idx + 1}`),
                layerName: targetLayers[0]?.qualifiedName ?? layerNames,
                isRaster: looksRaster,
                properties: props,
                geometry: f.geometry ?? null,
              };
            });
            setIdentifyResult({
              lng: params.lng,
              lat: params.lat,
              crs: displayCrs,
              loading: false,
              source: 'wms-gfi',
              records,
            });
            return;
          }
        } catch {
          if (raw.trim().length > 0) {
            setIdentifyResult({
              lng: params.lng,
              lat: params.lat,
              crs: displayCrs,
              loading: false,
              source: 'raw-text',
              records: [],
              rawText: raw.slice(0, 2000),
            });
            return;
          }
        }

        // Fallback to MapLibre client-side vector features if WMS returned empty
        if (params.renderedFeatures && params.renderedFeatures.length > 0) {
          const records: IdentifyRecord[] = params.renderedFeatures.slice(0, 10).map((rf, idx) => ({
            id: `vec-${idx + 1}`,
            layerName: rf.layer?.id ?? layerNames,
            isRaster: false,
            properties: rf.properties ?? {},
          }));
          setIdentifyResult({
            lng: params.lng,
            lat: params.lat,
            crs: displayCrs,
            loading: false,
            source: 'vector-rendered',
            records,
          });
          return;
        }

        setIdentifyResult({
          lng: params.lng,
          lat: params.lat,
          crs: displayCrs,
          loading: false,
          source: 'wms-gfi',
          records: [],
        });
      } catch (err) {
        if (params.renderedFeatures && params.renderedFeatures.length > 0) {
          setIdentifyResult({
            lng: params.lng,
            lat: params.lat,
            crs: displayCrs,
            loading: false,
            source: 'vector-rendered',
            records: params.renderedFeatures.slice(0, 10).map((rf, idx) => ({
              id: `vec-${idx + 1}`,
              layerName: rf.layer?.id ?? layerNames,
              isRaster: false,
              properties: rf.properties ?? {},
            })),
          });
        } else {
          setIdentifyResult({
            lng: params.lng,
            lat: params.lat,
            crs: displayCrs,
            loading: false,
            source: 'wms-gfi',
            records: [],
            error: err instanceof Error ? err.message : String(err),
          });
        }
      }
    },
    [visibleLayers, activeLayerObj, displayCrs, tr],
  );

  const runIdentifyRef = useRef(runIdentify);
  runIdentifyRef.current = runIdentify;
  const identifyEnabledRef = useRef(identifyEnabled);
  identifyEnabledRef.current = identifyEnabled;
  const pickingGeomRef = useRef(pickingGeometry);
  pickingGeomRef.current = pickingGeometry;

  // Mount / destroy Primary MapLibre canvas
  useEffect(() => {
    if (usePlainServerRaster || !primaryMapContainerRef.current) return;

    const map = new maplibregl.Map({
      container: primaryMapContainerRef.current,
      style: primaryStyle,
      center: [viewportStatus.lng || 104.1954, viewportStatus.lat || 35.8617],
      zoom: viewportStatus.zoom || 3.5,
      pitch: pitch25D ? 50 : 0,
      localIdeographFontFamily: LOCAL_CJK_IDEOGRAPH_FONT,
      attributionControl: false,
      pitchWithRotate: true,
    });

    map.showTileBoundaries = showTileGrid;
    map.addControl(new maplibregl.NavigationControl({ visualizePitch: true }), 'top-right');
    map.addControl(new maplibregl.ScaleControl({ maxWidth: 100, unit: 'metric' }), 'bottom-left');

    const syncViewport = () => {
      const c = map.getCenter();
      const z = map.getZoom();
      const b = map.getBounds();
      setLiveBbox([
        Number(b.getWest().toFixed(5)),
        Number(b.getSouth().toFixed(5)),
        Number(b.getEast().toFixed(5)),
        Number(b.getNorth().toFixed(5)),
      ]);
      setViewportStatus({
        lng: Number(c.lng.toFixed(5)),
        lat: Number(c.lat.toFixed(5)),
        zoom: Number(z.toFixed(2)),
        scaleDenominator: zoomToOgcScaleDenominator(z, c.lat),
        crs: displayCrs,
      });
    };

    const syncToSwipeRight = () => {
      const rightMap = swipeRightMapRef.current;
      if (!rightMap || syncingRef.current) return;
      syncingRef.current = true;
      rightMap.jumpTo({
        center: map.getCenter(),
        zoom: map.getZoom(),
        bearing: map.getBearing(),
        pitch: map.getPitch(),
      });
      syncingRef.current = false;
    };

    map.on('load', syncViewport);
    map.on('move', syncToSwipeRight);
    map.on('moveend', syncViewport);
    map.on('mousemove', (e) => {
      setViewportStatus({
        lng: Number(e.lngLat.lng.toFixed(5)),
        lat: Number(e.lngLat.lat.toFixed(5)),
      });
    });

    map.on('click', (e) => {
      if (pickingGeomRef.current) {
        setPickedCoordinate({ lng: e.lngLat.lng, lat: e.lngLat.lat });
        return;
      }
      if (!identifyEnabledRef.current) return;
      const b = map.getBounds();
      const canvas = map.getCanvas();
      const rendered = map
        .queryRenderedFeatures(e.point)
        .filter((f) => !f.layer.id.startsWith('gs-offline-graticule'))
        .map((f) => ({
          layer: { id: f.layer.id },
          properties: (f.properties ?? {}) as Record<string, unknown>,
        }));

      void runIdentifyRef.current({
        lng: e.lngLat.lng,
        lat: e.lngLat.lat,
        bbox4326: [b.getWest(), b.getSouth(), b.getEast(), b.getNorth()],
        width: canvas.clientWidth || 800,
        height: canvas.clientHeight || 600,
        x: e.point.x,
        y: e.point.y,
        renderedFeatures: rendered,
      });
    });

    primaryMapRef.current = map;
    const observer = new ResizeObserver(() => map.resize());
    observer.observe(primaryMapContainerRef.current);

    return () => {
      observer.disconnect();
      map.remove();
      primaryMapRef.current = null;
    };
    // Recreate only when toggling fallback WebGL mode
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [usePlainServerRaster]);

  // Mount secondary synchronized MapLibre canvas when in Swipe mode
  useEffect(() => {
    if (usePlainServerRaster || !isSwipeMode || !swipeRightMapContainerRef.current) return;

    const primary = primaryMapRef.current;
    const rightMap = new maplibregl.Map({
      container: swipeRightMapContainerRef.current,
      style: swipeRightStyleSpec,
      center: primary ? primary.getCenter() : [viewportStatus.lng || 104.1954, viewportStatus.lat || 35.8617],
      zoom: primary ? primary.getZoom() : viewportStatus.zoom || 3.5,
      bearing: primary ? primary.getBearing() : 0,
      pitch: primary ? primary.getPitch() : pitch25D ? 50 : 0,
      localIdeographFontFamily: LOCAL_CJK_IDEOGRAPH_FONT,
      attributionControl: false,
    });

    rightMap.showTileBoundaries = showTileGrid;
    rightMap.on('move', () => {
      const leftMap = primaryMapRef.current;
      if (!leftMap || syncingRef.current) return;
      syncingRef.current = true;
      leftMap.jumpTo({
        center: rightMap.getCenter(),
        zoom: rightMap.getZoom(),
        bearing: rightMap.getBearing(),
        pitch: rightMap.getPitch(),
      });
      syncingRef.current = false;
    });

    swipeRightMapRef.current = rightMap;
    const observer = new ResizeObserver(() => rightMap.resize());
    observer.observe(swipeRightMapContainerRef.current);

    return () => {
      observer.disconnect();
      rightMap.remove();
      swipeRightMapRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [usePlainServerRaster, isSwipeMode]);

  // Live style updates
  useEffect(() => {
    if (primaryMapRef.current) {
      primaryMapRef.current.setStyle(primaryStyle);
    }
  }, [primaryStyle]);

  useEffect(() => {
    if (swipeRightMapRef.current) {
      swipeRightMapRef.current.setStyle(swipeRightStyleSpec);
    }
  }, [swipeRightStyleSpec]);

  // Live tile grid & 2.5D pitch updates
  useEffect(() => {
    if (primaryMapRef.current) primaryMapRef.current.showTileBoundaries = showTileGrid;
    if (swipeRightMapRef.current) swipeRightMapRef.current.showTileBoundaries = showTileGrid;
  }, [showTileGrid]);

  useEffect(() => {
    primaryMapRef.current?.easeTo({ pitch: pitch25D ? 50 : 0, duration: 350 });
  }, [pitch25D]);

  useEffect(() => {
    setViewportStatus({ crs: displayCrs });
  }, [displayCrs, setViewportStatus]);

  // Fit bounds helper (works in both WebGL and Server Raster Fallback)
  const fitMapToBbox = useCallback(
    (bbox: [number, number, number, number]) => {
      setLiveBbox(bbox);
      if (primaryMapRef.current && !usePlainServerRaster) {
        primaryMapRef.current.fitBounds(
          [
            [bbox[0], bbox[1]],
            [bbox[2], bbox[3]],
          ],
          { padding: 40, duration: 450, maxZoom: 16 },
        );
      } else {
        const cx = (bbox[0] + bbox[2]) / 2;
        const cy = (bbox[1] + bbox[3]) / 2;
        setViewportStatus({ lng: Number(cx.toFixed(5)), lat: Number(cy.toFixed(5)) });
      }
    },
    [usePlainServerRaster, setViewportStatus],
  );

  const handleZoomToLayer = (layerId: string) => {
    const lyr = catalogLayers.find((l) => l.id === layerId);
    const bbox = normalizeBoundingBoxTuple(lyr?.latlon_bbox) ?? normalizeBoundingBoxTuple(lyr?.native_bbox);
    if (bbox) {
      fitMapToBbox(bbox);
    } else {
      toast.info(tr('Layer has no computed bounding box yet', '该图层尚未计算空间范围'));
    }
  };

  const handleZoomToFeature = useCallback(
    (feat: MapFeature) => {
      setHighlightedFeature(feat);
      const bbox = computeGeometryBbox(feat.geometry);
      if (bbox) {
        fitMapToBbox(bbox);
      } else {
        toast.info(tr('Selected feature has no geometry coordinates', '选中要素不包含几何坐标'));
      }
    },
    [fitMapToBbox, tr],
  );

  // Open WFS-T inline editor directly from floating GetFeatureInfo panel
  const handleEditIdentifiedFeature = useCallback(
    (rec: IdentifyRecord) => {
      const matchedLayer = catalogLayers.find(
        (l) =>
          l.qualified_name === rec.layerName ||
          l.name === rec.layerName ||
          rec.layerName.endsWith(`:${l.name}`),
      );
      if (matchedLayer) {
        setActiveLayerId(matchedLayer.id);
      }
      const feat: MapFeature = {
        type: 'Feature',
        id: rec.id,
        geometry: rec.geometry ?? null,
        properties: rec.properties,
      };
      setHighlightedFeature(feat);
      setAttributeOpen(true);
      setExternalEditRequest({ feature: feat, nonce: Date.now() });
    },
    [catalogLayers],
  );

  // Fallback WMS raster pan/zoom controls
  const panFallbackBbox = (dxFactor: number, dyFactor: number) => {
    setLiveBbox(([minX, minY, maxX, maxY]) => {
      const dx = (maxX - minX) * dxFactor;
      const dy = (maxY - minY) * dyFactor;
      return [
        Math.max(-180, minX + dx),
        Math.max(-85, minY + dy),
        Math.min(180, maxX + dx),
        Math.min(85, maxY + dy),
      ];
    });
  };

  const zoomFallbackBbox = (scale: number) => {
    setLiveBbox(([minX, minY, maxX, maxY]) => {
      const cx = (minX + maxX) / 2;
      const cy = (minY + maxY) / 2;
      const hw = Math.max(0.0005, ((maxX - minX) / 2) * scale);
      const hh = Math.max(0.0005, ((maxY - minY) / 2) * scale);
      return [
        Math.max(-180, cx - hw),
        Math.max(-85, cy - hh),
        Math.min(180, cx + hw),
        Math.min(85, cy + hh),
      ];
    });
  };

  // Swipe divider drag handlers
  const updateSwipeFromClientX = (clientX: number) => {
    const rect = swipeStageRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return;
    const pct = ((clientX - rect.left) / rect.width) * 100;
    setSwipePercent(Math.max(4, Math.min(96, pct)));
  };

  const handleMoveLayer = (index: number, delta: -1 | 1) => {
    setLayerStack((prev) => {
      const nextIdx = index + delta;
      if (nextIdx < 0 || nextIdx >= prev.length) return prev;
      const copy = [...prev];
      const current = copy[index];
      const target = copy[nextIdx];
      if (!current || !target) return prev;
      copy[index] = target;
      copy[nextIdx] = current;
      return copy;
    });
  };

  const formattedBbox = useMemo(() => {
    if (displayCrs === 'EPSG:3857') {
      const m = mercatorBboxFromLngLat(liveBbox);
      return m.map((v) => v.toFixed(1)).join(',');
    }
    return liveBbox.map((v) => v.toFixed(5)).join(',');
  }, [displayCrs, liveBbox]);

  const activeQualifiedName = activeLayerObj?.qualified_name || activeLayerObj?.name || '';
  const serviceBundle = useMemo(
    () => buildLayerServiceEndpoints(activeQualifiedName || 'workspace:layer', activeLayerObj?.workspace_name),
    [activeQualifiedName, activeLayerObj],
  );

  // Server fallback static WMS URLs (supports single & swipe comparison)
  const visibleLayerNamesCsv = visibleLayers.map((l) => l.qualifiedName).join(',');
  const visibleStylesCsv = visibleLayers.map((l) => l.styleName).join(',');
  const fallbackBboxStr = liveBbox.map((v) => v.toFixed(6)).join(',');

  const fallbackPrimaryWmsUrl = visibleLayerNamesCsv
    ? `${apiClient.ogc.wmsGetMapUrl({
        layers: visibleLayerNamesCsv,
        styles: isSwipeMode && swipeComparison === 'style-vs-style' ? swipeLeftStyle : visibleStylesCsv,
        crs: 'EPSG:4326',
        bbox: fallbackBboxStr,
        width: 1024,
        height: 640,
        version: '1.1.1',
      })}&_r=${revisionToken}`
    : null;

  const fallbackSwipeRightWmsUrl = visibleLayerNamesCsv
    ? `${apiClient.ogc.wmsGetMapUrl({
        layers: visibleLayerNamesCsv,
        styles: swipeComparison === 'style-vs-style' ? swipeRightStyle : visibleStylesCsv,
        crs: 'EPSG:4326',
        bbox: fallbackBboxStr,
        width: 1024,
        height: 640,
        version: '1.1.1',
      })}&_r=${revisionToken}`
    : null;

  const copyText = async (label: string, text: string, quickKey?: string) => {
    await platform.copyToClipboard(text);
    toast.success(tr('Copied to clipboard', '已复制到剪贴板'), label);
    if (quickKey) {
      setCopiedQuickKey(quickKey);
      window.setTimeout(() => {
        setCopiedQuickKey((prev) => (prev === quickKey ? null : prev));
      }, 1400);
    }
  };

  const styleOptions = useMemo(
    () => [
      { value: '__default__', label: tr('Default Layer Style', '图层默认样式') },
      ...catalogStyles.map((s) => ({ value: s.name, label: `${s.name} (${s.source_format})` })),
    ],
    [catalogStyles, tr],
  );

  const leftSwipeLabel =
    swipeComparison === 'vector-vs-wms'
      ? tr('Vector (MVT)', '矢量 (MVT)')
      : swipeLeftStyle || activeLayerStackItem?.styleName || tr('default', '默认样式');

  const rightSwipeLabel =
    swipeComparison === 'vector-vs-wms'
      ? tr('Authoritative WMS', '权威 WMS')
      : swipeRightStyle || activeLayerStackItem?.styleName || tr('default', '默认样式');

  const quickConnectItems = useMemo(
    () => [
      { key: 'wms', label: 'WMS', toastLabel: 'WMS 1.3.0 URL', value: serviceBundle.wms },
      { key: 'wfs', label: 'WFS', toastLabel: 'WFS 2.0.0 URL', value: serviceBundle.wfs },
      { key: 'mvt', label: 'MVT', toastLabel: 'MVT Vector Tiles URL', value: serviceBundle.mvt },
      {
        key: 'qgis',
        label: tr('QGIS', 'QGIS 片段'),
        toastLabel: 'QGIS 3.x / PyQGIS Snippet',
        value: serviceBundle.qgisSnippet,
      },
    ],
    [serviceBundle, tr],
  );

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Main Vertical SplitPane: Top Canvas-First Map Studio + Bottom CQL2 Attribute Studio */}
      <div className="flex-1 min-h-0 overflow-hidden">
        <SplitPane
          direction="vertical"
          primary="second"
          size={attributeHeight}
          defaultSize={256}
          minSize={156}
          maxSize={520}
          secondCollapsed={!attributeOpen}
          onSizeChange={setAttributeHeight}
          first={
            <div className="flex h-full w-full overflow-hidden">
              {/* Left Canvas Layer Control Column */}
              {layersDrawerOpen && (
                <aside className="flex h-full w-[304px] shrink-0 flex-col border-r border-border-subtle bg-bg-panel overflow-hidden">
                  {/* Column Header */}
                  <div className="flex items-center justify-between border-b border-border-subtle bg-bg-surface px-4 py-3 shrink-0">
                    <div className="flex items-center gap-2 min-w-0">
                      <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-accent-soft text-accent shrink-0">
                        <Layers className="h-4 w-4" />
                      </span>
                      <span className="text-sm font-semibold text-text-primary truncate">
                        {tr('Canvas Layers', '画布图层控制')}
                      </span>
                      <Badge variant="secondary" className="font-mono text-xs tabular-nums">
                        {visibleLayers.length}/{layerStack.length}
                      </Badge>
                    </div>
                    <div className="flex items-center gap-1 shrink-0">
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => setRevisionToken((r) => r + 1)}
                        title={tr('Force refresh map tiles', '刷新画布瓦片')}
                      >
                        <RefreshCw className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => setLayersDrawerOpen(false)}
                        title={tr('Collapse layers panel', '收起图层栏')}
                      >
                        <ChevronLeft className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </div>

                  {/* Layer Cards List */}
                  <div className="flex-1 overflow-auto p-3.5 space-y-3">
                    {layerStack.length === 0 ? (
                      <div className="rounded-xl border border-dashed border-border-default bg-bg-surface/80 p-5 text-center space-y-3">
                        <div className="mx-auto flex h-11 w-11 items-center justify-center rounded-xl border border-accent/25 bg-accent-soft text-accent">
                          <Layers className="h-5 w-5" />
                        </div>
                        <div className="space-y-1">
                          <div className="text-sm font-semibold text-text-primary">
                            {tr('No Published Layers', '暂无已发布图层')}
                          </div>
                          <p className="text-xs text-text-secondary leading-relaxed">
                            {tr(
                              'Import local spatial files or migrate a GeoServer directory to start browsing maps.',
                              '先导入本地空间数据或迁移原版目录，即可在此控制显隐与透明度。',
                            )}
                          </p>
                        </div>
                        <div className="flex flex-col gap-2 pt-1">
                          <Button
                            size="sm"
                            variant="primary"
                            className="w-full"
                            leftIcon={<Upload className="h-3.5 w-3.5" />}
                            onClick={() => navigate('/import')}
                          >
                            {tr('Import Spatial Data', '导入空间数据')}
                          </Button>
                          <Button
                            size="sm"
                            variant="outline"
                            className="w-full"
                            leftIcon={<FolderInput className="h-3.5 w-3.5" />}
                            onClick={() => navigate('/migration')}
                          >
                            {tr('Migrate Data Dir', '迁移原版目录')}
                          </Button>
                        </div>
                      </div>
                    ) : (
                      layerStack.map((item, idx) => {
                        const isActive = item.layerId === activeLayerObj?.id;
                        const opacityPct = Math.round(item.opacity * 100);
                        return (
                          <div
                            key={item.layerId}
                            onClick={() => setActiveLayerId(item.layerId)}
                            className={cn(
                              'rounded-xl border p-3.5 transition-all cursor-pointer space-y-2.5',
                              isActive
                                ? 'border-accent/60 bg-accent-soft/55 shadow-xs'
                                : 'border-border-subtle bg-bg-surface hover:border-border-default hover:bg-bg-hover/50',
                            )}
                          >
                            {/* Top Row: Color Dot + Visibility + Name + Quick Actions */}
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-2 min-w-0">
                                <span
                                  className={cn(
                                    'h-2.5 w-2.5 rounded-full shrink-0 transition-opacity',
                                    !item.visible && 'bg-border-strong opacity-50',
                                    item.visible && isActive && 'ring-2 ring-accent/30',
                                  )}
                                  style={item.visible ? { backgroundColor: item.color } : undefined}
                                />
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    setLayerStack((prev) =>
                                      prev.map((l) =>
                                        l.layerId === item.layerId
                                          ? { ...l, visible: !l.visible }
                                          : l,
                                      ),
                                    );
                                  }}
                                  className="rounded p-0.5 text-text-secondary hover:text-accent transition-colors cursor-pointer shrink-0"
                                  title={tr('Toggle visibility', '切换显隐')}
                                >
                                  {item.visible ? (
                                    <Eye className="h-4 w-4 text-accent" />
                                  ) : (
                                    <EyeOff className="h-4 w-4 text-text-subtle" />
                                  )}
                                </button>
                                <span
                                  className={cn(
                                    'text-[13px] font-semibold truncate',
                                    item.visible ? 'text-text-primary' : 'text-text-muted',
                                  )}
                                  title={item.qualifiedName}
                                >
                                  {item.qualifiedName}
                                </span>
                              </div>

                              <div className="flex items-center gap-0.5 shrink-0">
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    handleMoveLayer(idx, -1);
                                  }}
                                  disabled={idx === 0}
                                  title={tr('Move up', '上移一层')}
                                  className="rounded p-1 text-text-muted hover:bg-bg-active hover:text-text-primary disabled:opacity-30 cursor-pointer"
                                >
                                  <ArrowUp className="h-3.5 w-3.5" />
                                </button>
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    handleMoveLayer(idx, 1);
                                  }}
                                  disabled={idx === layerStack.length - 1}
                                  title={tr('Move down', '下移一层')}
                                  className="rounded p-1 text-text-muted hover:bg-bg-active hover:text-text-primary disabled:opacity-30 cursor-pointer"
                                >
                                  <ArrowDown className="h-3.5 w-3.5" />
                                </button>
                                <button
                                  type="button"
                                  data-testid="zoom-to-layer"
                                  data-layer={item.qualifiedName}
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    handleZoomToLayer(item.layerId);
                                  }}
                                  title={tr('Zoom to layer extent', '缩放到图层范围')}
                                  className="rounded p-1 text-text-muted hover:bg-bg-active hover:text-accent cursor-pointer"
                                >
                                  <Maximize2 className="h-3.5 w-3.5" />
                                </button>
                                <button
                                  type="button"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    navigate(`/styles?layer=${encodeURIComponent(item.qualifiedName)}`);
                                  }}
                                  title={tr('Open in Style Studio', '在样式编辑器中打开')}
                                  className="rounded p-1 text-text-muted hover:bg-bg-active hover:text-accent cursor-pointer"
                                >
                                  <Palette className="h-3.5 w-3.5" />
                                </button>
                              </div>
                            </div>

                            {/* Middle Row: Kind + Left/Right Screen Style Badges */}
                            <div className="flex flex-wrap items-center gap-1.5">
                              <Badge variant="secondary" className="text-xs">
                                {item.kind}
                              </Badge>
                              {isSwipeMode ? (
                                <>
                                  <span
                                    className="inline-flex max-w-[116px] items-center gap-1 rounded-full border border-status-info/30 bg-status-info-soft px-2 py-0.5 font-mono text-xs font-medium text-status-info"
                                    title={`${tr('Left screen', '左屏')}: ${leftSwipeLabel}`}
                                  >
                                    <span className="shrink-0 font-semibold">L</span>
                                    <span className="truncate">
                                      {swipeComparison === 'vector-vs-wms'
                                        ? 'MVT'
                                        : swipeLeftStyle || item.styleName || 'default'}
                                    </span>
                                  </span>
                                  <span
                                    className="inline-flex max-w-[116px] items-center gap-1 rounded-full border border-status-ok/30 bg-status-ok-soft px-2 py-0.5 font-mono text-xs font-medium text-status-ok"
                                    title={`${tr('Right screen', '右屏')}: ${rightSwipeLabel}`}
                                  >
                                    <span className="shrink-0 font-semibold">R</span>
                                    <span className="truncate">
                                      {swipeComparison === 'vector-vs-wms'
                                        ? 'WMS'
                                        : swipeRightStyle || item.styleName || 'default'}
                                    </span>
                                  </span>
                                </>
                              ) : (
                                <span
                                  className="inline-flex max-w-[180px] items-center gap-1 rounded-full border border-border-subtle bg-bg-panel px-2 py-0.5 font-mono text-xs text-text-secondary"
                                  title={item.styleName || tr('Default Style', '默认样式')}
                                >
                                  <Palette className="h-3 w-3 shrink-0 text-text-subtle" />
                                  <span className="truncate">
                                    {item.styleName || tr('default', '默认样式')}
                                  </span>
                                </span>
                              )}
                            </div>

                            {/* Bottom Row: Opacity Slider + Percentage */}
                            <div
                              className="flex items-center gap-2.5 pt-0.5"
                              onClick={(e) => e.stopPropagation()}
                            >
                              <span className="text-xs text-text-secondary shrink-0">
                                {tr('Opacity', '不透明度')}
                              </span>
                              <div className="flex-1 min-w-0">
                                <Slider
                                  min={0}
                                  max={100}
                                  step={5}
                                  showValue={false}
                                  value={[opacityPct]}
                                  onValueChange={([pct]) => {
                                    if (pct === undefined) return;
                                    setLayerStack((prev) =>
                                      prev.map((l) =>
                                        l.layerId === item.layerId
                                          ? { ...l, opacity: pct / 100 }
                                          : l,
                                      ),
                                    );
                                  }}
                                />
                              </div>
                              <span className="w-10 text-right font-mono text-xs font-medium text-text-secondary tabular-nums shrink-0">
                                {opacityPct}%
                              </span>
                            </div>
                          </div>
                        );
                      })
                    )}
                  </div>

                  {/* Pinned Compact Quick-Copy Client Connections Card */}
                  <div className="border-t border-border-subtle bg-bg-surface p-3.5 shrink-0 space-y-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <Link2 className="h-3.5 w-3.5 text-accent shrink-0" />
                        <span className="text-xs font-semibold text-text-primary truncate">
                          {tr('Client Connections', '一键复制客户端连接')}
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() => setUrlsDialogOpen(true)}
                        className="shrink-0 rounded-md px-2 py-0.5 text-xs font-medium text-accent hover:bg-accent-soft transition-colors cursor-pointer"
                      >
                        {tr('All URLs', '全部地址')}
                      </button>
                    </div>

                    <div
                      className="rounded-lg border border-border-subtle bg-bg-panel px-2.5 py-1.5 font-mono text-xs text-text-secondary truncate"
                      title={activeQualifiedName || 'workspace:layer'}
                    >
                      {activeQualifiedName || 'workspace:layer'}
                    </div>

                    <div className="grid grid-cols-2 gap-2">
                      {quickConnectItems.map((item) => {
                        const isCopied = copiedQuickKey === item.key;
                        return (
                          <button
                            key={item.key}
                            type="button"
                            onClick={() => void copyText(item.toastLabel, item.value, item.key)}
                            className={cn(
                              'flex h-8 items-center justify-between gap-1.5 rounded-lg border px-2.5 text-xs font-medium min-w-0 transition-colors cursor-pointer',
                              isCopied
                                ? 'border-status-ok/40 bg-status-ok-soft text-status-ok'
                                : 'border-border-subtle bg-bg-panel text-text-secondary hover:border-accent/40 hover:bg-bg-hover hover:text-text-primary',
                            )}
                            title={`${tr('Copy', '复制')} ${item.toastLabel}`}
                          >
                            <span className="truncate font-mono">{item.label}</span>
                            {isCopied ? (
                              <Check className="h-3.5 w-3.5 shrink-0 text-status-ok" />
                            ) : (
                              <Copy className="h-3.5 w-3.5 shrink-0 text-text-muted" />
                            )}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                </aside>
              )}

              {/* Center Canvas-First Map Main Viewport */}
              <div
                ref={swipeStageRef}
                className="relative flex-1 min-w-0 h-full overflow-hidden gs-map-backdrop"
                onPointerMove={(e) => {
                  if (swipeDragging) updateSwipeFromClientX(e.clientX);
                }}
                onPointerUp={() => setSwipeDragging(false)}
              >
                {/* Map Rendering Surface: WebGL MapLibre OR Pure Server WMS Fallback */}
                {usePlainServerRaster ? (
                  <div
                    className="relative flex h-full w-full items-center justify-center select-none"
                    onClick={(e) => {
                      const rect = e.currentTarget.getBoundingClientRect();
                      const relX = (e.clientX - rect.left) / Math.max(1, rect.width);
                      const relY = (e.clientY - rect.top) / Math.max(1, rect.height);
                      const lng = liveBbox[0] + (liveBbox[2] - liveBbox[0]) * relX;
                      const lat = liveBbox[3] - (liveBbox[3] - liveBbox[1]) * relY;
                      if (pickingGeometry) {
                        setPickedCoordinate({ lng, lat });
                        return;
                      }
                      if (identifyEnabled) {
                        void runIdentify({
                          lng,
                          lat,
                          bbox4326: liveBbox,
                          width: Math.round(rect.width),
                          height: Math.round(rect.height),
                          x: Math.round(e.clientX - rect.left),
                          y: Math.round(e.clientY - rect.top),
                        });
                      }
                    }}
                  >
                    {fallbackPrimaryWmsUrl ? (
                      <>
                        <img
                          src={fallbackPrimaryWmsUrl}
                          alt={visibleLayerNamesCsv}
                          className="h-full w-full object-contain pointer-events-none"
                        />
                        {isSwipeMode && fallbackSwipeRightWmsUrl && (
                          <img
                            src={fallbackSwipeRightWmsUrl}
                            alt="Swipe Comparison WMS"
                            className="absolute inset-0 h-full w-full object-contain pointer-events-none"
                            style={{ clipPath: `inset(0 0 0 ${swipePercent}%)` }}
                          />
                        )}
                      </>
                    ) : (
                      <div className="max-w-md rounded-2xl gs-glass-hud p-7 text-center space-y-4 shadow-lg">
                        <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl border border-accent/25 bg-accent-soft text-accent">
                          <Server className="h-6 w-6" />
                        </div>
                        <div className="space-y-1.5">
                          <div className="text-base font-semibold text-text-primary">
                            {catalogLayers.length === 0
                              ? tr('Your Map Canvas Is Empty', '画布中还没有可预览的图层')
                              : tr('Authoritative Server WMS Mode', '服务端权威 WMS 预览模式')}
                          </div>
                          <p className="text-sm text-text-secondary leading-relaxed">
                            {catalogLayers.length === 0
                              ? tr(
                                  'Import local Shapefile, GeoPackage, or GeoTIFF files first to preview them interactively on the map.',
                                  '请先导入本地空间数据并发布图层，即可在此进行地图浏览、卷帘对比与要素查询。',
                                )
                              : tr(
                                  'Toggle one or more layers in the Canvas Layers panel on the left to render server WMS imagery.',
                                  '请在左侧画布图层栏勾选任意图层以请求服务端 WMS 权威出图。',
                                )}
                          </p>
                        </div>
                        {catalogLayers.length === 0 && (
                          <div className="flex flex-wrap items-center justify-center gap-3 pt-1">
                            <Button
                              size="md"
                              variant="primary"
                              leftIcon={<Upload className="h-4 w-4" />}
                              onClick={(e) => {
                                e.stopPropagation();
                                navigate('/import');
                              }}
                            >
                              {tr('Import Spatial Data', '导入空间数据')}
                            </Button>
                            <Button
                              size="md"
                              variant="secondary"
                              leftIcon={<Palette className="h-4 w-4" />}
                              onClick={(e) => {
                                e.stopPropagation();
                                navigate('/styles');
                              }}
                            >
                              {tr('Style Studio', '样式配图')}
                            </Button>
                          </div>
                        )}
                      </div>
                    )}

                    {/* Fallback Pan/Zoom Controls */}
                    <div
                      className="absolute right-3 top-3 z-20 flex flex-col gap-1 rounded-xl gs-glass-hud p-1"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <Button size="icon-sm" variant="ghost" onClick={() => zoomFallbackBbox(0.6)} title="Zoom In">
                        <Plus className="h-3.5 w-3.5" />
                      </Button>
                      <Button size="icon-sm" variant="ghost" onClick={() => zoomFallbackBbox(1.6)} title="Zoom Out">
                        <Minus className="h-3.5 w-3.5" />
                      </Button>
                      <Button size="icon-sm" variant="ghost" onClick={() => panFallbackBbox(0, 0.2)} title="Pan North">
                        <ArrowUp className="h-3.5 w-3.5" />
                      </Button>
                      <Button size="icon-sm" variant="ghost" onClick={() => panFallbackBbox(0, -0.2)} title="Pan South">
                        <ArrowDown className="h-3.5 w-3.5" />
                      </Button>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => fitMapToBbox([-180, -75, 180, 75])}
                        title="World Extent"
                      >
                        <Maximize2 className="h-3.5 w-3.5" />
                      </Button>
                      {gpuInfo.supported && (
                        <Button
                          size="xs"
                          variant="outline"
                          onClick={() => setServerRasterFallback(false)}
                        >
                          WebGL
                        </Button>
                      )}
                    </div>
                  </div>
                ) : (
                  <>
                    <div ref={primaryMapContainerRef} className="h-full w-full" />
                    {isSwipeMode && (
                      <div
                        ref={swipeRightMapContainerRef}
                        className="absolute inset-0 h-full w-full"
                        style={{ clipPath: `inset(0 0 0 ${swipePercent}%)` }}
                      />
                    )}
                    {catalogLayers.length === 0 && !layersQuery.isLoading && (
                      <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center p-6">
                        <div className="pointer-events-auto max-w-md rounded-2xl gs-glass-hud p-7 text-center space-y-4 shadow-lg">
                          <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl border border-accent/25 bg-accent-soft text-accent">
                            <Layers className="h-6 w-6" />
                          </div>
                          <div className="space-y-1.5">
                            <h2 className="text-base font-semibold text-text-primary">
                              {tr('Your Map Canvas Is Empty', '画布中还没有可预览的图层')}
                            </h2>
                            <p className="text-sm text-text-secondary leading-relaxed">
                              {tr(
                                'Import local Shapefile, GeoPackage, or GeoTIFF files first, and they will appear right here for interactive preview and swipe comparison.',
                                '先导入本地 Shapefile、GeoPackage 或 GeoTIFF 空间数据，发布后即可在此进行交互浏览、卷帘对比与要素查询。',
                              )}
                            </p>
                          </div>
                          <div className="flex flex-wrap items-center justify-center gap-3 pt-1">
                            <Button
                              size="md"
                              variant="primary"
                              leftIcon={<Upload className="h-4 w-4" />}
                              onClick={() => navigate('/import')}
                            >
                              {tr('Import Spatial Data', '导入空间数据')}
                            </Button>
                            <Button
                              size="md"
                              variant="secondary"
                              leftIcon={<Palette className="h-4 w-4" />}
                              onClick={() => navigate('/styles')}
                            >
                              {tr('Open Style Studio', '前往样式配图')}
                            </Button>
                          </div>
                        </div>
                      </div>
                    )}
                  </>
                )}

                {/* Top-Left Floating Layers Reopen Capsule (when left panel is collapsed) */}
                {!layersDrawerOpen && (
                  <button
                    type="button"
                    onClick={() => setLayersDrawerOpen(true)}
                    className="absolute left-3 top-3 z-20 flex items-center gap-2 rounded-full gs-glass-hud px-3.5 py-2 text-[13px] font-medium text-text-primary hover:border-accent/50 transition-colors cursor-pointer"
                    title={tr('Show Canvas Layers panel', '展开画布图层栏')}
                  >
                    <Layers className="h-4 w-4 text-accent" />
                    <span>{tr('Layers', '图层')}</span>
                    <span className="rounded-full bg-accent-soft px-2 py-0.5 font-mono text-xs font-semibold text-accent tabular-nums">
                      {visibleLayers.length}
                    </span>
                  </button>
                )}

                {/* Top-Center Floating Glass HUD Mode Switcher Capsule Bar */}
                <div className="pointer-events-none absolute top-3 left-1/2 -translate-x-1/2 z-20 flex flex-col items-center gap-2 max-w-[calc(100%-96px)]">
                  <div className="pointer-events-auto flex flex-wrap items-center justify-center gap-1 rounded-full gs-glass-hud p-1">
                    {/* Mode 1: MapLibre Vector */}
                    <button
                      type="button"
                      disabled={!gpuInfo.supported}
                      onClick={() => {
                        setServerRasterFallback(false);
                        setTileGridOverlay(false);
                        setMapPreviewMode('vector');
                      }}
                      className={cn(
                        'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-medium transition-all whitespace-nowrap cursor-pointer disabled:opacity-40 disabled:pointer-events-none',
                        mapPreviewMode === 'vector' && !usePlainServerRaster
                          ? 'bg-accent text-text-inverse shadow-xs'
                          : 'text-text-secondary hover:bg-bg-hover/80 hover:text-text-primary',
                      )}
                      title={tr(
                        'MapLibre WebGL client vector preview (approximates server SLD)',
                        'MapLibre 矢量预览（客户端近似渲染，适合高频交互）',
                      )}
                    >
                      <Layers className="h-3.5 w-3.5 shrink-0" />
                      <span>{tr('MapLibre Vector', 'MapLibre 矢量')}</span>
                    </button>

                    {/* Mode 2: Authoritative WMS */}
                    <button
                      type="button"
                      data-testid="map-mode-wms"
                      onClick={() => {
                        setTileGridOverlay(false);
                        setMapPreviewMode('wms');
                      }}
                      className={cn(
                        'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-medium transition-all whitespace-nowrap cursor-pointer',
                        (mapPreviewMode === 'wms' || usePlainServerRaster) && !isSwipeMode && !isTileGridMode
                          ? 'bg-accent text-text-inverse shadow-xs'
                          : 'text-text-secondary hover:bg-bg-hover/80 hover:text-text-primary',
                      )}
                      title={tr('Authoritative server-rendered WMS raster tiles', '服务端权威 WMS 栅格渲染')}
                    >
                      <Server className="h-3.5 w-3.5 shrink-0" />
                      <span>{tr('Authoritative WMS', '权威 WMS')}</span>
                    </button>

                    {/* Mode 3: Dual-Map Swipe Compare */}
                    <button
                      type="button"
                      onClick={() => {
                        setTileGridOverlay(false);
                        setMapPreviewMode('swipe');
                      }}
                      className={cn(
                        'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-medium transition-all whitespace-nowrap cursor-pointer',
                        isSwipeMode
                          ? 'bg-accent text-text-inverse shadow-xs'
                          : 'text-text-secondary hover:bg-bg-hover/80 hover:text-text-primary',
                      )}
                      title={tr('Synchronized dual-map swipe comparison', '双图卷帘分屏对比')}
                    >
                      <Columns2 className="h-3.5 w-3.5 shrink-0" />
                      <span>{tr('Swipe Compare', '卷帘对比')}</span>
                    </button>

                    {/* Mode 4: Tile Grid */}
                    <button
                      type="button"
                      onClick={() => {
                        if (isTileGridMode) {
                          setTileGridOverlay(false);
                          setMapPreviewMode('wms');
                        } else {
                          setTileGridOverlay(true);
                          setMapPreviewMode('tile-grid');
                        }
                      }}
                      className={cn(
                        'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-xs font-medium transition-all whitespace-nowrap cursor-pointer',
                        isTileGridMode || tileGridOverlay
                          ? 'bg-accent text-text-inverse shadow-xs'
                          : 'text-text-secondary hover:bg-bg-hover/80 hover:text-text-primary',
                      )}
                      title={tr('Toggle Tile Grid Z/X/Y debug overlay', '切换瓦片网格 Z/X/Y 调试叠加层')}
                    >
                      <Grid3x3 className="h-3.5 w-3.5 shrink-0" />
                      <span>{tr('Tile Grid', '瓦片网格')}</span>
                    </button>

                    <span className="mx-0.5 h-4 w-px bg-border-default hidden sm:block" />

                    {/* Compact Utility Controls inside Glass Capsule */}
                    <button
                      type="button"
                      onClick={() => setIdentifyEnabled((v) => !v)}
                      title={tr('Toggle Click-to-Identify (GetFeatureInfo)', '开关点选要素识别 (GetFeatureInfo)')}
                      className={cn(
                        'inline-flex h-8 items-center gap-1.5 rounded-full px-2.5 text-xs font-medium transition-colors cursor-pointer',
                        identifyEnabled
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:bg-bg-hover/80 hover:text-text-primary',
                      )}
                    >
                      <MousePointerClick className="h-3.5 w-3.5" />
                      <span className="hidden xl:inline">{tr('Identify', '识别')}</span>
                    </button>

                    <button
                      type="button"
                      disabled={usePlainServerRaster}
                      onClick={() => setPitch25D((v) => !v)}
                      title={tr('Toggle 2.5D Tilted View', '切换 2.5D 倾斜视角')}
                      className={cn(
                        'inline-flex h-8 items-center gap-1 rounded-full px-2.5 text-xs font-mono font-medium transition-colors cursor-pointer disabled:opacity-40 disabled:pointer-events-none',
                        pitch25D
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:bg-bg-hover/80 hover:text-text-primary',
                      )}
                    >
                      <Box className="h-3.5 w-3.5" />
                      <span>2.5D</span>
                    </button>

                    <button
                      type="button"
                      onClick={() => setAttributeOpen((v) => !v)}
                      title={tr('Toggle CQL2 Attribute Studio', '显示/收起底部属性台')}
                      className={cn(
                        'inline-flex h-8 items-center gap-1 rounded-full px-2.5 text-xs font-medium transition-colors cursor-pointer',
                        attributeOpen
                          ? 'bg-accent-soft text-accent'
                          : 'text-text-muted hover:bg-bg-hover/80 hover:text-text-primary',
                      )}
                    >
                      <Table2 className="h-3.5 w-3.5" />
                    </button>

                    <button
                      type="button"
                      onClick={() => setUrlsDialogOpen(true)}
                      title={tr('All OGC Service Endpoints & QGIS Snippet', '查看全部 OGC 服务地址与 QGIS 片段')}
                      className="inline-flex h-8 w-8 items-center justify-center rounded-full text-text-muted hover:bg-bg-hover/80 hover:text-text-primary transition-colors cursor-pointer"
                    >
                      <Link2 className="h-3.5 w-3.5" />
                    </button>
                  </div>

                  {/* Swipe Comparison Sub-Controls Strip */}
                  {isSwipeMode && (
                    <div className="pointer-events-auto flex flex-wrap items-center justify-center gap-2 rounded-full gs-glass-hud px-3 py-1.5">
                      <Select
                        size="sm"
                        className="w-44"
                        value={swipeComparison}
                        onValueChange={(v) => setSwipeComparison(v as SwipeComparisonKind)}
                        options={[
                          { value: 'vector-vs-wms', label: tr('Vector vs Server WMS', '矢量 vs 权威 WMS') },
                          { value: 'style-vs-style', label: tr('Style A vs Style B (WMS)', '样式 A vs 样式 B (WMS)') },
                        ]}
                      />
                      {swipeComparison === 'style-vs-style' && (
                        <>
                          <Select
                            size="sm"
                            className="w-40"
                            value={swipeLeftStyle || '__default__'}
                            onValueChange={(v) => setSwipeLeftStyle(v === '__default__' ? '' : v)}
                            options={styleOptions}
                          />
                          <span className="font-mono text-xs font-semibold text-text-muted">vs</span>
                          <Select
                            size="sm"
                            className="w-40"
                            value={swipeRightStyle || '__default__'}
                            onValueChange={(v) => setSwipeRightStyle(v === '__default__' ? '' : v)}
                            options={styleOptions}
                          />
                        </>
                      )}
                    </div>
                  )}

                  {/* Software WebGL Notice OR Geometry Picking Prompt */}
                  {pickingGeometry ? (
                    <div className="pointer-events-auto flex items-center gap-2.5 rounded-full gs-glass-hud border-accent/60 px-4 py-1.5 text-[13px]">
                      <Crosshair className="h-4 w-4 text-accent animate-pulse shrink-0" />
                      <span className="text-text-primary font-medium">
                        {tr(
                          'Click anywhere on the map to set feature point geometry',
                          '点击地图任意位置以拾取要素几何坐标',
                        )}
                      </span>
                      <Button size="xs" variant="ghost" onClick={() => setPickingGeometry(false)}>
                        {tr('Cancel', '取消')}
                      </Button>
                    </div>
                  ) : gpuInfo.isSoftware ? (
                    <div
                      className="pointer-events-auto inline-flex max-w-full items-center gap-1.5 rounded-full gs-glass-hud border-status-warn/40 px-3.5 py-1 text-xs text-status-warn"
                      title={`${tr('Software WebGL Fallback', '无硬解 GPU 自动回退权威 WMS')} (${gpuInfo.renderer})`}
                    >
                      <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                      <span className="truncate">
                        {tr('Software WebGL Fallback', '无硬解 GPU 自动回退权威 WMS')} ({gpuInfo.renderer})
                      </span>
                    </div>
                  ) : null}
                </div>

                {/* Dual-Map Swipe Split-Screen Divider (2px bg-accent + centered cyan circular handle) */}
                {isSwipeMode && (
                  <>
                    {/* Subtle Left & Right Screen Floating Pills */}
                    <div className="pointer-events-none absolute left-3 top-20 z-20 flex items-center gap-2 rounded-full gs-glass-hud px-3 py-1.5 text-xs font-medium text-text-primary">
                      <span
                        className={cn(
                          'h-2 w-2 rounded-full shrink-0',
                          swipeComparison === 'vector-vs-wms' ? 'bg-status-warn' : 'bg-status-info',
                        )}
                      />
                      <span>
                        {tr('Left', '左屏')}: {leftSwipeLabel}
                      </span>
                    </div>

                    {!identifyResult && (
                      <div className="pointer-events-none absolute right-14 top-20 z-20 flex items-center gap-2 rounded-full gs-glass-hud px-3 py-1.5 text-xs font-medium text-text-primary">
                        <span className="h-2 w-2 rounded-full bg-status-ok shrink-0" />
                        <span>
                          {tr('Right', '右屏')}: {rightSwipeLabel}
                        </span>
                      </div>
                    )}

                    {/* 2px bg-accent Vertical Line + Centered Circular Cyan Drag Handle */}
                    <div
                      role="slider"
                      tabIndex={0}
                      aria-label={tr('Swipe comparison divider', '双图卷帘对比分割线')}
                      aria-valuemin={4}
                      aria-valuemax={96}
                      aria-valuenow={Math.round(swipePercent)}
                      onPointerDown={(e) => {
                        e.preventDefault();
                        e.currentTarget.setPointerCapture(e.pointerId);
                        setSwipeDragging(true);
                        updateSwipeFromClientX(e.clientX);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === 'ArrowLeft') setSwipePercent((p) => Math.max(4, p - 3));
                        if (e.key === 'ArrowRight') setSwipePercent((p) => Math.min(96, p + 3));
                      }}
                      style={{ left: `${swipePercent}%` }}
                      className="group absolute top-0 bottom-0 z-30 flex w-6 -translate-x-1/2 cursor-col-resize items-center justify-center focus:outline-none"
                    >
                      <div className="h-full w-[2px] bg-accent gs-glow-accent" />
                      <div
                        className={cn(
                          'absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2 flex h-9 w-9 items-center justify-center rounded-full border-2 border-bg-surface bg-accent text-text-inverse shadow-lg gs-glow-accent transition-transform',
                          swipeDragging ? 'scale-110' : 'group-hover:scale-105',
                        )}
                      >
                        <Columns2 className="h-4 w-4" />
                      </div>
                    </div>
                  </>
                )}

                {/* Tile Grid Debug Coordinate Overlay */}
                {showTileGrid && (
                  <div className="pointer-events-none absolute inset-0 z-10 grid grid-cols-4 grid-rows-3 border border-accent/35">
                    {Array.from({ length: 12 }).map((_, idx) => {
                      const z = Math.max(0, Math.round(viewportStatus.zoom));
                      const col = idx % 4;
                      const row = Math.floor(idx / 4);
                      return (
                        <div
                          key={idx}
                          className="border border-dashed border-accent/30 p-2"
                        >
                          <span className="inline-block rounded bg-bg-surface/80 px-2 py-0.5 font-mono text-xs font-medium text-accent tabular-nums">
                            z{z}/x{col}/y{row}
                          </span>
                        </div>
                      );
                    })}
                  </div>
                )}

                {/* Floating Glass HUD GetFeatureInfo Element Inspector Panel */}
                {identifyResult && (
                  <div className="absolute right-14 top-3 z-20 flex max-h-[calc(100%-64px)] w-[364px] flex-col rounded-xl gs-glass-hud overflow-hidden">
                    <div className="flex items-center justify-between border-b border-border-subtle px-4 py-3">
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="flex h-7 w-7 items-center justify-center rounded-lg bg-accent-soft text-accent shrink-0">
                          <Info className="h-4 w-4" />
                        </span>
                        <div className="min-w-0">
                          <div className="text-sm font-semibold text-text-primary truncate">
                            {tr('GetFeatureInfo Inspector', '要素识别 (GetFeatureInfo)')}
                          </div>
                        </div>
                        {!identifyResult.loading && identifyResult.records.length > 0 && (
                          <Badge variant="default" className="font-mono text-xs tabular-nums shrink-0">
                            {identifyResult.records.length}
                          </Badge>
                        )}
                      </div>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => setIdentifyResult(null)}
                        title={tr('Close inspector', '关闭要素识别面板')}
                      >
                        <X className="h-4 w-4" />
                      </Button>
                    </div>

                    <div className="flex items-center justify-between border-b border-border-subtle bg-bg-panel/60 px-4 py-2 font-mono text-xs text-text-secondary tabular-nums">
                      <span>
                        {identifyResult.lng.toFixed(5)}, {identifyResult.lat.toFixed(5)}
                      </span>
                      <Badge variant="outline" className="font-mono text-xs uppercase">
                        {identifyResult.source}
                      </Badge>
                    </div>

                    <div className="flex-1 overflow-auto p-3.5 space-y-3">
                      {identifyResult.loading ? (
                        <div className="flex items-center justify-center gap-2 py-8 text-sm text-text-muted">
                          <RefreshCw className="h-4 w-4 animate-spin text-accent" />
                          <span>{tr('Querying WMS GetFeatureInfo...', '正在执行 GetFeatureInfo 查询...')}</span>
                        </div>
                      ) : identifyResult.error ? (
                        <div className="rounded-lg border border-status-err/35 bg-status-err-soft p-3 text-xs text-status-err">
                          {identifyResult.error}
                        </div>
                      ) : identifyResult.rawText ? (
                        <pre className="gs-code-surface whitespace-pre-wrap break-all rounded-lg border border-border-subtle p-3 font-mono text-xs text-text-secondary">
                          {identifyResult.rawText}
                        </pre>
                      ) : identifyResult.records.length === 0 ? (
                        <div className="py-8 text-center text-sm text-text-muted">
                          {tr(
                            'No feature or raster pixel found at clicked location.',
                            '点击位置未命中任何矢量要素或有效像元。',
                          )}
                        </div>
                      ) : (
                        identifyResult.records.map((rec) => (
                          <div
                            key={rec.id}
                            className="rounded-xl border border-border-subtle bg-bg-surface/90 overflow-hidden shadow-xs"
                          >
                            {/* Record Card Header */}
                            <div className="flex items-center justify-between gap-2 border-b border-border-subtle/70 bg-bg-panel/60 px-3 py-2.5">
                              <div className="flex items-center gap-2 min-w-0">
                                <Badge variant={rec.isRaster ? 'info' : 'default'} className="text-xs shrink-0">
                                  {rec.isRaster ? 'RASTER' : 'FEATURE'}
                                </Badge>
                                <span className="font-mono text-xs font-semibold text-text-primary truncate">
                                  {rec.id}
                                </span>
                              </div>
                              <div className="flex items-center gap-1 shrink-0">
                                {rec.geometry && (
                                  <button
                                    type="button"
                                    title={tr('Highlight & Zoom', '高亮并定位')}
                                    onClick={() =>
                                      handleZoomToFeature({
                                        type: 'Feature',
                                        id: rec.id,
                                        geometry: rec.geometry ?? null,
                                        properties: rec.properties,
                                      })
                                    }
                                    className="rounded-md p-1 text-text-muted hover:bg-accent-soft hover:text-accent transition-colors cursor-pointer"
                                  >
                                    <Crosshair className="h-3.5 w-3.5" />
                                  </button>
                                )}
                                <button
                                  type="button"
                                  title={tr('Copy JSON', '复制属性 JSON')}
                                  onClick={() =>
                                    void copyText('Feature JSON', JSON.stringify(rec.properties, null, 2))
                                  }
                                  className="rounded-md p-1 text-text-muted hover:bg-accent-soft hover:text-accent transition-colors cursor-pointer"
                                >
                                  <Copy className="h-3.5 w-3.5" />
                                </button>
                              </div>
                            </div>

                            {/* Aligned Monospace Key-Value Table */}
                            <div className="divide-y divide-border-subtle/60 px-3 py-1.5">
                              {Object.entries(rec.properties).map(([k, v]) => (
                                <div
                                  key={k}
                                  className="grid grid-cols-[minmax(96px,42%)_1fr] items-start gap-2.5 py-2 text-xs"
                                >
                                  <span className="font-mono text-text-muted truncate" title={k}>
                                    {k}
                                  </span>
                                  <span className="font-mono text-text-primary text-right tabular-nums break-all">
                                    {v === null || v === undefined
                                      ? 'null'
                                      : typeof v === 'object'
                                        ? JSON.stringify(v)
                                        : String(v)}
                                  </span>
                                </div>
                              ))}
                            </div>

                            {/* Primary Action CTA: WFS-T Inline Edit Feature */}
                            {!rec.isRaster && (
                              <div className="border-t border-border-subtle/70 bg-bg-panel/40 p-2.5">
                                <Button
                                  size="sm"
                                  variant="primary"
                                  className="w-full"
                                  leftIcon={<Edit3 className="h-3.5 w-3.5" />}
                                  onClick={() => handleEditIdentifiedFeature(rec)}
                                >
                                  {tr('WFS-T Inline Edit Feature', 'WFS-T 行内编辑此要素')}
                                </Button>
                              </div>
                            )}
                          </div>
                        ))
                      )}
                    </div>
                  </div>
                )}

                {/* Bottom Floating Glass HUD Status Capsule Bar (CRS / Scale / Coordinates / Left-Right Styles) */}
                <div
                  className={cn(
                    'pointer-events-none absolute bottom-3 right-3 z-20 flex justify-end',
                    usePlainServerRaster ? 'left-3' : 'left-[124px]',
                  )}
                >
                  <div className="pointer-events-auto flex flex-wrap items-center gap-x-3 gap-y-1 rounded-full gs-glass-hud px-3.5 py-2 font-mono text-xs text-text-secondary tabular-nums max-w-full">
                    {/* CRS Selector */}
                    <select
                      aria-label="Map CRS"
                      value={displayCrs}
                      onChange={(e) =>
                        setDisplayCrs(e.target.value as 'EPSG:3857' | 'EPSG:4326' | 'EPSG:4490')
                      }
                      className="rounded bg-transparent text-xs font-semibold text-text-primary focus:outline-none cursor-pointer"
                    >
                      <option className="bg-bg-elevated text-text-primary" value="EPSG:3857">
                        EPSG:3857
                      </option>
                      <option className="bg-bg-elevated text-text-primary" value="EPSG:4326">
                        EPSG:4326
                      </option>
                      <option className="bg-bg-elevated text-text-primary" value="EPSG:4490">
                        EPSG:4490
                      </option>
                    </select>

                    <span className="h-3.5 w-px bg-border-default" />

                    {/* Zoom & Scale Denominator */}
                    <span className="whitespace-nowrap text-text-primary">
                      Z{viewportStatus.zoom.toFixed(2)} · 1:{viewportStatus.scaleDenominator.toLocaleString()}
                    </span>

                    <span className="h-3.5 w-px bg-border-default" />

                    {/* Live Coordinates */}
                    <span className="whitespace-nowrap">
                      {viewportStatus.lng.toFixed(5)}, {viewportStatus.lat.toFixed(5)}
                    </span>

                    <span className="h-3.5 w-px bg-border-default hidden md:inline-block" />

                    {/* Left / Right Style or Active Render Mode Status */}
                    {isSwipeMode ? (
                      <div className="hidden md:flex items-center gap-1.5 whitespace-nowrap">
                        <span className="inline-flex items-center gap-1 text-status-info">
                          <span className="h-1.5 w-1.5 rounded-full bg-status-info" />
                          <span>L: {leftSwipeLabel}</span>
                        </span>
                        <span className="text-text-subtle">/</span>
                        <span className="inline-flex items-center gap-1 text-status-ok">
                          <span className="h-1.5 w-1.5 rounded-full bg-status-ok" />
                          <span>R: {rightSwipeLabel}</span>
                        </span>
                      </div>
                    ) : (
                      <div className="hidden md:flex items-center gap-1.5 whitespace-nowrap">
                        <span
                          className={cn(
                            'h-1.5 w-1.5 rounded-full shrink-0',
                            effectivePrimaryMode === 'wms' ? 'bg-status-ok' : 'bg-status-warn',
                          )}
                        />
                        <span className="text-text-primary">
                          {effectivePrimaryMode === 'wms'
                            ? tr('WMS Authoritative', 'WMS 权威')
                            : tr('Vector Approx', '矢量近似')}
                        </span>
                        {activeLayerStackItem && (
                          <span className="text-text-muted max-w-[130px] truncate">
                            ({activeLayerStackItem.styleName || tr('default', '默认')})
                          </span>
                        )}
                      </div>
                    )}

                    <span className="h-3.5 w-px bg-border-default" />

                    {/* Copy BBOX + Reset North/Pitch */}
                    <div className="flex items-center gap-1">
                      <button
                        type="button"
                        onClick={() => void copyText('BBOX', formattedBbox)}
                        className="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-xs text-text-secondary hover:bg-bg-hover hover:text-accent transition-colors cursor-pointer"
                        title={`BBOX: ${formattedBbox}`}
                      >
                        <Copy className="h-3 w-3" />
                        <span className="hidden lg:inline">BBOX</span>
                      </button>
                      {!usePlainServerRaster && (
                        <button
                          type="button"
                          onClick={() =>
                            primaryMapRef.current?.easeTo({ pitch: 0, bearing: 0, duration: 300 })
                          }
                          className="rounded-full p-1 text-text-secondary hover:bg-bg-hover hover:text-accent transition-colors cursor-pointer"
                          title={tr('Reset North & Pitch', '重置指北与倾角')}
                        >
                          <Compass className="h-3.5 w-3.5" />
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              </div>
            </div>
          }
          second={
            <MapAttributePanel
              layer={activeLayerObj}
              store={activeStoreObj}
              selectedFeatureId={highlightedFeature?.id !== undefined ? String(highlightedFeature.id) : null}
              pickedCoordinate={pickedCoordinate}
              pickingGeometry={pickingGeometry}
              externalEditRequest={externalEditRequest}
              onTogglePickGeometry={setPickingGeometry}
              onSelectFeature={(feat) => setHighlightedFeature(feat)}
              onZoomToFeature={handleZoomToFeature}
              onMutated={() => setRevisionToken((r) => r + 1)}
              onCollapse={() => setAttributeOpen(false)}
            />
          }
        />
      </div>

      {/* One-Click Copy OGC Service URLs & QGIS Snippet Dialog */}
      <Dialog open={urlsDialogOpen} onOpenChange={setUrlsDialogOpen}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>
              {tr('OGC Service Endpoints & QGIS Connection', 'OGC 服务地址与 QGIS 连接片段')}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'One-click copy standard OGC URLs for the active layer. Authentication tokens are never embedded in URLs.',
                '一键复制当前图层的各协议标准服务地址；遵循零信任安全策略，URL 中绝不拼接认证令牌。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3.5">
            {[
              { label: 'WMS 1.3.0 Base', url: serviceBundle.wms },
              { label: 'WMS GetCapabilities', url: serviceBundle.wmsGetCapabilities },
              { label: 'WFS 2.0.0 Base', url: serviceBundle.wfs },
              { label: 'WMTS 1.0.0', url: serviceBundle.wmts },
              { label: 'XYZ Raster Tiles', url: serviceBundle.xyz },
              { label: 'MVT Vector Tiles (.pbf)', url: serviceBundle.mvt },
              { label: 'OGC API Features v1', url: serviceBundle.ogcApiFeatures },
              { label: 'OGC API Tiles v1', url: serviceBundle.ogcApiTiles },
            ].map((row) => (
              <div key={row.label} className="flex items-center gap-3">
                <span className="w-44 shrink-0 text-[13px] font-medium text-text-secondary">
                  {row.label}
                </span>
                <code className="gs-code-surface flex-1 truncate rounded-lg border border-border-subtle px-3 py-2 font-mono text-xs text-text-primary">
                  {row.url}
                </code>
                <Button
                  size="sm"
                  variant="secondary"
                  leftIcon={<Copy className="h-3.5 w-3.5" />}
                  onClick={() => void copyText(row.label, row.url)}
                >
                  {tr('Copy', '复制')}
                </Button>
              </div>
            ))}

            <div className="pt-3 border-t border-border-subtle space-y-2">
              <div className="flex items-center justify-between">
                <span className="text-sm font-semibold text-text-primary">
                  {tr('QGIS 3.x / PyQGIS Connection Snippet', 'QGIS 3.x / PyQGIS 连接说明与代码')}
                </span>
                <Button
                  size="sm"
                  variant="subtle"
                  leftIcon={<Copy className="h-3.5 w-3.5" />}
                  onClick={() => void copyText('QGIS Snippet', serviceBundle.qgisSnippet)}
                >
                  {tr('Copy Snippet', '复制片段')}
                </Button>
              </div>
              <pre className="gs-code-surface max-h-48 overflow-auto rounded-lg border border-border-subtle p-3.5 font-mono text-xs text-text-secondary leading-relaxed">
                {serviceBundle.qgisSnippet}
              </pre>
            </div>
          </DialogBody>
        </DialogContent>
      </Dialog>
    </div>
  );
}
