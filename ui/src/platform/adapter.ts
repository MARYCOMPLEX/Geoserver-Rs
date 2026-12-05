/**
 * GeoServer-RS Platform Adapter (Spec §2.3, §9.2, Review B3/B4/R13, Backlog UI-05, DSK-04..DSK-32)
 *
 * Dual-runtime abstraction isolating Tauri v2 Desktop IPC capabilities from
 * standard Web Browser fallbacks so all Studio & Admin pages are 100% portable.
 */

export type RuntimePlatform = 'tauri' | 'browser';

export type EngineLifecycleState =
  | 'starting'
  | 'ready'
  | 'restarting'
  | 'crashed'
  | 'safe_mode'
  | 'stopped'
  | 'incompatible';

/**
 * Desktop local gs-server sidecar session delivered strictly via Tauri IPC
 * (never placed in URL query parameters per Review B3 / AUTH-13).
 */
export interface LocalEngineSession {
  baseUrl: string;
  token: string;
  port: number;
  version: string;
  pid: number;
  dataDir: string;
  safeMode: boolean;
  state: EngineLifecycleState;
  lanSharingEnabled?: boolean;
  keepRunningOnClose?: boolean;
}

export interface EngineLifecycleEvent {
  type: 'ready' | 'restarted' | 'crashed' | 'safe_mode' | 'stopped' | 'incompatible' | 'log';
  session?: LocalEngineSession;
  exitCode?: number | null;
  message?: string;
  recentLogs?: string[];
  timestamp: string;
}

export interface NativeFileDropEvent {
  /** Native absolute paths (populated in Tauri desktop mode for zero-copy layer registration). */
  paths: string[];
  /** Browser File objects (populated in browser fallback mode for chunked upload). */
  files: File[];
  position?: { x: number; y: number };
}

export interface FileDialogOptions {
  title?: string;
  multiple?: boolean;
  directory?: boolean;
  filters?: Array<{ name: string; extensions: string[] }>;
}

export interface FileSelectionResult {
  cancelled: boolean;
  /** Populated in Tauri desktop mode. */
  paths: string[];
  /** Populated in browser fallback mode. */
  files: File[];
}

export interface SaveFileOptions {
  defaultFileName: string;
  content: string | Uint8Array | Blob;
  mimeType?: string;
  filters?: Array<{ name: string; extensions: string[] }>;
}

export type RemoteAuthKind = 'bearer' | 'api_key' | 'basic' | 'oidc';

export interface RemoteInstanceProfile {
  id: string;
  name: string;
  baseUrl: string;
  authKind: RemoteAuthKind;
  username?: string;
  environment?: 'production' | 'staging' | 'development' | 'custom';
  tlsVerify?: boolean;
  createdAt: string;
  lastConnectedAt?: string;
}

export interface TrayEngineStatus {
  supported: boolean;
  running: boolean;
  port?: number;
  keepRunningOnClose: boolean;
  lanSharingEnabled: boolean;
  lanBindAddress?: string;
  serviceInstalled?: boolean;
}

export interface LanSharingConfig {
  enabled: boolean;
  bindAddress?: string;
  enableTls?: boolean;
}

export interface PlatformAdapter {
  readonly runtime: RuntimePlatform;
  isDesktop(): boolean;

  /** Local gs-server sidecar session management (B3 / D-13 / DSK-04 / DSK-32) */
  getLocalEngineSession(): Promise<LocalEngineSession | null>;
  restartLocalEngine(options?: { safeMode?: boolean; dataDir?: string }): Promise<LocalEngineSession | null>;
  getEngineLogs(tail?: number): Promise<string[]>;
  onEngineEvent(listener: (event: EngineLifecycleEvent) => void): () => void;

  /** File drag-and-drop & file pickers (DSK-05 / DSK-06 / IMP-01 / IMP-02) */
  onFileDrop(listener: (event: NativeFileDropEvent) => void): () => void;
  openFileDialog(options?: FileDialogOptions): Promise<FileSelectionResult>;
  saveFileDialog(options: SaveFileOptions): Promise<boolean>;

