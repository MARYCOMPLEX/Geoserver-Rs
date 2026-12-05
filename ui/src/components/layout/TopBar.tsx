import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import {
  ArrowUpRight,
  ChevronDown,
  Command,
  Globe,
  HardDrive,
  LogIn,
  LogOut,
  Moon,
  PanelBottom,
  PanelLeft,
  PanelRight,
  Plus,
  RefreshCw,
  RotateCcw,
  Server,
  ShieldAlert,
  Sun,
  User,
} from 'lucide-react';
import { apiClient } from '@/api/client';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import i18n from '@/i18n';
import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Tooltip,
  cn,
} from '@/components/ui';

export interface TopBarProps {
  onSyncClick?: () => void;
}

export function TopBar({ onSyncClick }: TopBarProps) {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const platform = usePlatform();

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const localSession = useInstanceStore((s) => s.localSession);
  const remoteProfiles = useInstanceStore((s) => s.remoteProfiles);
  const connectionState = useInstanceStore((s) => s.connectionState);
  const principal = useInstanceStore((s) => s.principal);
  const setActiveInstance = useInstanceStore((s) => s.setActiveInstance);
  const setLocalSession = useInstanceStore((s) => s.setLocalSession);
  const logoutActive = useInstanceStore((s) => s.logoutActive);

  const theme = useWorkbenchStore((s) => s.theme);
  const toggleTheme = useWorkbenchStore((s) => s.toggleTheme);
  const locale = useWorkbenchStore((s) => s.locale);
  const setLocale = useWorkbenchStore((s) => s.setLocale);
  const sidebarOpen = useWorkbenchStore((s) => s.sidebarOpen);
  const setSidebarOpen = useWorkbenchStore((s) => s.setSidebarOpen);
  const inspectorOpen = useWorkbenchStore((s) => s.inspectorOpen);
  const setInspectorOpen = useWorkbenchStore((s) => s.setInspectorOpen);
  const bottomDrawerOpen = useWorkbenchStore((s) => s.bottomDrawerOpen);
  const setBottomDrawerOpen = useWorkbenchStore((s) => s.setBottomDrawerOpen);
  const setCommandPaletteOpen = useWorkbenchStore((s) => s.setCommandPaletteOpen);
  const setRemoteModalOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

  const activeRemote = remoteProfiles.find((p) => p.id === activeInstanceId);
  const activeLabel =
    activeInstanceId === 'local'
      ? localSession
        ? `${t('runtime.localEngine')} (:${localSession.port})`
        : t('runtime.localEngine')
      : (activeRemote?.name ?? t('runtime.remoteServer'));

  const statusDotClass =
    connectionState === 'connected'
      ? 'bg-status-ok'
      : connectionState === 'safe_mode' || connectionState === 'reconnecting'
        ? 'bg-status-warn'
        : connectionState === 'connecting'
          ? 'bg-status-info animate-pulse'
          : 'bg-status-err';

  const handleToggleLocale = () => {
    const next = locale === 'zh-CN' ? 'en-US' : 'zh-CN';
    setLocale(next);
    void i18n.changeLanguage(next);
  };

  const handleReloadCatalog = async () => {
    try {
      const res = await apiClient.system.reloadCatalog();
      toast.success(t('topbar.reloadCatalog'), `rev ${res.revision}`);
    } catch {
      // handled by global error toast
    }
  };

  const handleRestartLocal = async () => {
    const next = await platform.restartLocalEngine({ safeMode: false });
    if (next) {
      setLocalSession(next);
      toast.success(t('connection.engineRestarted'), `127.0.0.1:${next.port}`);
    }
  };

  return (
    <header className="flex h-11 shrink-0 items-center justify-between gap-2 border-b border-border-subtle bg-bg-surface px-2.5 select-none">
      {/* Left: Brand + Instance Switcher */}
      <div className="flex items-center gap-2 min-w-0">
        <button
          type="button"
          onClick={() => navigate('/')}
          className="flex items-center gap-2 rounded px-1.5 py-1 hover:bg-bg-hover cursor-pointer shrink-0"
        >
          <svg
            xmlns="http://www.w3.org/2000/svg"
            viewBox="0 0 28 28"
            className="h-6 w-6 shrink-0"
            aria-hidden="true"
          >
            <rect width="28" height="28" rx="6" className="fill-accent/15 stroke-accent" strokeWidth="1.2" />
            <circle cx="14" cy="14" r="8" fill="none" className="stroke-accent" strokeWidth="1.6" />
            <ellipse cx="14" cy="14" rx="4" ry="8" fill="none" className="stroke-accent" strokeWidth="1.2" />
            <line x1="6" y1="14" x2="22" y2="14" className="stroke-accent" strokeWidth="1.2" />
          </svg>
          <div className="hidden sm:flex items-center gap-1.5">
            <span className="text-[13px] font-semibold tracking-tight text-text-primary">
              GeoServer-RS
            </span>
            <Badge variant="default" className="text-[10px] py-0">
              {platform.isDesktop() ? t('runtime.desktop') : 'Studio'}
            </Badge>
          </div>
        </button>

        <div className="h-4 w-px bg-border-subtle hidden sm:block" />

        {/* Instance Switcher Dropdown */}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              className={cn(
                'flex h-7 items-center gap-2 rounded-md border border-border-default bg-bg-panel px-2.5 text-xs',
                'text-text-primary hover:bg-bg-hover transition-colors cursor-pointer max-w-[260px]',
              )}
            >
              <span className={cn('h-2 w-2 rounded-full shrink-0', statusDotClass)} />
              {activeInstanceId === 'local' ? (
                <HardDrive className="h-3.5 w-3.5 text-accent shrink-0" />
              ) : (
                <Server className="h-3.5 w-3.5 text-status-info shrink-0" />
              )}
              <span className="truncate font-medium">{activeLabel}</span>
              <ChevronDown className="h-3.5 w-3.5 text-text-muted shrink-0" />
            </button>
          </DropdownMenuTrigger>

          <DropdownMenuContent align="start" className="w-72">
            <DropdownMenuLabel>{t('connection.switchInstance')}</DropdownMenuLabel>
            <DropdownMenuItem
              onSelect={() => {
                void setActiveInstance('local');
              }}
              className={activeInstanceId === 'local' ? 'bg-accent-soft text-text-primary' : ''}
            >
              <HardDrive className="h-3.5 w-3.5 text-accent shrink-0" />
              <div className="min-w-0 flex-1">
                <div className="font-medium truncate">
                  {localSession
                    ? `${t('runtime.localEngine')} (:${localSession.port})`
                    : t('runtime.localEngine')}
                </div>
                <div className="text-[10px] text-text-muted truncate">
                  {localSession ? localSession.dataDir : 'Same-origin / 127.0.0.1'}
                </div>
              </div>
              {activeInstanceId === 'local' && <Badge variant="success">Active</Badge>}
            </DropdownMenuItem>

            {remoteProfiles.length > 0 && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuLabel>{t('remoteModal.savedProfiles')}</DropdownMenuLabel>
                {remoteProfiles.map((profile) => (
                  <DropdownMenuItem
                    key={profile.id}
                    onSelect={() => {
                      void setActiveInstance(profile.id);
                    }}
                    className={
                      activeInstanceId === profile.id ? 'bg-accent-soft text-text-primary' : ''
                    }
                  >
                    <Server className="h-3.5 w-3.5 text-status-info shrink-0" />
                    <div className="min-w-0 flex-1">
                      <div className="font-medium truncate">{profile.name}</div>
                      <div className="text-[10px] text-text-muted truncate">{profile.baseUrl}</div>
                    </div>
                    {profile.environment && (
                      <Badge variant={profile.environment === 'production' ? 'warning' : 'secondary'}>
                        {profile.environment}
                      </Badge>
                    )}
                  </DropdownMenuItem>
                ))}
              </>
            )}

            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={() => setRemoteModalOpen(true)}>
              <Plus className="h-3.5 w-3.5 text-accent" />
              <span>{t('connection.connectRemote')}</span>
            </DropdownMenuItem>

            {platform.isDesktop() && (
              <DropdownMenuItem onSelect={() => void handleRestartLocal()}>
                <RotateCcw className="h-3.5 w-3.5 text-text-muted" />
                <span>{t('connection.restartEngine')}</span>
              </DropdownMenuItem>
            )}
          </DropdownMenuContent>
        </DropdownMenu>

        {connectionState === 'safe_mode' && (
          <Badge variant="warning" dot>
            <ShieldAlert className="h-3 w-3" />
            <span>{t('connection.safeMode')}</span>
          </Badge>
        )}
      </div>

      {/* Center: Quick Command Palette Trigger */}
      <button
        type="button"
        onClick={() => setCommandPaletteOpen(true)}
        className="hidden md:flex h-7 w-64 lg:w-80 items-center justify-between gap-2 rounded-md border border-border-subtle bg-bg-panel/80 px-2.5 text-xs text-text-muted hover:border-border-default hover:text-text-secondary transition-colors cursor-pointer"
      >
        <span className="inline-flex items-center gap-1.5 truncate">
          <Command className="h-3.5 w-3.5 shrink-0" />
          <span className="truncate">{t('topbar.commandPalette')}...</span>
        </span>
        <kbd className="rounded border border-border-default bg-bg-surface px-1 py-0.5 font-mono text-[10px] text-text-muted">
          Ctrl K
        </kbd>
      </button>

      {/* Right: Sync button, layout toggles, theme/lang, auth */}
      <div className="flex items-center gap-1 shrink-0">
        <Button
          size="sm"
          variant="subtle"
          rightIcon={<ArrowUpRight className="h-3.5 w-3.5" />}
          onClick={() => {
            if (onSyncClick) onSyncClick();
            else navigate('/sync');
          }}
        >
          <span className="hidden sm:inline">{t('topbar.syncPublish')}</span>
        </Button>

        <div className="mx-1 h-4 w-px bg-border-subtle" />

        <Tooltip content={t('topbar.toggleSidebar')}>
          <Button
            size="icon"
            variant={sidebarOpen ? 'secondary' : 'ghost'}
            onClick={() => setSidebarOpen(!sidebarOpen)}
            aria-label={t('topbar.toggleSidebar')}
          >
            <PanelLeft className="h-4 w-4" />
          </Button>
        </Tooltip>

        <Tooltip content={t('topbar.toggleDrawer')}>
          <Button
            size="icon"
            variant={bottomDrawerOpen ? 'secondary' : 'ghost'}
            onClick={() => setBottomDrawerOpen(!bottomDrawerOpen)}
            aria-label={t('topbar.toggleDrawer')}
          >
            <PanelBottom className="h-4 w-4" />
          </Button>
        </Tooltip>

        <Tooltip content={t('topbar.toggleInspector')}>
          <Button
            size="icon"
            variant={inspectorOpen ? 'secondary' : 'ghost'}
            onClick={() => setInspectorOpen(!inspectorOpen)}
            aria-label={t('topbar.toggleInspector')}
          >
            <PanelRight className="h-4 w-4" />
          </Button>
        </Tooltip>

        <div className="mx-1 h-4 w-px bg-border-subtle" />

        <Tooltip content={t('topbar.reloadCatalog')}>
          <Button
            size="icon"
            variant="ghost"
            onClick={() => void handleReloadCatalog()}
            aria-label={t('topbar.reloadCatalog')}
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </Button>
        </Tooltip>

        <Tooltip content={t('topbar.toggleLanguage')}>
          <Button
            size="sm"
            variant="ghost"
            onClick={handleToggleLocale}
            leftIcon={<Globe className="h-3.5 w-3.5" />}
            className="px-2 font-mono text-[11px]"
          >
            {locale === 'zh-CN' ? '中文' : 'EN'}
          </Button>
        </Tooltip>

        <Tooltip content={t('topbar.toggleTheme')}>
          <Button
            size="icon"
            variant="ghost"
            onClick={toggleTheme}
            aria-label={t('topbar.toggleTheme')}
          >
            {theme === 'dark' ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
          </Button>
        </Tooltip>

        {principal ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button size="sm" variant="ghost" leftIcon={<User className="h-3.5 w-3.5" />}>
                <span className="hidden lg:inline max-w-[90px] truncate">{principal.username}</span>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuLabel>
                {principal.username} ({principal.authMethod})
              </DropdownMenuLabel>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                destructive
                onSelect={() => {
                  void apiClient.auth.logout();
                  logoutActive();
                  navigate('/login');
                }}
              >
                <LogOut className="h-3.5 w-3.5" />
                <span>{t('topbar.signOut')}</span>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : (
          <Button
            size="sm"
            variant={connectionState === 'auth_required' ? 'primary' : 'ghost'}
            leftIcon={<LogIn className="h-3.5 w-3.5" />}
            onClick={() => navigate('/login')}
          >
            <span className="hidden lg:inline">{t('topbar.signIn')}</span>
          </Button>
        )}
      </div>
    </header>
  );
}
