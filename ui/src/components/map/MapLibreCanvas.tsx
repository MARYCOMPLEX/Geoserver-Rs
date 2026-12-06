import React, { useEffect, useMemo, useRef, useState } from 'react';
import maplibregl, { type Map as MapLibreMap, type StyleSpecification } from 'maplibre-gl';
import maplibreWorkerUrl from 'maplibre-gl/dist/maplibre-gl-csp-worker.js?url';
import { AlertTriangle, Compass, Grid3x3, Layers, Maximize2, Server } from 'lucide-react';
import { apiClient } from '@/api/client';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { Badge, Button, cn } from '@/components/ui';

// Configure locally bundled CSP worker (100% air-gapped, zero external CDN requests)
maplibregl.setWorkerUrl(maplibreWorkerUrl);

const LOCAL_CJK_IDEOGRAPH_FONT =
  "'PingFang SC', 'Noto Sans SC Variable', 'Noto Sans SC', 'Noto Sans CJK SC', 'Source Han Sans SC', 'Microsoft YaHei', sans-serif";

/**
 * Compute OGC standard scale denominator (0.28 mm standard pixel, 512px MapLibre zoom offset).
 * Matches Spec §6.1 & Backlog STY-07.
 */
export function zoomToOgcScaleDenominator(zoom: number, latitudeDeg: number, tileSize = 512): number {
  const earthCircumference = 40075016.68557849;
  const latRad = (Math.max(-85, Math.min(85, latitudeDeg)) * Math.PI) / 180;
  const metersPerPixel = (earthCircumference * Math.cos(latRad)) / (tileSize * Math.pow(2, zoom));
  return Math.max(1, Math.round(metersPerPixel / 0.00028));
}

/**
 * Detect missing WebGL or software-emulated GPU (SwiftShader / llvmpipe / Basic Render Driver)
 * so UI can automatically switch to authoritative server-side WMS raster preview (Review B4 / UIX-08).
 */
export function detectWebGLCapability(): {
  supported: boolean;
  isSoftware: boolean;
  renderer: string;
} {
  try {
    const canvas = document.createElement('canvas');
    const gl =
      (canvas.getContext('webgl2') as WebGL2RenderingContext | null) ??
      (canvas.getContext('webgl') as WebGLRenderingContext | null);
    if (!gl) {
      return { supported: false, isSoftware: true, renderer: 'none' };
    }
    const debugExt = gl.getExtension('WEBGL_debug_renderer_info');
    const renderer = debugExt
      ? String(gl.getParameter(debugExt.UNMASKED_RENDERER_WEBGL))
      : String(gl.getParameter(gl.RENDERER));
    const lower = renderer.toLowerCase();
    const isSoftware =
      lower.includes('swiftshader') ||
      lower.includes('llvmpipe') ||
      lower.includes('softpipe') ||
      lower.includes('microsoft basic render') ||
      lower.includes('mesa offscreen');
    return { supported: true, isSoftware, renderer };
  } catch {
    return { supported: false, isSoftware: true, renderer: 'error' };
  }
}

/**
 * Build a 100% offline base MapLibre style with zero external URLs.
 * Optionally attaches local server fonts/sprites and an active WMS/MVT overlay.
 */
export function createOfflineBaseStyle(
  theme: 'dark' | 'light',
  options?: {
    includeLocalGlyphs?: boolean;
    wmsLayer?: string;
    wmsStyle?: string;
    mvtLayer?: string;
  },
): StyleSpecification {
  const sources: StyleSpecification['sources'] = {};
  const layers: StyleSpecification['layers'] = [
    {
      id: 'gs-background',
      type: 'background',
      paint: {
        'background-color': theme === 'dark' ? '#0A101A' : '#E6EEF6',
      },
    },
  ];

  if (options?.wmsLayer) {
    const wmsTileUrl = apiClient.ogc
      .wmsGetMapUrl({
        layers: options.wmsLayer,
        styles: options.wmsStyle ?? '',
        crs: 'EPSG:3857',
        bbox: '{bbox-epsg-3857}',
        width: 256,
        height: 256,
        format: 'image/png',
        transparent: true,
      })
      .replace(/%7Bbbox-epsg-3857%7D/gi, '{bbox-epsg-3857}');
    sources['gs-active-wms'] = {
      type: 'raster',
      tiles: [wmsTileUrl],
      tileSize: 256,
    };
    layers.push({
      id: 'gs-active-wms-layer',
      type: 'raster',
      source: 'gs-active-wms',
      paint: { 'raster-opacity': 1 },
    });
  } else if (options?.mvtLayer) {
    sources['gs-active-mvt'] = {
      type: 'vector',
      tiles: [apiClient.ogc.mvtTileUrl(options.mvtLayer)],
      minzoom: 0,
      maxzoom: 20,
    };
  }

  return {
    version: 8,
    name: 'GeoServer-RS Offline Base',
    ...(options?.includeLocalGlyphs ? { glyphs: apiClient.ogc.fontsGlyphsUrl() } : {}),
    sources,
    layers,
  };
}