  /** Remote server profiles & secure credential storage (DSK-10 / SYNC-01) */
  listRemoteProfiles(): Promise<RemoteInstanceProfile[]>;
  saveRemoteProfile(profile: RemoteInstanceProfile, secret?: string): Promise<void>;
  getRemoteProfileSecret(profileId: string): Promise<string | null>;
  deleteRemoteProfile(profileId: string): Promise<void>;

  /** Desktop shell, system tray & clipboard integration */
  getTrayStatus(): Promise<TrayEngineStatus>;
  setKeepRunningOnClose(enabled: boolean): Promise<void>;
  setLanSharing(config: LanSharingConfig): Promise<void>;
  copyToClipboard(text: string): Promise<void>;
}

/* -------------------------------------------------------------------------- */
/* Internal Tauri v2 runtime bridge types (no hard build dependency required) */
/* -------------------------------------------------------------------------- */

interface TauriEventPayload<T = unknown> {
  event: string;
  id: number;
  payload: T;
}

type TauriUnlistenFn = () => void;

interface TauriInternals {
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  transformCallback?: (callback: (response: unknown) => void, once?: boolean) => number;
}

interface TauriEventModule {
  listen: <T = unknown>(
    event: string,
    handler: (event: TauriEventPayload<T>) => void,
  ) => Promise<TauriUnlistenFn>;
}

interface WindowWithTauri extends Window {
  __TAURI_INTERNALS__?: TauriInternals;
  __TAURI__?: {
    core?: { invoke: TauriInternals['invoke'] };
    event?: TauriEventModule;
  };
}

function getTauriInvoke(): TauriInternals['invoke'] | null {
  if (typeof window === 'undefined') return null;
  const w = window as WindowWithTauri;
  return w.__TAURI_INTERNALS__?.invoke ?? w.__TAURI__?.core?.invoke ?? null;
}

function getTauriEventListen(): TauriEventModule['listen'] | null {
  if (typeof window === 'undefined') return null;
  const w = window as WindowWithTauri;
  return w.__TAURI__?.event?.listen ?? null;
}

export function isTauriRuntime(): boolean {
  return getTauriInvoke() !== null;
}

/* -------------------------------------------------------------------------- */
/* Storage constants                                                          */
/* -------------------------------------------------------------------------- */

const PROFILES_STORAGE_KEY = 'geoserver_rs.remote_profiles.v1';
const SESSION_SECRETS_PREFIX = 'geoserver_rs.session_secret.';

function readProfilesFromStorage(): RemoteInstanceProfile[] {
  try {
    const raw = window.localStorage.getItem(PROFILES_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as RemoteInstanceProfile[]) : [];
  } catch {
    return [];
  }
}

function writeProfilesToStorage(profiles: RemoteInstanceProfile[]): void {
  try {
    window.localStorage.setItem(PROFILES_STORAGE_KEY, JSON.stringify(profiles));
  } catch {
    // Ignore storage quota errors in restricted WebViews
  }
}

/* -------------------------------------------------------------------------- */
/* TauriPlatformAdapter (Native Desktop Shell)                                */
/* -------------------------------------------------------------------------- */

export class TauriPlatformAdapter implements PlatformAdapter {
  readonly runtime: RuntimePlatform = 'tauri';

  isDesktop(): boolean {
    return true;
  }

