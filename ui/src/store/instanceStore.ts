import { create } from 'zustand';
import {
  getPlatformAdapter,
  type LocalEngineSession,
  type RemoteAuthKind,
  type RemoteInstanceProfile,
} from '@/platform';

export type InstanceConnectionState =
  | 'connecting'
  | 'connected'
  | 'reconnecting'
  | 'auth_required'
  | 'safe_mode'
  | 'disconnected';

export interface ActiveAuthPrincipal {
  id: string;
  username: string;
  roles: string[];
  authMethod: string;
}

export interface ActiveInstanceTarget {
  id: string; // 'local' or remote profile id
  kind: 'local' | 'remote';
  name: string;
  baseUrl: string; // '' for same-origin browser mode, or 'http://127.0.0.1:<port>' / 'https://...'
  authKind: RemoteAuthKind;
  token: string | null;
  environment?: RemoteInstanceProfile['environment'];
}

interface InstanceState {
  activeInstanceId: string;
  localSession: LocalEngineSession | null;
  remoteProfiles: RemoteInstanceProfile[];
  /** Per-instance runtime auth token held in memory (never written to URLs). */
  tokensByInstance: Record<string, string>;
  connectionState: InstanceConnectionState;
  connectionError: string | null;
  principal: ActiveAuthPrincipal | null;
  catalogRevision: number;
  engineVersion: string | null;
  initialized: boolean;

  /** Derived active connection info */
  getActiveTarget: () => ActiveInstanceTarget;

  /** Lifecycle actions */
  bootstrap: () => Promise<void>;
  setLocalSession: (session: LocalEngineSession | null) => void;
  setActiveInstance: (instanceId: string) => Promise<void>;
  setConnectionState: (state: InstanceConnectionState, error?: string | null) => void;
  setAuthSession: (instanceId: string, token: string | null, principal?: ActiveAuthPrincipal | null) => void;
  setPrincipal: (principal: ActiveAuthPrincipal | null) => void;
  setCatalogRevision: (revision: number) => void;
  setEngineVersion: (version: string | null) => void;
  upsertRemoteProfile: (profile: RemoteInstanceProfile, secret?: string) => Promise<void>;
  removeRemoteProfile: (profileId: string) => Promise<void>;
  logoutActive: () => void;
}

const LOCAL_INSTANCE_ID = 'local';
const WEB_TOKEN_SESSION_KEY = 'geoserver_rs.web_session_token';

function loadBrowserSessionToken(): string | null {
  try {
    return window.sessionStorage.getItem(WEB_TOKEN_SESSION_KEY);
  } catch {
    return null;
  }
}

