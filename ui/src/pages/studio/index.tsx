import { registerPages } from '@/router/registry';
import { DashboardPage } from './DashboardPage';
import { MapStudioPage } from './MapStudioPage';
import { StyleStudioPage } from './StyleStudioPage';
import { ResourcesManagerPage } from './ResourcesManagerPage';
import { OgcDemoBuilderPage } from './OgcDemoBuilderPage';

export {
  DashboardPage,
  MapStudioPage,
  StyleStudioPage,
  ResourcesManagerPage,
  OgcDemoBuilderPage,
};

/**
 * Registers all GeoServer-RS Studio workbench pages:
 * - dashboard: Live server telemetry, sidecar/remote indicator, SSE catalog feed & quick actions
 * - map: Interactive 2D/2.5D Vector vs Authoritative WMS preview, Swipe Compare, GetFeatureInfo & Attribute Table
 * - styles: Split-pane Visual + Thematic Wizard + Monaco SLD/MapLibre editor, Server Preview, Legend & ConversionReport
 * - resources: Offline SVG icons, fonts & MiniJinja templates manager
 * - demo: Interactive WMS/WFS/WCS/WMTS/OGC API request builder & QGIS connection guide
 */
export function registerStudioPages(): void {
  registerPages({
    dashboard: DashboardPage,
    map: MapStudioPage,
    styles: StyleStudioPage,
    resources: ResourcesManagerPage,
    demo: OgcDemoBuilderPage,
  });
}