  private async invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
    const invoker = getTauriInvoke();
    if (!invoker) {
      throw new Error(`Tauri IPC unavailable while calling command "${cmd}"`);
    }
    return invoker<T>(cmd, args);
  }

  async getLocalEngineSession(): Promise<LocalEngineSession | null> {
    try {
      return await this.invoke<LocalEngineSession>('get_engine_session');
    } catch {
      return null;
    }
  }

  async restartLocalEngine(options?: {
    safeMode?: boolean;
    dataDir?: string;
  }): Promise<LocalEngineSession | null> {
    return this.invoke<LocalEngineSession>('restart_engine', {
      safeMode: options?.safeMode ?? false,
      dataDir: options?.dataDir ?? null,
    });
  }

  async getEngineLogs(tail = 200): Promise<string[]> {
    try {
      return await this.invoke<string[]>('get_engine_logs', { tail });
    } catch {
      return [];
    }
  }

  onEngineEvent(listener: (event: EngineLifecycleEvent) => void): () => void {
    const listen = getTauriEventListen();
    if (!listen) {
      const domHandler = (ev: Event) => {
        const custom = ev as CustomEvent<EngineLifecycleEvent>;
        if (custom.detail) listener(custom.detail);
      };
      window.addEventListener('geoserver-rs:engine-event', domHandler);
      return () => window.removeEventListener('geoserver-rs:engine-event', domHandler);
    }

    let disposed = false;
    const unlisteners: TauriUnlistenFn[] = [];
    const channels: Array<{ name: string; type: EngineLifecycleEvent['type'] }> = [
      { name: 'engine:ready', type: 'ready' },
      { name: 'engine:restarted', type: 'restarted' },
      { name: 'engine:crashed', type: 'crashed' },
      { name: 'engine:safe-mode', type: 'safe_mode' },
      { name: 'engine:stopped', type: 'stopped' },
      { name: 'engine:incompatible', type: 'incompatible' },
    ];

    for (const ch of channels) {
      void listen<Partial<EngineLifecycleEvent>>(ch.name, (ev) => {
        if (disposed) return;
        listener({
          type: ev.payload.type ?? ch.type,
          session: ev.payload.session,
          exitCode: ev.payload.exitCode,
          message: ev.payload.message,
          recentLogs: ev.payload.recentLogs,
          timestamp: ev.payload.timestamp ?? new Date().toISOString(),
        });
      }).then((unlisten) => {
        if (disposed) {
          unlisten();
        } else {
          unlisteners.push(unlisten);
        }
      });
    }

    return () => {
      disposed = true;
      for (const fn of unlisteners) fn();
    };
  }

  onFileDrop(listener: (event: NativeFileDropEvent) => void): () => void {
    const listen = getTauriEventListen();
    let disposed = false;
    let unlistenTauri: TauriUnlistenFn | null = null;

    if (listen) {
      void listen<{ paths?: string[]; position?: { x: number; y: number } }>(
        'tauri://drag-drop',
        (ev) => {
          if (disposed) return;
          const paths = ev.payload?.paths ?? [];
          if (paths.length > 0) {
            listener({
              paths,
              files: [],
              position: ev.payload.position,
            });
          }
        },
      ).then((fn) => {
        if (disposed) fn();
        else unlistenTauri = fn;
      });
    }

    // Also handle custom bridge event for desktop testing
    const domHandler = (ev: Event) => {
      const custom = ev as CustomEvent<NativeFileDropEvent>;
      if (custom.detail) listener(custom.detail);
    };
    window.addEventListener('geoserver-rs:native-drop', domHandler);

    return () => {
      disposed = true;
      unlistenTauri?.();
      window.removeEventListener('geoserver-rs:native-drop', domHandler);
    };
  }

  async openFileDialog(options?: FileDialogOptions): Promise<FileSelectionResult> {
    try {
      const paths = await this.invoke<string[] | null>('pick_files', {
        title: options?.title ?? null,
        multiple: options?.multiple ?? true,
        directory: options?.directory ?? false,
        filters: options?.filters ?? [],
      });
      if (!paths || paths.length === 0) {
        return { cancelled: true, paths: [], files: [] };
      }
      return { cancelled: false, paths, files: [] };
    } catch {
      // Fallback to browser file input if command is not registered yet
      return openBrowserFileInput(options);
    }
  }

  async saveFileDialog(options: SaveFileOptions): Promise<boolean> {
    try {
      const bytes = await toByteArray(options.content);
      return await this.invoke<boolean>('save_file', {
        defaultFileName: options.defaultFileName,
        content: Array.from(bytes),
        filters: options.filters ?? [],
      });
    } catch {
      return triggerBrowserDownload(options);
    }
  }

  async listRemoteProfiles(): Promise<RemoteInstanceProfile[]> {
    try {
      return await this.invoke<RemoteInstanceProfile[]>('list_remote_profiles');
    } catch {
      return readProfilesFromStorage();
    }
  }

  async saveRemoteProfile(profile: RemoteInstanceProfile, secret?: string): Promise<void> {
    const profiles = await this.listRemoteProfiles();
    const next = [...profiles.filter((p) => p.id !== profile.id), profile];
    try {
      await this.invoke<void>('save_remote_profile', { profile });
    } catch {
      writeProfilesToStorage(next);
    }
    if (secret !== undefined && secret.length > 0) {
      try {
        await this.invoke<void>('keyring_set', {
          service: 'geoserver-rs-studio',
          account: profile.id,
          secret,
        });
      } catch {
        window.sessionStorage.setItem(`${SESSION_SECRETS_PREFIX}${profile.id}`, secret);
      }
    }
  }

  async getRemoteProfileSecret(profileId: string): Promise<string | null> {
    try {
      return await this.invoke<string | null>('keyring_get', {
        service: 'geoserver-rs-studio',
        account: profileId,
      });
    } catch {
      return window.sessionStorage.getItem(`${SESSION_SECRETS_PREFIX}${profileId}`);
    }
  }

  async deleteRemoteProfile(profileId: string): Promise<void> {
    const profiles = await this.listRemoteProfiles();
    const next = profiles.filter((p) => p.id !== profileId);
    try {
      await this.invoke<void>('delete_remote_profile', { id: profileId });
    } catch {
      writeProfilesToStorage(next);
    }
    try {
      await this.invoke<void>('keyring_delete', {
        service: 'geoserver-rs-studio',
        account: profileId,
      });
    } catch {
      window.sessionStorage.removeItem(`${SESSION_SECRETS_PREFIX}${profileId}`);
    }
  }

  async getTrayStatus(): Promise<TrayEngineStatus> {
    try {
      return await this.invoke<TrayEngineStatus>('get_tray_status');
    } catch {
      return {
        supported: true,
        running: true,
        keepRunningOnClose: false,
        lanSharingEnabled: false,
      };
    }
  }

  async setKeepRunningOnClose(enabled: boolean): Promise<void> {
    await this.invoke<void>('set_keep_running_on_close', { enabled });
  }

  async setLanSharing(config: LanSharingConfig): Promise<void> {
    await this.invoke<void>('set_lan_sharing', { ...config });
  }

  async copyToClipboard(text: string): Promise<void> {
    await writeClipboardText(text);
  }
}