export const useInstanceStore = create<InstanceState>((set, get) => ({
  activeInstanceId: LOCAL_INSTANCE_ID,
  localSession: null,
  remoteProfiles: [],
  tokensByInstance: {},
  connectionState: 'connecting',
  connectionError: null,
  principal: null,
  catalogRevision: 0,
  engineVersion: null,
  initialized: false,

  getActiveTarget: () => {
    const state = get();
    if (state.activeInstanceId === LOCAL_INSTANCE_ID) {
      const session = state.localSession;
      const token =
        session?.token ??
        state.tokensByInstance[LOCAL_INSTANCE_ID] ??
        loadBrowserSessionToken();
      return {
        id: LOCAL_INSTANCE_ID,
        kind: 'local',
        name: session ? `Local Engine (:${session.port})` : 'Local Server',
        baseUrl: session ? session.baseUrl.replace(/\/+$/, '') : '',
        authKind: 'bearer',
        token: token ?? null,
      };
    }

    const remote = state.remoteProfiles.find((p) => p.id === state.activeInstanceId);
    if (!remote) {
      return {
        id: LOCAL_INSTANCE_ID,
        kind: 'local',
        name: 'Local Server',
        baseUrl: '',
        authKind: 'bearer',
        token: state.tokensByInstance[LOCAL_INSTANCE_ID] ?? loadBrowserSessionToken(),
      };
    }

    return {
      id: remote.id,
      kind: 'remote',
      name: remote.name,
      baseUrl: remote.baseUrl.replace(/\/+$/, ''),
      authKind: remote.authKind,
      token: state.tokensByInstance[remote.id] ?? null,
      environment: remote.environment,
    };
  },

  bootstrap: async () => {
    const adapter = getPlatformAdapter();
    let [localSession, remoteProfiles] = await Promise.all([
      adapter.getLocalEngineSession(),
      adapter.listRemoteProfiles(),
    ]);

    // In Tauri desktop mode, the sidecar `gs-server --child` launches asynchronously right
    // after window setup. Poll briefly until the session handshake completes so the UI never
    // fires premature relative `/api/v1/*` requests against `http://tauri.localhost`.
    if (adapter.isDesktop() && !localSession) {
      for (let attempt = 0; attempt < 60; attempt++) {
        const alreadySet = get().localSession;
        if (alreadySet) {
          localSession = alreadySet;
          break;
        }
        await new Promise((resolve) => window.setTimeout(resolve, 250));
        localSession = await adapter.getLocalEngineSession();
        if (localSession) break;
      }
    }

    const tokensByInstance: Record<string, string> = {};
    if (localSession?.token) {
      tokensByInstance[LOCAL_INSTANCE_ID] = localSession.token;
    } else {
      const webToken = loadBrowserSessionToken();
      if (webToken) tokensByInstance[LOCAL_INSTANCE_ID] = webToken;
    }

    set({
      localSession,
      remoteProfiles,
      tokensByInstance,
      engineVersion: localSession?.version ?? null,
      connectionState: localSession?.safeMode
        ? 'safe_mode'
        : localSession
          ? 'connected'
          : adapter.isDesktop()
            ? 'disconnected'
            : 'connecting',
      initialized: true,
    });
  },

  setLocalSession: (session) =>
    set((state) => {
      const nextTokens = { ...state.tokensByInstance };
      if (session?.token) {
        nextTokens[LOCAL_INSTANCE_ID] = session.token;
      }
      const isLocalActive = state.activeInstanceId === LOCAL_INSTANCE_ID;
      return {
        localSession: session,
        tokensByInstance: nextTokens,
        engineVersion: isLocalActive ? (session?.version ?? state.engineVersion) : state.engineVersion,
        connectionState: isLocalActive
          ? session?.safeMode
            ? 'safe_mode'
            : session
              ? 'connected'
              : 'disconnected'
          : state.connectionState,
      };
    }),

  setActiveInstance: async (instanceId) => {
    const state = get();
    const adapter = getPlatformAdapter();
    if (instanceId !== LOCAL_INSTANCE_ID) {
      const existingToken = state.tokensByInstance[instanceId];
      if (!existingToken) {
        const storedSecret = await adapter.getRemoteProfileSecret(instanceId);
        if (storedSecret) {
          set((s) => ({
            tokensByInstance: { ...s.tokensByInstance, [instanceId]: storedSecret },
          }));
        }
      }
    }

    set({
      activeInstanceId: instanceId,
      connectionState: 'connecting',
      connectionError: null,
      principal: null,
      catalogRevision: 0,
    });
  },

  setConnectionState: (connectionState, connectionError = null) =>
    set({ connectionState, connectionError }),

  setAuthSession: (instanceId, token, principal) =>
    set((state) => {
      const nextTokens = { ...state.tokensByInstance };
      if (token) {
        nextTokens[instanceId] = token;
        if (instanceId === LOCAL_INSTANCE_ID && !getPlatformAdapter().isDesktop()) {
          try {
            window.sessionStorage.setItem(WEB_TOKEN_SESSION_KEY, token);
          } catch {
            // ignore
          }
        }
      } else {
        delete nextTokens[instanceId];
        if (instanceId === LOCAL_INSTANCE_ID && !getPlatformAdapter().isDesktop()) {
          try {
            window.sessionStorage.removeItem(WEB_TOKEN_SESSION_KEY);
          } catch {
            // ignore
          }
        }
      }
      return {
        tokensByInstance: nextTokens,
        principal: principal !== undefined ? principal : state.principal,
        connectionState: token ? 'connected' : state.connectionState,
      };
    }),

  setPrincipal: (principal) => set({ principal }),

  setCatalogRevision: (catalogRevision) => set({ catalogRevision }),

  setEngineVersion: (engineVersion) => set({ engineVersion }),

  upsertRemoteProfile: async (profile, secret) => {
    const adapter = getPlatformAdapter();
    await adapter.saveRemoteProfile(profile, secret);
    set((state) => {
      const nextProfiles = [
        ...state.remoteProfiles.filter((p) => p.id !== profile.id),
        profile,
      ];
      const nextTokens = { ...state.tokensByInstance };
      if (secret) {
        nextTokens[profile.id] = secret;
      }
      return {
        remoteProfiles: nextProfiles,
        tokensByInstance: nextTokens,
      };
    });
  },

  removeRemoteProfile: async (profileId) => {
    const adapter = getPlatformAdapter();
    await adapter.deleteRemoteProfile(profileId);
    set((state) => {
      const nextTokens = { ...state.tokensByInstance };
      delete nextTokens[profileId];
      const nextActive =
        state.activeInstanceId === profileId ? LOCAL_INSTANCE_ID : state.activeInstanceId;
      return {
        remoteProfiles: state.remoteProfiles.filter((p) => p.id !== profileId),
        tokensByInstance: nextTokens,
        activeInstanceId: nextActive,
      };
    });
  },

  logoutActive: () => {
    const activeId = get().activeInstanceId;
    get().setAuthSession(activeId, null, null);
    set({ connectionState: 'auth_required' });
  },
}));
