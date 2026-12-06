import { useTranslation } from 'react-i18next';
import { useLocation, useNavigate } from 'react-router-dom';
import {
  ChevronDown,
  CloudUpload,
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
  Search,
  Server,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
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
  const location = useLocation();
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
  const setTheme = useWorkbenchStore((s) => s.setTheme);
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

  const isMapRoute =
    location.pathname === '/map' || location.pathname.startsWith('/map/');

  const activeRemote = remoteProfiles.find((p) => p.id === activeInstanceId);
  const activeLabel =
    activeInstanceId === 'local'
      ? t('runtime.localEngine')
      : (activeRemote?.name ?? t('runtime.remoteServer'));

  const connectionStatusLabel =
    connectionState === 'connected'
      ? t('connection.connected')
      : connectionState === 'safe_mode'
        ? t('runtime.safeMode')
        : connectionState === 'reconnecting'
          ? t('connection.reconnecting')
          : connectionState === 'connecting'
            ? t('connection.connecting')
            : connectionState === 'auth_required'
              ? t('connection.authRequired')
              : t('connection.disconnected');

  const statusDotClass =
    connectionState === 'connected'
      ? 'bg-status-ok shadow-[0_0_8px_var(--gs-status-ok)]'
      : connectionState === 'safe_mode' || connectionState === 'reconnecting'
        ? 'bg-status-warn shadow-[0_0_8px_var(--gs-status-warn)]'
        : connectionState === 'connecting'
          ? 'bg-status-info animate-pulse'
          : 'bg-status-err';

  const userInitial = (principal?.username?.trim().charAt(0) || 'U').toUpperCase();
  const isLocalAutoAuth =
    !principal && activeInstanceId === 'local' && connectionState !== 'auth_required';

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

  const activeMapPanelsCount =
    (sidebarOpen ? 1 : 0) + (inspectorOpen ? 1 : 0) + (bottomDrawerOpen ? 1 : 0);

  return (
    <header className="flex h-14 shrink-0 items-center justify-between gap-4 border-b border-border-subtle bg-bg-surface px-4 select-none">
      {/* Left: Brand Emblem + Bold Title + Instance Status Dropdown Capsule */}
      <div className="flex items-center gap-3 min-w-0 shrink-0">
        <button
          type="button"
          onClick={() => navigate('/')}
          className="group flex items-center gap-2.5 rounded-xl px-1.5 py-1 hover:bg-bg-hover/80 transition-colors cursor-pointer shrink-0"
        >
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-accent text-text-inverse font-bold text-xs tracking-tight gs-glow-accent transition-transform group-hover:scale-[1.03]">
            GS
          </span>
          <span className="text-[15px] font-bold tracking-tight text-text-primary whitespace-nowrap">
            GeoServer-RS
          </span>
        </button>

        <div className="hidden sm:block h-5 w-px bg-border-subtle shrink-0" />

        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              className={cn(
                'flex h-9 items-center gap-2 rounded-full border border-border-default bg-bg-panel px-3.5 text-[13px] font-medium',
                'text-text-primary hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer max-w-[260px]',
              )}
            >
              <span className={cn('h-2 w-2 rounded-full shrink-0', statusDotClass)} />
              <span className="truncate">
                {activeLabel}
                <span className="mx-1.5 text-text-subtle">·</span>
                <span className="text-text-secondary font-normal">{connectionStatusLabel}</span>
              </span>
              <ChevronDown className="h-3.5 w-3.5 text-text-muted shrink-0" />
            </button>
          </DropdownMenuTrigger>

          <DropdownMenuContent align="start" className="w-80">
            <DropdownMenuLabel className="text-xs">{t('connection.switchInstance')}</DropdownMenuLabel>
            <DropdownMenuItem
              onSelect={() => {
                void setActiveInstance('local');
              }}
              className={cn(
                'py-2 text-[13px]',
                activeInstanceId === 'local'
                  ? 'bg-accent-soft text-text-primary border border-accent/25'
                  : '',
              )}
            >
              <HardDrive className="h-4 w-4 text-accent shrink-0" />
              <div className="min-w-0 flex-1">
                <div className="font-medium text-text-primary truncate flex items-center gap-1.5">
                  <span>{t('runtime.localEngine')}</span>
                  {localSession && (
                    <span className="font-mono text-xs text-text-muted tabular-nums">
                      :{localSession.port}
                    </span>
                  )}
                </div>
                <div className="text-xs text-text-muted truncate font-mono">
                  {localSession ? localSession.dataDir : '127.0.0.1'}
                </div>
              </div>
              {activeInstanceId === 'local' && (
                <Badge variant="success" dot>
                  {t('topbar.activeBadge')}
                </Badge>
              )}
            </DropdownMenuItem>

            {remoteProfiles.length > 0 && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuLabel className="text-xs">{t('remoteModal.savedProfiles')}</DropdownMenuLabel>
                {remoteProfiles.map((profile) => (
                  <DropdownMenuItem
                    key={profile.id}
                    onSelect={() => {
                      void setActiveInstance(profile.id);
                    }}
                    className={cn(
                      'py-2 text-[13px]',
                      activeInstanceId === profile.id
                        ? 'bg-accent-soft text-text-primary border border-accent/25'
                        : '',
                    )}
                  >
                    <Server className="h-4 w-4 text-status-info shrink-0" />
                    <div className="min-w-0 flex-1">
                      <div className="font-medium text-text-primary truncate">{profile.name}</div>
                      <div className="text-xs text-text-muted truncate font-mono">
                        {profile.baseUrl}
                      </div>
                    </div>
                    {profile.environment && (
                      <Badge
                        variant={
                          profile.environment === 'production'
                            ? 'warning'
                            : profile.environment === 'staging'
                              ? 'info'
                              : 'secondary'
                        }
                      >
                        {profile.environment}
                      </Badge>
                    )}
                  </DropdownMenuItem>
                ))}
              </>
            )}

            <DropdownMenuSeparator />
            <DropdownMenuItem className="py-2 text-[13px]" onSelect={() => setRemoteModalOpen(true)}>
              <Plus className="h-4 w-4 text-accent shrink-0" />
              <span>{t('connection.connectRemote')}</span>
            </DropdownMenuItem>

            <DropdownMenuItem
              className="py-2 text-[13px]"
              onSelect={() => {
                if (onSyncClick) onSyncClick();
                else navigate('/sync');
              }}
            >
              <CloudUpload className="h-4 w-4 text-status-sync shrink-0" />
              <span>{t('shell.nav.sync')}</span>
            </DropdownMenuItem>

            <DropdownMenuItem className="py-2 text-[13px]" onSelect={() => void handleReloadCatalog()}>
              <RefreshCw className="h-4 w-4 text-text-muted shrink-0" />
              <span>{t('topbar.reloadCatalog')}</span>
            </DropdownMenuItem>

            {platform.isDesktop() && (
              <DropdownMenuItem className="py-2 text-[13px]" onSelect={() => void handleRestartLocal()}>
                <RotateCcw className="h-4 w-4 text-text-muted shrink-0" />
                <span>{t('connection.restartEngine')}</span>
              </DropdownMenuItem>
            )}
          </DropdownMenuContent>
        </DropdownMenu>
      </div>

      {/* Center: Clean Global Command Search Box */}
      <div className="hidden md:flex flex-1 justify-center min-w-0 px-2">
        <button
          type="button"
          onClick={() => setCommandPaletteOpen(true)}
          className="flex h-9 w-72 lg:w-96 max-w-full items-center justify-between gap-3 rounded-full border border-border-default bg-bg-panel/90 px-4 text-[13px] text-text-muted hover:bg-bg-hover hover:border-border-strong hover:text-text-secondary transition-all cursor-pointer"
        >
          <span className="inline-flex items-center gap-2.5 truncate">
            <Search className="h-4 w-4 text-text-muted shrink-0" />
            <span className="truncate">{t('topbar.searchShortPlaceholder')}</span>
          </span>
          <kbd className="shrink-0 rounded-md border border-border-default bg-bg-surface px-2 py-0.5 font-mono text-xs text-text-muted">
            Ctrl K
          </kbd>
        </button>
      </div>

      {/* Right: Minimal High-Frequency Controls (Map-only Panels menu + Theme Toggle + Language Toggle + Account Chip) */}
      <div className="flex items-center gap-2.5 shrink-0">
        {isMapRoute && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                className={cn(
                  'inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-[13px] font-medium transition-colors cursor-pointer shrink-0',
                  activeMapPanelsCount > 0
                    ? 'border-accent/40 bg-accent-soft text-accent'
                    : 'border-border-default bg-bg-panel text-text-secondary hover:bg-bg-hover hover:text-text-primary',
                )}
              >
                <SlidersHorizontal className="h-3.5 w-3.5 shrink-0" />
                <span>{t('topbar.panelsMenu')}</span>
                <ChevronDown className="h-3.5 w-3.5 opacity-75 shrink-0" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-60">
              <DropdownMenuLabel className="text-xs">{t('topbar.panelsGroupLabel')}</DropdownMenuLabel>
              <DropdownMenuItem
                className="py-2 text-[13px] justify-between"
                onSelect={() => setSidebarOpen(!sidebarOpen)}
              >
                <span className="inline-flex items-center gap-2">
                  <PanelLeft className="h-4 w-4 text-text-muted" />
                  <span>{t('topbar.toggleSidebar')}</span>
                </span>
                <Badge variant={sidebarOpen ? 'success' : 'secondary'}>
                  {sidebarOpen ? t('topbar.panelShown') : t('topbar.panelHidden')}
                </Badge>
              </DropdownMenuItem>
              <DropdownMenuItem
                className="py-2 text-[13px] justify-between"
                onSelect={() => setInspectorOpen(!inspectorOpen)}
              >
                <span className="inline-flex items-center gap-2">
                  <PanelRight className="h-4 w-4 text-text-muted" />
                  <span>{t('topbar.toggleInspector')}</span>
                </span>
                <Badge variant={inspectorOpen ? 'success' : 'secondary'}>
                  {inspectorOpen ? t('topbar.panelShown') : t('topbar.panelHidden')}
                </Badge>
              </DropdownMenuItem>
              <DropdownMenuItem
                className="py-2 text-[13px] justify-between"
                onSelect={() => setBottomDrawerOpen(!bottomDrawerOpen)}
              >
                <span className="inline-flex items-center gap-2">
                  <PanelBottom className="h-4 w-4 text-text-muted" />
                  <span>{t('topbar.toggleDrawer')}</span>
                </span>
                <Badge variant={bottomDrawerOpen ? 'success' : 'secondary'}>
                  {bottomDrawerOpen ? t('topbar.panelShown') : t('topbar.panelHidden')}
                </Badge>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        )}

        {/* Prominent Dark / Light Segmented Theme Switcher Capsule */}
        <div
          role="group"
          aria-label={t('topbar.toggleTheme')}
          className="inline-flex items-center rounded-full border border-border-default bg-bg-panel p-0.5 shrink-0"
        >
          <Tooltip content={t('theme.switchToDark')}>
            <button
              type="button"
              aria-pressed={theme === 'dark'}
              onClick={() => setTheme('dark')}
              className={cn(
                'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-[13px] font-medium transition-all cursor-pointer',
                theme === 'dark'
                  ? 'bg-bg-elevated text-accent border border-accent/40 shadow-xs'
                  : 'text-text-muted hover:text-text-primary border border-transparent',
              )}
            >
              <Moon className="h-3.5 w-3.5 shrink-0" />
              <span className="hidden sm:inline">{t('theme.dark')}</span>
            </button>
          </Tooltip>
          <Tooltip content={t('theme.switchToLight')}>
            <button
              type="button"
              aria-pressed={theme === 'light'}
              onClick={() => setTheme('light')}
              className={cn(
                'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-[13px] font-medium transition-all cursor-pointer',
                theme === 'light'
                  ? 'bg-bg-surface text-accent border border-accent/40 shadow-xs'
                  : 'text-text-muted hover:text-text-primary border border-transparent',
              )}
            >
              <Sun
                className={cn(
                  'h-3.5 w-3.5 shrink-0',
                  theme === 'light' ? 'text-status-warn' : 'text-current',
                )}
              />
              <span className="hidden sm:inline">{t('theme.light')}</span>
            </button>
          </Tooltip>
        </div>

        {/* 中文 / EN Language Toggle Button */}
        <Tooltip content={t('topbar.toggleLanguage')}>
          <button
            type="button"
            onClick={handleToggleLocale}
            aria-label={t('topbar.toggleLanguage')}
            className="inline-flex h-8 items-center gap-1.5 rounded-full border border-border-default bg-bg-panel px-3 text-[13px] font-medium hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer shrink-0"
          >
            <span className={locale === 'zh-CN' ? 'font-semibold text-accent' : 'text-text-muted'}>
              中文
            </span>
            <span className="text-text-subtle">/</span>
            <span className={locale === 'en-US' ? 'font-semibold text-accent' : 'text-text-muted'}>
              EN
            </span>
          </button>
        </Tooltip>

        {/* Clean Account Chip: Signed-in User / Local Auto-Auth / Sign In */}
        {principal ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                className="flex h-8 items-center gap-2 rounded-full border border-border-default bg-bg-panel pl-1.5 pr-3 text-[13px] text-text-primary hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer shrink-0"
              >
                <span className="flex h-6 w-6 items-center justify-center rounded-full bg-accent text-text-inverse text-xs font-bold shrink-0">
                  {userInitial}
                </span>
                <span className="hidden sm:inline max-w-[110px] truncate font-medium">
                  {principal.username}
                </span>
                <ChevronDown className="h-3.5 w-3.5 text-text-muted shrink-0" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-64">
              <div className="flex items-center gap-3 px-3 py-2.5">
                <span className="flex h-9 w-9 items-center justify-center rounded-full bg-accent text-text-inverse text-sm font-bold shrink-0">
                  {userInitial}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="text-sm font-semibold text-text-primary truncate">
                    {principal.username}
                  </div>
                  <div className="text-xs text-text-muted font-mono truncate">
                    {t('topbar.authMethodLabel')}: {principal.authMethod}
                  </div>
                </div>
              </div>
              {principal.roles.length > 0 && (
                <div className="px-3 pb-2.5 flex flex-wrap gap-1.5">
                  {principal.roles.map((role) => (
                    <Badge key={role} variant="default">
                      {role}
                    </Badge>
                  ))}
                </div>
              )}
              <DropdownMenuSeparator />
              <DropdownMenuItem
                destructive
                className="py-2 text-[13px]"
                onSelect={() => {
                  void apiClient.auth.logout();
                  logoutActive();
                  navigate('/login');
                }}
              >
                <LogOut className="h-4 w-4" />
                <span>{t('topbar.signOut')}</span>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : isLocalAutoAuth ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                className="inline-flex h-8 items-center gap-1.5 rounded-full border border-border-default bg-bg-panel px-3 text-[13px] font-medium text-text-primary hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer shrink-0"
              >
                <ShieldCheck className="h-4 w-4 text-status-ok shrink-0" />
                <span>{t('topbar.localAutoAuth')}</span>
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-72">
              <div className="px-3 py-2.5 space-y-1">
                <div className="flex items-center gap-1.5 text-[13px] font-semibold text-text-primary">
                  <ShieldCheck className="h-4 w-4 text-status-ok shrink-0" />
                  <span>{t('topbar.localAutoAuth')}</span>
                </div>
                <p className="text-xs text-text-muted leading-relaxed">
                  {t('topbar.localAutoAuthDesc')}
                </p>
              </div>
              <DropdownMenuSeparator />
              <DropdownMenuItem className="py-2 text-[13px]" onSelect={() => navigate('/login')}>
                <LogIn className="h-4 w-4 text-accent shrink-0" />
                <span>{t('topbar.switchAccount')}</span>
              </DropdownMenuItem>
              <DropdownMenuItem
                className="py-2 text-[13px]"
                onSelect={() => setRemoteModalOpen(true)}
              >
                <Server className="h-4 w-4 text-status-info shrink-0" />
                <span>{t('connection.connectRemote')}</span>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : (
          <Button
            size="sm"
            variant={connectionState === 'auth_required' ? 'primary' : 'outline'}
            leftIcon={<LogIn className="h-4 w-4" />}
            className="h-8 rounded-full px-3.5 text-[13px]"
            onClick={() => navigate('/login')}
          >
            <span>{t('topbar.signIn')}</span>
          </Button>
        )}
      </div>
    </header>
  );
}