/* -------------------------------------------------------------------------- */
/* BrowserPlatformAdapter (Headless Server Web Console Fallback)              */
/* -------------------------------------------------------------------------- */

export class BrowserPlatformAdapter implements PlatformAdapter {
  readonly runtime: RuntimePlatform = 'browser';

  isDesktop(): boolean {
    return false;
  }

  async getLocalEngineSession(): Promise<LocalEngineSession | null> {
    // In server/browser mode, API traffic goes to same-origin (or active remote instance).
    return null;
  }

  async restartLocalEngine(): Promise<LocalEngineSession | null> {
    return null;
  }

  async getEngineLogs(): Promise<string[]> {
    return [];
  }

  onEngineEvent(): () => void {
    return () => {};
  }

  onFileDrop(listener: (event: NativeFileDropEvent) => void): () => void {
    const onDragOver = (e: DragEvent) => {
      if (e.dataTransfer?.types.includes('Files')) {
        e.preventDefault();
      }
    };
    const onDrop = (e: DragEvent) => {
      if (!e.dataTransfer?.files || e.dataTransfer.files.length === 0) return;
      e.preventDefault();
      const files = Array.from(e.dataTransfer.files);
      listener({
        paths: [],
        files,
        position: { x: e.clientX, y: e.clientY },
      });
    };

    window.addEventListener('dragover', onDragOver);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('drop', onDrop);
    };
  }

  async openFileDialog(options?: FileDialogOptions): Promise<FileSelectionResult> {
    return openBrowserFileInput(options);
  }

  async saveFileDialog(options: SaveFileOptions): Promise<boolean> {
    return triggerBrowserDownload(options);
  }

  async listRemoteProfiles(): Promise<RemoteInstanceProfile[]> {
    return readProfilesFromStorage();
  }

  async saveRemoteProfile(profile: RemoteInstanceProfile, secret?: string): Promise<void> {
    const profiles = readProfilesFromStorage();
    const next = [...profiles.filter((p) => p.id !== profile.id), profile];
    writeProfilesToStorage(next);
    // Keep secrets scoped to sessionStorage in browser mode (never persisted in localStorage)
    if (secret !== undefined && secret.length > 0) {
      window.sessionStorage.setItem(`${SESSION_SECRETS_PREFIX}${profile.id}`, secret);
    }
  }

  async getRemoteProfileSecret(profileId: string): Promise<string | null> {
    return window.sessionStorage.getItem(`${SESSION_SECRETS_PREFIX}${profileId}`);
  }

  async deleteRemoteProfile(profileId: string): Promise<void> {
    const profiles = readProfilesFromStorage();
    writeProfilesToStorage(profiles.filter((p) => p.id !== profileId));
    window.sessionStorage.removeItem(`${SESSION_SECRETS_PREFIX}${profileId}`);
  }

  async getTrayStatus(): Promise<TrayEngineStatus> {
    return {
      supported: false,
      running: true,
      keepRunningOnClose: false,
      lanSharingEnabled: false,
    };
  }

  async setKeepRunningOnClose(): Promise<void> {
    // No-op in browser runtime
  }

  async setLanSharing(): Promise<void> {
    // No-op in browser runtime
  }

  async copyToClipboard(text: string): Promise<void> {
    await writeClipboardText(text);
  }
}

