import { useSearchParams } from 'react-router-dom';
import { MapLibreCanvas } from '@/components/map';
import { registerPages } from '@/router/registry';
import { useWorkbenchStore } from '@/store/workbenchStore';

/**
 * Built-in minimal Studio Map canvas fallback so `/map` renders live MapLibre
 * out-of-the-box before the dedicated Studio page worker plugs in full views.
 */
function DefaultStudioMapPage() {
  const [searchParams] = useSearchParams();
  const selectedEntity = useWorkbenchStore((s) => s.selectedEntity);
  const activeLayer =
    searchParams.get('layer') ??
    (selectedEntity?.kind === 'layer' || selectedEntity?.kind === 'layerGroup'
      ? selectedEntity.name
      : undefined);

  return <MapLibreCanvas activeLayerName={activeLayer} />;
}

/**
 * Extension hook for the Studio UI page worker.
 * Replace or extend `registerPages(...)` inside this module to plug in:
 * dashboard, map, workspaces, stores, layers, layer-groups, styles, resources, import.
 */
export function registerStudioPages(): void {
  registerPages({
    map: DefaultStudioMapPage,
  });
}
