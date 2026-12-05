import { create } from 'zustand';

export type ThemeMode = 'dark' | 'light';
export type LocaleCode = 'zh-CN' | 'en-US';
export type InspectorTab = 'layer' | 'style' | 'code' | 'acl';
export type BottomDrawerTab = 'attributes' | 'waterfall' | 'logs' | 'report';
export type MapPreviewMode = 'vector' | 'wms' | 'swipe' | 'tile-grid';

export type CatalogEntityKind =
  | 'workspace'
  | 'store'
  | 'layer'
  | 'layerGroup'
  | 'style'
  | 'aclRule';

export interface SelectedEntity {
  kind: CatalogEntityKind;
  id: string;
  name: string;
  workspaceId?: string;
  workspaceName?: string;
}

export interface MapViewportStatus {
  lng: number;
  lat: number;
  zoom: number;
  scaleDenominator: number;
  crs: string;
}

interface WorkbenchState {
  theme: ThemeMode;
  locale: LocaleCode;

  /** Layout panel sizes and visibility */
  sidebarOpen: boolean;
  sidebarWidth: number;
  inspectorOpen: boolean;
  inspectorWidth: number;
  inspectorTab: InspectorTab;
  bottomDrawerOpen: boolean;
  bottomDrawerHeight: number;
  bottomDrawerTab: BottomDrawerTab;

  /** Selection & preview state shared between sidebar, central workspace, inspector & drawer */
  selectedEntity: SelectedEntity | null;
  catalogSearchQuery: string;
  mapPreviewMode: MapPreviewMode;
  softwareWebGLDetected: boolean;
  serverRasterFallback: boolean;
  viewportStatus: MapViewportStatus;

  /** Global modals & overlays */
  commandPaletteOpen: boolean;
  remoteModalOpen: boolean;
  syncModalOpen: boolean;

  setTheme: (theme: ThemeMode) => void;
  toggleTheme: () => void;
  setLocale: (locale: LocaleCode) => void;
  setSidebarOpen: (open: boolean) => void;
  setSidebarWidth: (width: number) => void;
  setInspectorOpen: (open: boolean) => void;
  setInspectorWidth: (width: number) => void;
  setInspectorTab: (tab: InspectorTab) => void;
  setBottomDrawerOpen: (open: boolean) => void;
  setBottomDrawerHeight: (height: number) => void;
  setBottomDrawerTab: (tab: BottomDrawerTab) => void;
  setSelectedEntity: (entity: SelectedEntity | null) => void;
  setCatalogSearchQuery: (query: string) => void;
  setMapPreviewMode: (mode: MapPreviewMode) => void;
  setSoftwareWebGLDetected: (detected: boolean) => void;
  setServerRasterFallback: (enabled: boolean) => void;
  setViewportStatus: (status: Partial<MapViewportStatus>) => void;
  setCommandPaletteOpen: (open: boolean) => void;
  setRemoteModalOpen: (open: boolean) => void;
  setSyncModalOpen: (open: boolean) => void;
}

const THEME_KEY = 'geoserver_rs.theme';
const LOCALE_KEY = 'geoserver_rs.locale';

function readInitialTheme(): ThemeMode {
  try {
    const saved = window.localStorage.getItem(THEME_KEY);
    if (saved === 'light' || saved === 'dark') return saved;
  } catch {
    // ignore
  }
  return 'dark';
}

function readInitialLocale(): LocaleCode {
  try {
    const saved = window.localStorage.getItem(LOCALE_KEY);
    if (saved === 'zh-CN' || saved === 'en-US') return saved;
  } catch {
    // ignore
  }
  const nav = typeof navigator !== 'undefined' ? navigator.language : 'zh-CN';
  return nav.toLowerCase().startsWith('zh') ? 'zh-CN' : 'en-US';
}

export function applyThemeToDocument(theme: ThemeMode): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  if (theme === 'dark') {
    root.classList.add('dark');
  } else {
    root.classList.remove('dark');
  }
}

export const useWorkbenchStore = create<WorkbenchState>((set, get) => ({
  theme: readInitialTheme(),
  locale: readInitialLocale(),

  sidebarOpen: true,
  sidebarWidth: 268,
  inspectorOpen: true,
  inspectorWidth: 320,
  inspectorTab: 'layer',
  bottomDrawerOpen: false,
  bottomDrawerHeight: 240,
  bottomDrawerTab: 'attributes',

  selectedEntity: null,
  catalogSearchQuery: '',
  mapPreviewMode: 'vector',
  softwareWebGLDetected: false,
  serverRasterFallback: false,
  viewportStatus: {
    lng: 104.1954,
    lat: 35.8617,
    zoom: 3.5,
    scaleDenominator: 35000000,
    crs: 'EPSG:3857',
  },

  commandPaletteOpen: false,
  remoteModalOpen: false,
  syncModalOpen: false,

  setTheme: (theme) => {
    applyThemeToDocument(theme);
    try {
      window.localStorage.setItem(THEME_KEY, theme);
    } catch {
      // ignore
    }
    set({ theme });
  },

  toggleTheme: () => {
    const next = get().theme === 'dark' ? 'light' : 'dark';
    get().setTheme(next);
  },

  setLocale: (locale) => {
    try {
      window.localStorage.setItem(LOCALE_KEY, locale);
    } catch {
      // ignore
    }
    if (typeof document !== 'undefined') {
      document.documentElement.lang = locale;
    }
    set({ locale });
  },

  setSidebarOpen: (sidebarOpen) => set({ sidebarOpen }),
  setSidebarWidth: (sidebarWidth) => set({ sidebarWidth: Math.max(200, Math.min(480, sidebarWidth)) }),
  setInspectorOpen: (inspectorOpen) => set({ inspectorOpen }),
  setInspectorWidth: (inspectorWidth) =>
    set({ inspectorWidth: Math.max(240, Math.min(560, inspectorWidth)) }),
  setInspectorTab: (inspectorTab) => set({ inspectorTab, inspectorOpen: true }),
  setBottomDrawerOpen: (bottomDrawerOpen) => set({ bottomDrawerOpen }),
  setBottomDrawerHeight: (bottomDrawerHeight) =>
    set({ bottomDrawerHeight: Math.max(140, Math.min(520, bottomDrawerHeight)) }),
  setBottomDrawerTab: (bottomDrawerTab) => set({ bottomDrawerTab, bottomDrawerOpen: true }),
  setSelectedEntity: (selectedEntity) => set({ selectedEntity }),
  setCatalogSearchQuery: (catalogSearchQuery) => set({ catalogSearchQuery }),
  setMapPreviewMode: (mapPreviewMode) => set({ mapPreviewMode }),
  setSoftwareWebGLDetected: (softwareWebGLDetected) =>
    set((state) => ({
      softwareWebGLDetected,
      serverRasterFallback: softwareWebGLDetected ? true : state.serverRasterFallback,
      mapPreviewMode: softwareWebGLDetected ? 'wms' : state.mapPreviewMode,
    })),
  setServerRasterFallback: (serverRasterFallback) =>
    set({
      serverRasterFallback,
      mapPreviewMode: serverRasterFallback ? 'wms' : 'vector',
    }),
  setViewportStatus: (partial) =>
    set((state) => ({
      viewportStatus: { ...state.viewportStatus, ...partial },
    })),
  setCommandPaletteOpen: (commandPaletteOpen) => set({ commandPaletteOpen }),
  setRemoteModalOpen: (remoteModalOpen) => set({ remoteModalOpen }),
  setSyncModalOpen: (syncModalOpen) => set({ syncModalOpen }),
}));