/* -------------------------------------------------------------------------- */
/* Helpers & Singleton Detection                                              */
/* -------------------------------------------------------------------------- */

function openBrowserFileInput(options?: FileDialogOptions): Promise<FileSelectionResult> {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.multiple = options?.multiple ?? true;
    if (options?.directory) {
      input.setAttribute('webkitdirectory', '');
      input.setAttribute('directory', '');
    }
    if (options?.filters && options.filters.length > 0) {
      const exts = options.filters
        .flatMap((f) => f.extensions)
        .map((ext) => (ext.startsWith('.') ? ext : `.${ext}`));
      if (exts.length > 0) {
        input.accept = exts.join(',');
      }
    }

    let settled = false;
    const finish = (files: File[]) => {
      if (settled) return;
      settled = true;
      resolve({
        cancelled: files.length === 0,
        paths: [],
        files,
      });
    };

    input.addEventListener('change', () => {
      finish(input.files ? Array.from(input.files) : []);
    });
    input.addEventListener('cancel', () => finish([]));
    input.click();
  });
}

async function toByteArray(content: string | Uint8Array | Blob): Promise<Uint8Array> {
  if (content instanceof Uint8Array) return content;
  if (typeof content === 'string') return new TextEncoder().encode(content);
  return new Uint8Array(await content.arrayBuffer());
}

function triggerBrowserDownload(options: SaveFileOptions): boolean {
  const blob =
    options.content instanceof Blob
      ? options.content
      : new Blob(
          [
            typeof options.content === 'string'
              ? options.content
              : new Uint8Array(options.content),
          ],
          { type: options.mimeType ?? 'application/octet-stream' },
        );
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = options.defaultFileName;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  return true;
}

async function writeClipboardText(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.style.position = 'fixed';
  ta.style.opacity = '0';
  document.body.appendChild(ta);
  ta.select();
  document.execCommand('copy');
  ta.remove();
}

let cachedAdapter: PlatformAdapter | null = null;

export function getPlatformAdapter(): PlatformAdapter {
  if (!cachedAdapter) {
    cachedAdapter = isTauriRuntime() ? new TauriPlatformAdapter() : new BrowserPlatformAdapter();
  }
  return cachedAdapter;
}

export function setPlatformAdapterForTesting(adapter: PlatformAdapter | null): void {
  cachedAdapter = adapter;
}
