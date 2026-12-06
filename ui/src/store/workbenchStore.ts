import { create } from 'zustand';
import {
  LOCALE_STORAGE_KEY,
  applyLocaleToDocument,
  detectInitialLocale,
  normalizeLocaleCode,
  type LocaleCode,
} from '@/i18n/locales';
import { ensureLocaleLoaded } from '@/i18n';

export type { LocaleCode } from '@/i18n/locales';
export type ThemeMode = 'dark' | 'light';
export type ThemePreference = ThemeMode | 'system';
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
  themePreference: ThemePreference;
  locale: LocaleCode;
  localeRevision: number;

  /** Layout panel sizes and visibility */
  navCollapsed: boolean;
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
  setThemePreference: (preference: ThemePreference) => void;
  toggleTheme: () => void;
  setLocale: (locale: LocaleCode) => void;
  setNavCollapsed: (collapsed: boolean) => void;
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
const LOCALE_KEY = LOCALE_STORAGE_KEY;

function getSystemTheme(): ThemeMode {
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return 'dark';
}

export function resolveThemePreference(preference: ThemePreference): ThemeMode {
  return preference === 'system' ? getSystemTheme() : preference;
}

function readInitialThemePreference(): ThemePreference {
  try {
    const saved = window.localStorage.getItem(THEME_KEY);
    if (saved === 'light' || saved === 'dark' || saved === 'system') return saved;
  } catch {
    // ignore
  }
  return 'dark';
}

function readInitialLocale(): LocaleCode {
  try {
    const saved = window.localStorage.getItem(LOCALE_KEY);
    if (saved) return normalizeLocaleCode(saved);
  } catch {
    // ignore
  }
  return detectInitialLocale();
}

export function applyThemeToDocument(theme: ThemeMode): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  const isDark = theme === 'dark';
  root.classList.toggle('dark', isDark);
  root.dataset.theme = isDark ? 'dark' : 'light';
  root.style.colorScheme = isDark ? 'dark' : 'light';
}

const initialThemePreference = readInitialThemePreference();
const initialTheme = resolveThemePreference(initialThemePreference);

export const useWorkbenchStore = create<WorkbenchState>((set, get) => ({
  theme: initialTheme,
  themePreference: initialThemePreference,
  locale: readInitialLocale(),
  localeRevision: 0,

  navCollapsed: false,
  sidebarOpen: false,
  sidebarWidth: 268,
  inspectorOpen: false,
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
    set({ theme, themePreference: theme });
  },

  setThemePreference: (themePreference) => {
    const resolvedTheme = resolveThemePreference(themePreference);
    applyThemeToDocument(resolvedTheme);
    try {
      window.localStorage.setItem(THEME_KEY, themePreference);
    } catch {
      // ignore
    }
    set({ themePreference, theme: resolvedTheme });
  },

  toggleTheme: () => {
    const next: ThemeMode = get().theme === 'dark' ? 'light' : 'dark';
    get().setTheme(next);
  },

  setLocale: (rawLocale) => {
    const locale = normalizeLocaleCode(rawLocale);
    try {
      window.localStorage.setItem(LOCALE_KEY, locale);
    } catch {
      // ignore
    }
    applyLocaleToDocument(locale);
    set({ locale });
    void ensureLocaleLoaded(locale).then(() => {
      set((state) => ({ localeRevision: state.localeRevision + 1 }));
    });
  },

  setNavCollapsed: (navCollapsed) => set({ navCollapsed }),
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

// Keep resolved theme synced automatically when preference is 'system'
if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
  const mediaQuery = window.matchMedia('(prefers-color-scheme: dark)');
  const handleSystemColorSchemeChange = (event: MediaQueryListEvent) => {
    const state = useWorkbenchStore.getState();
    if (state.themePreference !== 'system') return;
    const nextTheme: ThemeMode = event.matches ? 'dark' : 'light';
    applyThemeToDocument(nextTheme);
    useWorkbenchStore.setState({ theme: nextTheme });
  };

  if (typeof mediaQuery.addEventListener === 'function') {
    mediaQuery.addEventListener('change', handleSystemColorSchemeChange);
  }
}