export interface MapLibreCanvasProps {
  /** Custom MapLibre StyleSpecification (must use local/offline sources only). */
  styleSpec?: StyleSpecification;
  /** Convenience qualified layer name for quick WMS or MVT preview. */
  activeLayerName?: string;
  activeStyleName?: string;
  initialCenter?: [number, number];
  initialZoom?: number;
  showTileBoundaries?: boolean;
  onMapReady?: (map: MapLibreMap) => void;
  onMapClick?: (info: { lngLat: { lng: number; lat: number }; point: { x: number; y: number } }) => void;
  overlayControls?: React.ReactNode;
  className?: string;
}

export function MapLibreCanvas({
  styleSpec,
  activeLayerName,
  activeStyleName,
  initialCenter = [104.1954, 35.8617],
  initialZoom = 3.5,
  showTileBoundaries: initialTileDebug = false,
  onMapReady,
  onMapClick,
  overlayControls,
  className,
}: MapLibreCanvasProps) {
  const theme = useWorkbenchStore((s) => s.theme);
  const locale = useWorkbenchStore((s) => s.locale);
  const isZh = locale === 'zh-CN';
  const mapPreviewMode = useWorkbenchStore((s) => s.mapPreviewMode);
  const setMapPreviewMode = useWorkbenchStore((s) => s.setMapPreviewMode);
  const serverRasterFallback = useWorkbenchStore((s) => s.serverRasterFallback);
  const setSoftwareWebGLDetected = useWorkbenchStore((s) => s.setSoftwareWebGLDetected);
  const setServerRasterFallback = useWorkbenchStore((s) => s.setServerRasterFallback);
  const setViewportStatus = useWorkbenchStore((s) => s.setViewportStatus);

  const containerRef = useRef<HTMLDivElement>(null);
  const mapRef = useRef<MapLibreMap | null>(null);
  const [tileDebug, setTileDebug] = useState(initialTileDebug);
  const [gpuInfo, setGpuInfo] = useState<{ supported: boolean; isSoftware: boolean; renderer: string }>(
    () => detectWebGLCapability(),
  );
  const [rasterBbox, setRasterBbox] = useState<string>('-180,-85,180,85');

  useEffect(() => {
    const cap = detectWebGLCapability();
    setGpuInfo(cap);
    if (!cap.supported || cap.isSoftware) {
      setSoftwareWebGLDetected(true);
    }
  }, [setSoftwareWebGLDetected]);

  const effectiveStyle = useMemo(
    () =>
      styleSpec ??
      createOfflineBaseStyle(theme, {
        wmsLayer: activeLayerName && mapPreviewMode !== 'vector' ? activeLayerName : undefined,
        wmsStyle: activeStyleName,
        mvtLayer: activeLayerName && mapPreviewMode === 'vector' ? activeLayerName : undefined,
      }),
    [styleSpec, theme, activeLayerName, activeStyleName, mapPreviewMode],
  );

  // Use server-side WMS image fallback when WebGL is unsupported or software-fallback mode is enabled
  const usePlainServerRaster = !gpuInfo.supported || serverRasterFallback;

  useEffect(() => {
    if (usePlainServerRaster || !containerRef.current) return;

    const map = new maplibregl.Map({
      container: containerRef.current,
      style: effectiveStyle,
      center: initialCenter,
      zoom: initialZoom,
      localIdeographFontFamily: LOCAL_CJK_IDEOGRAPH_FONT,
      attributionControl: false,
      pitchWithRotate: true,
    });

    map.showTileBoundaries = tileDebug;
    map.addControl(new maplibregl.NavigationControl({ visualizePitch: true }), 'top-right');
    map.addControl(new maplibregl.ScaleControl({ maxWidth: 120, unit: 'metric' }), 'bottom-left');

    const syncStatus = () => {
      const c = map.getCenter();
      const z = map.getZoom();
      const b = map.getBounds();
      setRasterBbox(
        `${b.getWest().toFixed(5)},${b.getSouth().toFixed(5)},${b.getEast().toFixed(5)},${b.getNorth().toFixed(5)}`,
      );
      setViewportStatus({
        lng: Number(c.lng.toFixed(5)),
        lat: Number(c.lat.toFixed(5)),
        zoom: Number(z.toFixed(2)),
        scaleDenominator: zoomToOgcScaleDenominator(z, c.lat),
        crs: 'EPSG:3857',
      });
    };

    map.on('load', () => {
      syncStatus();
      onMapReady?.(map);
    });
    map.on('moveend', syncStatus);
    map.on('mousemove', (e) => {
      setViewportStatus({
        lng: Number(e.lngLat.lng.toFixed(5)),
        lat: Number(e.lngLat.lat.toFixed(5)),
      });
    });
    map.on('click', (e) => {
      onMapClick?.({
        lngLat: { lng: e.lngLat.lng, lat: e.lngLat.lat },
        point: { x: e.point.x, y: e.point.y },
      });
    });

    mapRef.current = map;

    const observer = new ResizeObserver(() => {
      map.resize();
    });
    observer.observe(containerRef.current);

    return () => {
      observer.disconnect();
      map.remove();
      mapRef.current = null;
    };
    // Intentionally recreate map only when switching fallback/WebGL renderer
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [usePlainServerRaster]);

  useEffect(() => {
    const map = mapRef.current;
    if (!map) return;
    map.setStyle(effectiveStyle);
  }, [effectiveStyle]);

  useEffect(() => {
    const map = mapRef.current;
    if (!map) return;
    map.showTileBoundaries = tileDebug;
  }, [tileDebug]);

  const fallbackWmsUrl = activeLayerName
    ? apiClient.ogc.wmsGetMapUrl({
        layers: activeLayerName,
        styles: activeStyleName ?? '',
        crs: 'EPSG:4326',
        bbox: rasterBbox,
        width: 1024,
        height: 640,
        version: '1.1.1',
      })
    : null;

  const isVectorActive = mapPreviewMode === 'vector' && !usePlainServerRaster;
  const isWmsActive = mapPreviewMode === 'wms' || usePlainServerRaster;

  return (
    <div className={cn('relative h-full w-full overflow-hidden gs-map-backdrop', className)}>
      {/* Top-left Studio 2.0 floating glass HUD capsule toolbar */}
      <div
        className={cn(
          'pointer-events-none absolute left-3 top-3 z-20 flex flex-wrap items-center gap-2 [&>*]:pointer-events-auto',
          usePlainServerRaster ? 'right-3' : 'right-14',
        )}
      >
        <div className="gs-glass-hud flex max-w-full items-center gap-0.5 rounded-full p-1">
          <Button
            size="xs"
            variant={isVectorActive ? 'primary' : 'ghost'}
            disabled={!gpuInfo.supported}
            className={cn('rounded-full px-2.5', isVectorActive && 'gs-glow-accent')}
            onClick={() => {
              setServerRasterFallback(false);
              setMapPreviewMode('vector');
            }}
          >
            <Layers className="h-3.5 w-3.5" />
            <span>{isZh ? '矢量预览' : 'Vector (Approx)'}</span>
          </Button>
          <Button
            size="xs"
            variant={isWmsActive ? 'primary' : 'ghost'}
            className={cn('rounded-full px-2.5', isWmsActive && 'gs-glow-accent')}
            onClick={() => setMapPreviewMode('wms')}
          >
            <Server className="h-3.5 w-3.5" />
            <span>{isZh ? '权威 WMS' : 'WMS (Authoritative)'}</span>
          </Button>
          <span className="mx-0.5 h-3.5 w-px bg-border-default/80" aria-hidden="true" />
          <Button
            size="xs"
            variant={tileDebug ? 'subtle' : 'ghost'}
            disabled={usePlainServerRaster}
            className="rounded-full px-1.5"
            onClick={() => setTileDebug((v) => !v)}
            title={isZh ? '显示/隐藏瓦片网格边界' : 'Toggle Tile Grid Boundaries'}
          >
            <Grid3x3 className="h-3.5 w-3.5" />
          </Button>
          <Button
            size="xs"
            variant="ghost"
            disabled={usePlainServerRaster}
            className="rounded-full px-1.5"
            onClick={() => mapRef.current?.easeTo({ pitch: 0, bearing: 0, duration: 300 })}
            title={isZh ? '重置指北与倾角' : 'Reset North / Pitch'}
          >
            <Compass className="h-3.5 w-3.5" />
          </Button>
          <Button
            size="xs"
            variant="ghost"
            disabled={usePlainServerRaster}
            className="rounded-full px-1.5"
            onClick={() => mapRef.current?.fitBounds([[-180, -70], [180, 75]], { padding: 24 })}
            title={isZh ? '缩放至全球范围' : 'Zoom to World'}
          >
            <Maximize2 className="h-3.5 w-3.5" />
          </Button>
        </div>

        {gpuInfo.isSoftware && (
          <Badge
            variant="warning"
            title={
              isZh
                ? `软件 GPU (${gpuInfo.renderer}) · 服务端 WMS 回退`
                : `Software GPU (${gpuInfo.renderer}) · Server WMS Fallback`
            }
            className="gs-glass-hud max-w-full min-w-0 overflow-hidden rounded-full border-status-warn/40 bg-status-warn-soft px-2.5 py-1 text-status-warn"
          >
            <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
            <span className="min-w-0 truncate">
              {isZh
                ? `软件 GPU (${gpuInfo.renderer}) · 服务端 WMS 回退`
                : `Software GPU (${gpuInfo.renderer}) · Server WMS Fallback`}
            </span>
          </Badge>
        )}

        {overlayControls}
      </div>

      {usePlainServerRaster ? (
        <div className="flex h-full w-full flex-col items-center justify-center p-6 text-center">
          {fallbackWmsUrl ? (
            <div className="gs-card-elevated flex max-h-full max-w-full items-center justify-center overflow-hidden rounded-2xl border border-border-default bg-bg-surface p-2">
              <img
                src={fallbackWmsUrl}
                alt={activeLayerName ?? (isZh ? 'WMS 服务端预览' : 'WMS Server Preview')}
                className="max-h-full max-w-full rounded-xl bg-bg-panel object-contain"
              />
            </div>
          ) : (
            <div className="gs-card-elevated max-w-md space-y-3 rounded-2xl border border-border-default bg-bg-surface/95 p-6 backdrop-blur-sm">
              <div className="mx-auto flex h-10 w-10 items-center justify-center rounded-xl border border-accent/25 bg-accent-soft text-accent">
                <Server className="h-5 w-5" />
              </div>
              <div className="space-y-1.5">
                <div className="text-[15px] font-semibold tracking-tight text-text-primary">
                  {isZh ? '服务端权威栅格预览模式' : 'Server-Side Authoritative Raster Preview Mode'}
                </div>
                <p className="text-[13px] leading-relaxed text-text-secondary">
                  {isZh
                    ? '当前环境未启用 WebGL 硬件加速或已开启栅格回退模式。请在左侧选择图层，以通过服务端 WMS GetMap 渲染权威栅格预览。'
                    : 'WebGL hardware acceleration is unavailable or raster fallback is enabled. Select a layer from the catalog tree to render an authoritative server-side WMS GetMap preview.'}
                </p>
              </div>
              <div className="inline-flex max-w-full items-center gap-1.5 rounded-full border border-border-subtle bg-bg-panel px-3 py-1 font-mono text-xs text-text-muted">
                <span className="truncate">
                  {isZh ? `渲染器：${gpuInfo.renderer}` : `GPU: ${gpuInfo.renderer}`}
                </span>
              </div>
              {gpuInfo.supported && (
                <div className="pt-1">
                  <Button
                    size="sm"
                    variant="outline"
                    className="rounded-full px-3.5"
                    onClick={() => setServerRasterFallback(false)}
                  >
                    {isZh ? '强制启用 MapLibre WebGL 视图' : 'Force Enable MapLibre WebGL'}
                  </Button>
                </div>
              )}
            </div>
          )}
        </div>
      ) : (
        <div ref={containerRef} className="h-full w-full" />
      )}
    </div>
  );
}
