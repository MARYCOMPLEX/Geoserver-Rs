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
  Columns2,
  Compass,
  Copy,
  Crosshair,
  Eye,
  EyeOff,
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
  "'Microsoft YaHei', 'PingFang SC', 'Noto Sans CJK SC', 'Source Han Sans SC', sans-serif";

interface LayerStackItem {
  layerId: string;
  qualifiedName: string;
  title: string;
  kind: Layer['kind'];
  workspaceName?: string;
  visible: boolean;
  opacity: number; // 0..1
  styleName: string;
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
        'background-color': opts.theme === 'dark' ? '#0b1220' : '#eaf1f8',
      },
    },
  ];

  // Subtle offline graticule-like canvas grid using GeoJSON (100% offline, zero CDN)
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
      'line-color': opts.theme === 'dark' ? '#1e293b' : '#cbd5e1',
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
      const palette = ['#38bdf8', '#22c55e', '#f97316', '#a855f7', '#eab308'];
      const color = palette[idx % palette.length] ?? '#38bdf8';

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
          'circle-stroke-color': opts.theme === 'dark' ? '#0d1117' : '#ffffff',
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
        paint: { 'fill-color': '#f59e0b', 'fill-opacity': 0.25 },
      },
      {
        id: 'gs-highlight-line',
        type: 'line',
        source: 'gs-highlight-feature',
        paint: { 'line-color': '#f59e0b', 'line-width': 3 },
      },
      {
        id: 'gs-highlight-point',
        type: 'circle',
        source: 'gs-highlight-feature',
        filter: ['==', ['geometry-type'], 'Point'],
        paint: {
          'circle-radius': 7,
          'circle-color': '#f59e0b',
          'circle-stroke-color': '#ffffff',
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

  // Layer stack state (visibility, opacity, z-order, style override)
  const [layerStack, setLayerStack] = useState<LayerStackItem[]>([]);
  const [activeLayerId, setActiveLayerId] = useState<string | null>(null);
  const [layersDrawerOpen, setLayersDrawerOpen] = useState(true);
  const [attributeOpen, setAttributeOpen] = useState(true);
  const [attributeHeight, setAttributeHeight] = useState(250);
  const [urlsDialogOpen, setUrlsDialogOpen] = useState(false);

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

  // Identify & Feature Highlight / Geometry Pick state
  const [identifyEnabled, setIdentifyEnabled] = useState(true);
  const [identifyResult, setIdentifyResult] = useState<IdentifyResult | null>(null);
  const [highlightedFeature, setHighlightedFeature] = useState<MapFeature | null>(null);
  const [pickingGeometry, setPickingGeometry] = useState(false);
  const [pickedCoordinate, setPickedCoordinate] = useState<{ lng: number; lat: number } | null>(null);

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
        // Merge any newly published layers while preserving user toggles
        const existingIds = new Set(prev.map((i) => i.layerId));
        const extras: LayerStackItem[] = catalogLayers
          .filter((l) => !existingIds.has(l.id))
          .map((l) => ({
            layerId: l.id,
            qualifiedName: l.qualified_name || l.name,
            title: l.title || l.name,
            kind: l.kind,
            workspaceName: l.workspace_name,
            visible: false,
            opacity: 1,
            styleName: l.default_style_name ?? '',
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

  const activeStoreObj = useMemo(
    () => storesQuery.data?.items?.find((s) => s.id === activeLayerObj?.store_id) ?? null,
    [storesQuery.data, activeLayerObj],
  );

  const usePlainServerRaster = !gpuInfo.supported || serverRasterFallback;
  const isSwipeMode = mapPreviewMode === 'swipe';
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

    map.showTileBoundaries = tileGridOverlay;
    map.addControl(new maplibregl.NavigationControl({ visualizePitch: true }), 'top-right');
    map.addControl(new maplibregl.ScaleControl({ maxWidth: 120, unit: 'metric' }), 'bottom-left');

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

    rightMap.showTileBoundaries = tileGridOverlay;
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
    if (primaryMapRef.current) primaryMapRef.current.showTileBoundaries = tileGridOverlay;
    if (swipeRightMapRef.current) swipeRightMapRef.current.showTileBoundaries = tileGridOverlay;
  }, [tileGridOverlay]);

  useEffect(() => {
    primaryMapRef.current?.easeTo({ pitch: pitch25D ? 50 : 0, duration: 350 });
  }, [pitch25D]);

  useEffect(() => {
    setViewportStatus({ crs: displayCrs });
  }, [displayCrs, setViewportStatus]);

  // Fit bounds helper (works in both WebGL and Server Raster Fallback!)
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

  // Server fallback static WMS URLs (supports single & swipe comparison!)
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

  const copyText = async (label: string, text: string) => {
    await platform.copyToClipboard(text);
    toast.success(tr('Copied to clipboard', '已复制到剪贴板'), label);
  };

  const styleOptions = useMemo(
    () => [
      { value: '__default__', label: tr('Default Layer Style', '图层默认样式') },
      ...catalogStyles.map((s) => ({ value: s.name, label: `${s.name} (${s.source_format})` })),
    ],
    [catalogStyles, tr],
  );

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-bg-canvas">
      {/* Studio Map Top Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-3 py-1.5 shrink-0">
        <div className="flex flex-wrap items-center gap-1.5">
          {/* Preview Mode Segmented Switcher */}
          <div className="flex items-center rounded-md border border-border-default bg-bg-panel p-0.5">
            <Button
              size="xs"
              variant={mapPreviewMode === 'vector' && !usePlainServerRaster ? 'primary' : 'ghost'}
              disabled={!gpuInfo.supported}
              onClick={() => {
                setServerRasterFallback(false);
                setMapPreviewMode('vector');
              }}
            >
              <Layers className="h-3 w-3" />
              <span>{tr('Vector 2D/2.5D', '矢量 2D/2.5D')}</span>
            </Button>
            <Button
              size="xs"
              variant={(mapPreviewMode === 'wms' || usePlainServerRaster) && !isSwipeMode ? 'primary' : 'ghost'}
              onClick={() => setMapPreviewMode('wms')}
            >
              <Server className="h-3 w-3" />
              <span>{tr('Server WMS', '服务端 WMS')}</span>
            </Button>
            <Button
              size="xs"
              variant={isSwipeMode ? 'primary' : 'ghost'}
              onClick={() => setMapPreviewMode('swipe')}
            >
              <Columns2 className="h-3 w-3" />
              <span>{tr('Swipe Compare', '卷帘对比')}</span>
            </Button>
          </div>

          {/* Authoritative vs Approximate Preview Badge (Review B5) */}
          {mapPreviewMode === 'vector' && !usePlainServerRaster && (
            <Badge variant="warning" title={tr('MapLibre vector preview approximates server SLD styling; Server WMS is authoritative.', 'MapLibre 矢量预览为客户端近似渲染，以服务端 WMS 栅格出图为准。')}>
              <AlertTriangle className="h-3 w-3" />
              <span>{tr('Approximate Preview', '客户端近似预览')}</span>
            </Badge>
          )}
          {(mapPreviewMode === 'wms' || usePlainServerRaster) && !isSwipeMode && (
            <Badge variant="success">
              <Server className="h-3 w-3" />
              <span>{tr('Authoritative WMS', '权威服务端渲染')}</span>
            </Badge>
          )}
          {gpuInfo.isSoftware && (
            <Badge variant="warning">
              <AlertTriangle className="h-3 w-3" />
              <span>
                {tr('Software WebGL Fallback', '无硬解 GPU 自动回退 WMS')} ({gpuInfo.renderer})
              </span>
            </Badge>
          )}

          {/* Swipe Sub-Controls */}
          {isSwipeMode && (
            <div className="flex flex-wrap items-center gap-1.5 pl-1 border-l border-border-subtle">
              <Select
                size="sm"
                className="w-40"
                value={swipeComparison}
                onValueChange={(v) => setSwipeComparison(v as SwipeComparisonKind)}
                options={[
                  { value: 'vector-vs-wms', label: tr('Vector vs Server WMS', '矢量 vs 服务端 WMS') },
                  { value: 'style-vs-style', label: tr('Style A vs Style B (WMS)', '样式 A vs 样式 B (WMS)') },
                ]}
              />
              {swipeComparison === 'style-vs-style' && (
                <>
                  <Select
                    size="sm"
                    className="w-36"
                    value={swipeLeftStyle || '__default__'}
                    onValueChange={(v) => setSwipeLeftStyle(v === '__default__' ? '' : v)}
                    options={styleOptions}
                  />
                  <span className="text-[11px] text-text-muted">vs</span>
                  <Select
                    size="sm"
                    className="w-36"
                    value={swipeRightStyle || '__default__'}
                    onValueChange={(v) => setSwipeRightStyle(v === '__default__' ? '' : v)}
                    options={styleOptions}
                  />
                </>
              )}
            </div>
          )}
        </div>

        {/* Right Map Tools */}
        <div className="flex flex-wrap items-center gap-1">
          <Button
            size="xs"
            variant={layersDrawerOpen ? 'subtle' : 'ghost'}
            leftIcon={<Layers className="h-3 w-3" />}
            onClick={() => setLayersDrawerOpen((v) => !v)}
          >
            {tr('Layers', '图层')} ({visibleLayers.length})
          </Button>
          <Button
            size="xs"
            variant={identifyEnabled ? 'subtle' : 'ghost'}
            leftIcon={<MousePointerClick className="h-3 w-3" />}
            onClick={() => setIdentifyEnabled((v) => !v)}
          >
            {tr('Identify', '点选查询')}
          </Button>
          <Button
            size="xs"
            variant={tileGridOverlay ? 'subtle' : 'ghost'}
            leftIcon={<Grid3x3 className="h-3 w-3" />}
            onClick={() => setTileGridOverlay((v) => !v)}
            title={tr('Toggle Tile Grid Debug Overlay', '切换瓦片网格调试叠加层')}
          >
            {tr('Tile Grid', '瓦片网格')}
          </Button>
          <Button
            size="xs"
            variant={pitch25D ? 'subtle' : 'ghost'}
            disabled={usePlainServerRaster}
            leftIcon={<Box className="h-3 w-3" />}
            onClick={() => setPitch25D((v) => !v)}
            title={tr('Toggle 2.5D Tilted View', '切换 2.5D 倾斜视角')}
          >
            2.5D
          </Button>
          <Button
            size="xs"
            variant="ghost"
            leftIcon={<Link2 className="h-3 w-3" />}
            onClick={() => setUrlsDialogOpen(true)}
          >
            {tr('Service URLs', '服务地址')}
          </Button>
          <Button
            size="xs"
            variant={attributeOpen ? 'subtle' : 'ghost'}
            leftIcon={<Table2 className="h-3 w-3" />}
            onClick={() => setAttributeOpen((v) => !v)}
          >
            {tr('Attributes', '属性表')}
          </Button>
          <Button
            size="icon-sm"
            variant="ghost"
            onClick={() => setRevisionToken((r) => r + 1)}
            title={tr('Force refresh WMS tiles', '强制刷新地图')}
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>

      {/* Main SplitPane: Top Map Stage + Bottom Integrated Virtual-Scrolling Attribute Table */}
      <div className="flex-1 overflow-hidden">
        <SplitPane
          direction="vertical"
          primary="second"
          size={attributeHeight}
          defaultSize={250}
          minSize={150}
          maxSize={520}
          secondCollapsed={!attributeOpen}
          onSizeChange={setAttributeHeight}
          first={
            <div className="relative flex h-full w-full flex-col overflow-hidden">
              <div
                ref={swipeStageRef}
                className="relative flex-1 w-full overflow-hidden bg-bg-canvas"
                onPointerMove={(e) => {
                  if (swipeDragging) updateSwipeFromClientX(e.clientX);
                }}
                onPointerUp={() => setSwipeDragging(false)}
              >
                {/* Map Rendering Surface: WebGL MapLibre OR Pure Server WMS Fallback */}
                {usePlainServerRaster ? (
                  <div
                    className="relative flex h-full w-full items-center justify-center bg-bg-panel select-none"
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
                      <div className="max-w-md rounded-lg border border-border-subtle bg-bg-surface p-5 text-center space-y-2 shadow-sm">
                        <Server className="h-6 w-6 text-accent mx-auto" />
                        <div className="text-xs font-semibold text-text-primary">
                          {tr('Authoritative Server WMS Fallback Mode', '服务端权威 WMS 回退预览模式')}
                        </div>
                        <p className="text-xs text-text-muted">
                          {tr(
                            'Toggle one or more layers in the Layers panel to fetch server-rendered WMS imagery.',
                            '请在左侧图层面板勾选任意图层以请求服务端 WMS 出图预览。',
                          )}
                        </p>
                      </div>
                    )}

                    {/* Fallback Pan/Zoom Controls */}
                    <div
                      className="absolute right-3 top-3 z-20 flex flex-col gap-1 rounded-md border border-border-default bg-bg-elevated/95 p-1 shadow-md"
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
                  </>
                )}

                {/* Swipe Split-Screen Divider & Side Labels */}
                {isSwipeMode && (
                  <>
                    <div className="pointer-events-none absolute top-3 left-1/2 -translate-x-1/2 z-20 flex items-center gap-3">
                      <Badge variant={swipeComparison === 'vector-vs-wms' ? 'warning' : 'default'}>
                        {swipeComparison === 'vector-vs-wms'
                          ? tr('Left: Vector (Approx)', '左侧: 矢量预览 (近似)')
                          : `${tr('Left Style', '左侧样式')}: ${swipeLeftStyle || 'default'}`}
                      </Badge>
                      <Badge variant="success">
                        {swipeComparison === 'vector-vs-wms'
                          ? tr('Right: Server WMS (Authoritative)', '右侧: 服务端 WMS (权威)')
                          : `${tr('Right Style', '右侧样式')}: ${swipeRightStyle || 'default'}`}
                      </Badge>
                    </div>

                    <div
                      role="slider"
                      tabIndex={0}
                      aria-label={tr('Swipe comparison divider', '卷帘对比分隔条')}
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
                      className="absolute top-0 bottom-0 z-30 w-1 -translate-x-1/2 cursor-col-resize bg-accent shadow-lg"
                    >
                      <div className="absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2 flex h-9 w-6 items-center justify-center rounded-full border-2 border-accent bg-bg-elevated text-accent shadow-md">
                        <Columns2 className="h-3.5 w-3.5" />
                      </div>
                    </div>
                  </>
                )}

                {/* Tile Grid Debug Coordinate Overlay */}
                {tileGridOverlay && (
                  <div className="pointer-events-none absolute inset-0 z-10 grid grid-cols-4 grid-rows-3 border border-accent/40">
                    {Array.from({ length: 12 }).map((_, idx) => {
                      const z = Math.max(0, Math.round(viewportStatus.zoom));
                      const col = idx % 4;
                      const row = Math.floor(idx / 4);
                      return (
                        <div
                          key={idx}
                          className="border border-dashed border-accent/35 p-1 font-mono text-[10px] text-accent/80"
                        >
                          z{z}/x{col}/y{row}
                        </div>
                      );
                    })}
                  </div>
                )}

                {/* Picking Geometry Prompt Banner */}
                {pickingGeometry && (
                  <div className="absolute top-3 left-1/2 -translate-x-1/2 z-30 flex items-center gap-2 rounded-full border border-accent bg-bg-elevated/95 px-3.5 py-1.5 text-xs shadow-lg">
                    <Crosshair className="h-3.5 w-3.5 text-accent animate-pulse" />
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
                )}

                {/* Floating Layer Visibility & Opacity Switcher Panel */}
                {layersDrawerOpen && (
                  <div className="absolute left-3 top-3 z-20 flex max-h-[calc(100%-24px)] w-68 flex-col rounded-lg border border-border-default bg-bg-elevated/95 shadow-xl backdrop-blur-xs">
                    <div className="flex items-center justify-between border-b border-border-subtle px-2.5 py-2">
                      <div className="flex items-center gap-1.5 text-xs font-semibold text-text-primary">
                        <Layers className="h-3.5 w-3.5 text-accent" />
                        <span>{tr('Map Layers', '地图图层控制')}</span>
                      </div>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => setLayersDrawerOpen(false)}
                      >
                        <X className="h-3.5 w-3.5" />
                      </Button>
                    </div>

                    <div className="flex-1 overflow-auto p-2 space-y-1.5">
                      {layerStack.length === 0 ? (
                        <div className="py-6 text-center text-xs text-text-muted">
                          {tr(
                            'No published layers yet. Import data or publish a store first.',
                            '暂无已发布图层，请先导入数据或发布数据源图层。',
                          )}
                        </div>
                      ) : (
                        layerStack.map((item, idx) => {
                          const isActive = item.layerId === activeLayerObj?.id;
                          return (
                            <div
                              key={item.layerId}
                              onClick={() => setActiveLayerId(item.layerId)}
                              className={cn(
                                'rounded-md border p-2 transition-colors cursor-pointer space-y-1.5',
                                isActive
                                  ? 'border-accent/60 bg-accent-soft/50'
                                  : 'border-border-subtle bg-bg-surface/80 hover:bg-bg-hover/70',
                              )}
                            >
                              <div className="flex items-center justify-between gap-1">
                                <div className="flex items-center gap-1.5 min-w-0">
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
                                    className="rounded p-0.5 text-text-secondary hover:text-accent cursor-pointer"
                                    title={tr('Toggle visibility', '切换可见性')}
                                  >
                                    {item.visible ? (
                                      <Eye className="h-3.5 w-3.5 text-accent" />
                                    ) : (
                                      <EyeOff className="h-3.5 w-3.5 text-text-muted" />
                                    )}
                                  </button>
                                  <span className="text-xs font-medium text-text-primary truncate">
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
                                    className="rounded p-0.5 text-text-muted hover:text-text-primary disabled:opacity-30 cursor-pointer"
                                  >
                                    <ArrowUp className="h-3 w-3" />
                                  </button>
                                  <button
                                    type="button"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      handleMoveLayer(idx, 1);
                                    }}
                                    disabled={idx === layerStack.length - 1}
                                    className="rounded p-0.5 text-text-muted hover:text-text-primary disabled:opacity-30 cursor-pointer"
                                  >
                                    <ArrowDown className="h-3 w-3" />
                                  </button>
                                  <button
                                    type="button"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      handleZoomToLayer(item.layerId);
                                    }}
                                    title={tr('Zoom to layer extent', '缩放到图层范围')}
                                    className="rounded p-0.5 text-text-muted hover:text-accent cursor-pointer"
                                  >
                                    <Maximize2 className="h-3 w-3" />
                                  </button>
                                  <button
                                    type="button"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      navigate(`/styles?layer=${encodeURIComponent(item.qualifiedName)}`);
                                    }}
                                    title={tr('Open in Style Studio', '在样式编辑器中打开')}
                                    className="rounded p-0.5 text-text-muted hover:text-accent cursor-pointer"
                                  >
                                    <Palette className="h-3 w-3" />
                                  </button>
                                </div>
                              </div>

                              <div
                                className="flex items-center gap-2"
                                onClick={(e) => e.stopPropagation()}
                              >
                                <Badge variant="secondary" className="text-[9px] py-0">
                                  {item.kind}
                                </Badge>
                                <div className="flex-1">
                                  <Slider
                                    min={0}
                                    max={100}
                                    step={5}
                                    showValue={false}
                                    value={[Math.round(item.opacity * 100)]}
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
                                <span className="font-mono text-[10px] text-text-muted w-7 text-right tabular-nums">
                                  {Math.round(item.opacity * 100)}%
                                </span>
                              </div>
                            </div>
                          );
                        })
                      )}
                    </div>
                  </div>
                )}

                {/* Click-to-Identify (GetFeatureInfo) Side Popup / Inspector */}
                {identifyResult && (
                  <div className="absolute right-3 top-14 z-20 flex max-h-[calc(100%-70px)] w-80 flex-col rounded-lg border border-border-default bg-bg-elevated/95 shadow-xl backdrop-blur-xs">
                    <div className="flex items-center justify-between border-b border-border-subtle px-3 py-2">
                      <div className="flex items-center gap-1.5 min-w-0">
                        <Info className="h-3.5 w-3.5 text-accent shrink-0" />
                        <span className="text-xs font-semibold text-text-primary truncate">
                          {tr('Identify (GetFeatureInfo)', '要素与像元查询')}
                        </span>
                      </div>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        onClick={() => setIdentifyResult(null)}
                      >
                        <X className="h-3.5 w-3.5" />
                      </Button>
                    </div>

                    <div className="border-b border-border-subtle bg-bg-panel/70 px-3 py-1.5 font-mono text-[11px] text-text-muted flex items-center justify-between tabular-nums">
                      <span>
                        {identifyResult.lng.toFixed(5)}, {identifyResult.lat.toFixed(5)}
                      </span>
                      <Badge variant="outline" className="text-[9px] py-0">
                        {identifyResult.source}
                      </Badge>
                    </div>

                    <div className="flex-1 overflow-auto p-2.5 space-y-2">
                      {identifyResult.loading ? (
                        <div className="py-6 text-center text-xs text-text-muted">
                          {tr('Querying WMS GetFeatureInfo...', '正在执行 GetFeatureInfo 查询...')}
                        </div>
                      ) : identifyResult.error ? (
                        <div className="rounded border border-status-err/40 bg-status-err/10 p-2.5 text-xs text-status-err">
                          {identifyResult.error}
                        </div>
                      ) : identifyResult.rawText ? (
                        <pre className="whitespace-pre-wrap break-all rounded border border-border-subtle bg-bg-input p-2 font-mono text-[11px] text-text-secondary">
                          {identifyResult.rawText}
                        </pre>
                      ) : identifyResult.records.length === 0 ? (
                        <div className="py-6 text-center text-xs text-text-muted">
                          {tr(
                            'No feature or raster pixel found at clicked location.',
                            '点击位置未命中任何要素或有效像元。',
                          )}
                        </div>
                      ) : (
                        identifyResult.records.map((rec) => (
                          <div
                            key={rec.id}
                            className="rounded-md border border-border-subtle bg-bg-surface p-2 space-y-1.5"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <div className="flex items-center gap-1.5 min-w-0">
                                <Badge variant={rec.isRaster ? 'info' : 'default'} className="text-[9px] py-0">
                                  {rec.isRaster ? 'RASTER PIXEL' : 'FEATURE'}
                                </Badge>
                                <span className="font-mono text-[11px] font-semibold text-text-primary truncate">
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
                                    className="rounded p-1 text-text-muted hover:text-accent cursor-pointer"
                                  >
                                    <Crosshair className="h-3 w-3" />
                                  </button>
                                )}
                                <button
                                  type="button"
                                  title={tr('Copy JSON', '复制 JSON')}
                                  onClick={() =>
                                    void copyText('Feature JSON', JSON.stringify(rec.properties, null, 2))
                                  }
                                  className="rounded p-1 text-text-muted hover:text-accent cursor-pointer"
                                >
                                  <Copy className="h-3 w-3" />
                                </button>
                              </div>
                            </div>

                            <div className="divide-y divide-border-subtle/50 text-[11px]">
                              {Object.entries(rec.properties).map(([k, v]) => (
                                <div key={k} className="flex items-start justify-between gap-2 py-1">
                                  <span className="font-mono text-text-muted shrink-0">{k}</span>
                                  <span className="font-mono text-text-primary text-right break-all">
                                    {v === null || v === undefined
                                      ? 'null'
                                      : typeof v === 'object'
                                        ? JSON.stringify(v)
                                        : String(v)}
                                  </span>
                                </div>
                              ))}
                            </div>
                          </div>
                        ))
                      )}
                    </div>
                  </div>
                )}
              </div>

              {/* CRS / Scale / BBOX Live Readout Strip */}
              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border-subtle bg-bg-surface px-3 py-1 text-[11px] font-mono text-text-muted shrink-0 tabular-nums">
                <div className="flex flex-wrap items-center gap-3">
                  <select
                    aria-label="Map CRS"
                    value={displayCrs}
                    onChange={(e) =>
                      setDisplayCrs(e.target.value as 'EPSG:3857' | 'EPSG:4326' | 'EPSG:4490')
                    }
                    className="rounded border border-border-default bg-bg-input px-1.5 py-0.5 text-[11px] text-text-primary"
                  >
                    <option value="EPSG:3857">EPSG:3857 (Web Mercator)</option>
                    <option value="EPSG:4326">EPSG:4326 (WGS84)</option>
                    <option value="EPSG:4490">EPSG:4490 (CGCS2000)</option>
                  </select>

                  <span>
                    XY: {viewportStatus.lng.toFixed(5)}, {viewportStatus.lat.toFixed(5)}
                  </span>
                  <span>
                    Z{viewportStatus.zoom.toFixed(2)} · 1:{viewportStatus.scaleDenominator.toLocaleString()}
                  </span>
                </div>

                <div className="flex items-center gap-2 min-w-0">
                  <span className="truncate max-w-[340px]" title={formattedBbox}>
                    BBOX: {formattedBbox}
                  </span>
                  <button
                    type="button"
                    onClick={() => void copyText('BBOX', formattedBbox)}
                    className="rounded p-0.5 text-text-muted hover:text-accent cursor-pointer"
                    title={tr('Copy BBOX', '复制当前范围 BBOX')}
                  >
                    <Copy className="h-3 w-3" />
                  </button>
                  {!usePlainServerRaster && (
                    <button
                      type="button"
                      onClick={() =>
                        primaryMapRef.current?.easeTo({ pitch: 0, bearing: 0, duration: 300 })
                      }
                      className="rounded p-0.5 text-text-muted hover:text-accent cursor-pointer"
                      title={tr('Reset North & Pitch', '重置指北与倾角')}
                    >
                      <Compass className="h-3 w-3" />
                    </button>
                  )}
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
          <DialogBody className="space-y-3">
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
              <div key={row.label} className="flex items-center gap-2">
                <span className="w-40 shrink-0 text-xs font-medium text-text-secondary">
                  {row.label}
                </span>
                <code className="flex-1 truncate rounded border border-border-subtle bg-bg-input px-2.5 py-1.5 font-mono text-[11px] text-text-primary">
                  {row.url}
                </code>
                <Button
                  size="xs"
                  variant="secondary"
                  leftIcon={<Copy className="h-3 w-3" />}
                  onClick={() => void copyText(row.label, row.url)}
                >
                  {tr('Copy', '复制')}
                </Button>
              </div>
            ))}

            <div className="pt-2 border-t border-border-subtle space-y-1.5">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-text-primary">
                  {tr('QGIS 3.x / PyQGIS Connection Snippet', 'QGIS 3.x / PyQGIS 连接说明与代码')}
                </span>
                <Button
                  size="xs"
                  variant="subtle"
                  leftIcon={<Copy className="h-3 w-3" />}
                  onClick={() => void copyText('QGIS Snippet', serviceBundle.qgisSnippet)}
                >
                  {tr('Copy Snippet', '复制片段')}
                </Button>
              </div>
              <pre className="max-h-44 overflow-auto rounded border border-border-subtle bg-bg-input p-2.5 font-mono text-[11px] text-text-secondary leading-relaxed">
                {serviceBundle.qgisSnippet}
              </pre>
            </div>
          </DialogBody>
        </DialogContent>
      </Dialog>
    </div>
  );
}
