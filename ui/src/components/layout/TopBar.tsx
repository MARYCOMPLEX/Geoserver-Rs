import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import {
  ArrowUpRight,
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
  ShieldAlert,
  Sun,
  WifiOff,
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
  const engineVersion = useInstanceStore((s) => s.engineVersion);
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

  const activeRemote = remoteProfiles.find((p) => p.id === activeInstanceId);
  const activeLabel =
    activeInstanceId === 'local'
      ? t('runtime.localEngine')
      : (activeRemote?.name ?? t('runtime.remoteServer'));

  const instanceMetaText =
    activeInstanceId === 'local'
      ? localSession
        ? `:${localSession.port} · PID ${localSession.pid}`
        : '127.0.0.1'
      : activeRemote?.environment ?? 'remote';

  const statusDotClass =
    connectionState === 'connected'
      ? 'bg-status-ok shadow-[0_0_8px_var(--gs-status-ok)]'
      : connectionState === 'safe_mode' || connectionState === 'reconnecting'
        ? 'bg-status-warn shadow-[0_0_8px_var(--gs-status-warn)]'
        : connectionState === 'connecting'
          ? 'bg-status-info animate-pulse'
          : 'bg-status-err';

  const userInitial = (principal?.username?.trim().charAt(0) || 'U').toUpperCase();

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
    <header className="flex h-13 shrink-0 items-center justify-between gap-2.5 border-b border-border-subtle bg-bg-surface px-3 select-none">
      {/* Left: Brand Emblem + InstancePill Dropdown */}
      <div className="flex items-center gap-2.5 min-w-0">
        <button
          type="button"
          onClick={() => navigate('/')}
          className="group flex items-center gap-2.5 rounded-xl px-1.5 py-1 hover:bg-bg-hover/80 transition-colors cursor-pointer shrink-0"
        >
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-accent text-text-inverse font-bold text-xs tracking-tight gs-glow-accent transition-transform group-hover:scale-[1.03]">
            GS
          </span>
          <div className="hidden sm:flex flex-col items-start text-left leading-none">
            <span className="text-[13.5px] font-semibold tracking-tight text-text-primary">
              GeoServer-RS Studio
            </span>
            <span className="mt-0.5 text-[10px] font-mono text-text-muted">
              {engineVersion ? `v${engineVersion}` : t('topbar.versionSubtitle')} ·{' '}
              {platform.isDesktop() ? t('runtime.desktop') : t('runtime.browser')}
            </span>
          </div>
        </button>

        <div className="hidden sm:block h-5 w-px bg-border-subtle shrink-0" />

        {/* InstancePill Switcher Capsule */}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              className={cn(
                'flex h-8 items-center gap-2 rounded-full border border-border-default bg-bg-panel px-3 text-xs',
                'text-text-primary hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer max-w-[300px]',
              )}
            >
              <span className={cn('h-2 w-2 rounded-full shrink-0', statusDotClass)} />
              {activeInstanceId === 'local' ? (
                <HardDrive className="h-3.5 w-3.5 text-accent shrink-0" />
              ) : (
                <Server className="h-3.5 w-3.5 text-status-info shrink-0" />
              )}
              <span className="truncate font-medium">{activeLabel}</span>
              <span className="hidden lg:inline-flex items-center rounded-full bg-bg-surface border border-border-subtle px-1.5 py-0.5 font-mono text-[10px] text-text-muted tabular-nums shrink-0">
                {instanceMetaText}
              </span>
              <ChevronDown className="h-3.5 w-3.5 text-text-muted shrink-0" />
            </button>
          </DropdownMenuTrigger>

          <DropdownMenuContent align="start" className="w-80">
            <DropdownMenuLabel>{t('connection.switchInstance')}</DropdownMenuLabel>
            <DropdownMenuItem
              onSelect={() => {
                void setActiveInstance('local');
              }}
              className={
                activeInstanceId === 'local'
                  ? 'bg-accent-soft text-text-primary border border-accent/25'
                  : ''
              }
            >
              <HardDrive className="h-4 w-4 text-accent shrink-0" />
              <div className="min-w-0 flex-1">
                <div className="font-medium text-text-primary truncate flex items-center gap-1.5">
                  <span>{t('runtime.localEngine')}</span>
                  {localSession && (
                    <span className="font-mono text-[10px] text-text-muted tabular-nums">
                      :{localSession.port} · PID {localSession.pid}
                    </span>
                  )}
                </div>
                <div className="text-[10px] text-text-muted truncate font-mono">
                  {localSession ? localSession.dataDir : 'Same-origin / 127.0.0.1'}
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
                <DropdownMenuLabel>{t('remoteModal.savedProfiles')}</DropdownMenuLabel>
                {remoteProfiles.map((profile) => (
                  <DropdownMenuItem
                    key={profile.id}
                    onSelect={() => {
                      void setActiveInstance(profile.id);
                    }}
                    className={
                      activeInstanceId === profile.id
                        ? 'bg-accent-soft text-text-primary border border-accent/25'
                        : ''
                    }
                  >
                    <Server className="h-4 w-4 text-status-info shrink-0" />
                    <div className="min-w-0 flex-1">
                      <div className="font-medium text-text-primary truncate">{profile.name}</div>
                      <div className="text-[10px] text-text-muted truncate font-mono">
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
          <Badge variant="destructive" dot className="hidden xl:inline-flex">
            <ShieldAlert className="h-3 w-3" />
            <span>{t('connection.safeMode')}</span>
          </Badge>
        )}
      </div>

      {/* Center: Modern Rounded ⌘K / Ctrl K Global Command Search Bar */}
      <button
        type="button"
        onClick={() => setCommandPaletteOpen(true)}
        className="hidden md:flex h-8 w-56 lg:w-76 xl:w-92 items-center justify-between gap-2 rounded-full border border-border-default bg-bg-panel/90 px-3.5 text-xs text-text-muted hover:bg-bg-hover hover:border-border-strong hover:text-text-secondary transition-all cursor-pointer"
      >
        <span className="inline-flex items-center gap-2 truncate">
          <Search className="h-3.5 w-3.5 text-accent shrink-0" />
          <span className="truncate">{t('topbar.searchPlaceholder')}</span>
        </span>
        <span className="inline-flex items-center gap-1 shrink-0">
          <kbd className="rounded-md border border-border-default bg-bg-surface px-1.5 py-0.5 font-mono text-[10px] text-text-secondary">
            ⌘K
          </kbd>
          <span className="hidden xl:inline text-[10px] text-text-subtle">/</span>
          <kbd className="hidden xl:inline rounded-md border border-border-default bg-bg-surface px-1.5 py-0.5 font-mono text-[10px] text-text-muted">
            Ctrl K
          </kbd>
        </span>
      </button>

      {/* Right: Sync Publish CTA, Layout Controls, Offline Badge, Prominent Dark/Light Segmented Switcher, Locale Pill, Avatar Chip */}
      <div className="flex items-center gap-1.5 shrink-0">
        {/* Prominent Sync & Publish Button */}
        <Button
          size="sm"
          variant="subtle"
          leftIcon={<CloudUpload className="h-3.5 w-3.5" />}
          rightIcon={<ArrowUpRight className="h-3.5 w-3.5 hidden sm:inline" />}
          className="rounded-full bg-status-sync-soft text-status-sync border-status-sync/35 hover:bg-status-sync/20 px-3"
          onClick={() => {
            if (onSyncClick) onSyncClick();
            else navigate('/sync');
          }}
        >
          <span className="hidden sm:inline">{t('topbar.syncPublish')}</span>
        </Button>

        {/* Layout Panel Toggles Group */}
        <div className="hidden lg:flex items-center rounded-lg border border-border-subtle bg-bg-panel/80 p-0.5 gap-0.5">
          <Tooltip content={t('topbar.toggleSidebar')}>
            <Button
              size="icon-sm"
              variant={sidebarOpen ? 'secondary' : 'ghost'}
              onClick={() => setSidebarOpen(!sidebarOpen)}
              aria-label={t('topbar.toggleSidebar')}
              className={sidebarOpen ? 'text-accent' : ''}
            >
              <PanelLeft className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>

          <Tooltip content={t('topbar.toggleDrawer')}>
            <Button
              size="icon-sm"
              variant={bottomDrawerOpen ? 'secondary' : 'ghost'}
              onClick={() => setBottomDrawerOpen(!bottomDrawerOpen)}
              aria-label={t('topbar.toggleDrawer')}
              className={bottomDrawerOpen ? 'text-accent' : ''}
            >
              <PanelBottom className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>

          <Tooltip content={t('topbar.toggleInspector')}>
            <Button
              size="icon-sm"
              variant={inspectorOpen ? 'secondary' : 'ghost'}
              onClick={() => setInspectorOpen(!inspectorOpen)}
              aria-label={t('topbar.toggleInspector')}
              className={inspectorOpen ? 'text-accent' : ''}
            >
              <PanelRight className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>

          <Tooltip content={t('topbar.reloadCatalog')}>
            <Button
              size="icon-sm"
              variant="ghost"
              onClick={() => void handleReloadCatalog()}
              aria-label={t('topbar.reloadCatalog')}
            >
              <RefreshCw className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>
        </div>

        {/* Offline Ready · 0 CDN Green Capsule */}
        <Badge variant="success" dot className="hidden 2xl:inline-flex px-2.5 py-1 text-[11px]">
          <WifiOff className="h-3 w-3 shrink-0" />
          <span>{t('runtime.offlineZeroCdn')}</span>
        </Badge>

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
                'inline-flex h-6 items-center gap-1 rounded-full px-2 text-[11px] font-medium transition-all cursor-pointer',
                theme === 'dark'
                  ? 'bg-bg-elevated text-accent border border-accent/40 shadow-xs'
                  : 'text-text-muted hover:text-text-primary border border-transparent',
              )}
            >
              <Moon className="h-3 w-3 shrink-0" />
              <span className="hidden sm:inline">{t('theme.dark')}</span>
            </button>
          </Tooltip>
          <Tooltip content={t('theme.switchToLight')}>
            <button
              type="button"
              aria-pressed={theme === 'light'}
              onClick={() => setTheme('light')}
              className={cn(
                'inline-flex h-6 items-center gap-1 rounded-full px-2 text-[11px] font-medium transition-all cursor-pointer',
                theme === 'light'
                  ? 'bg-bg-surface text-accent border border-accent/40 shadow-xs'
                  : 'text-text-muted hover:text-text-primary border border-transparent',
              )}
            >
              <Sun
                className={cn(
                  'h-3 w-3 shrink-0',
                  theme === 'light' ? 'text-status-warn' : 'text-current',
                )}
              />
              <span className="hidden sm:inline">{t('theme.light')}</span>
            </button>
          </Tooltip>
        </div>

        {/* 中 / EN Locale Capsule */}
        <Tooltip content={t('topbar.toggleLanguage')}>
          <button
            type="button"
            onClick={handleToggleLocale}
            aria-label={t('topbar.toggleLanguage')}
            className="inline-flex h-7 items-center gap-1 rounded-full border border-border-default bg-bg-panel px-2.5 text-[11px] font-mono hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer"
          >
            <span
              className={
                locale === 'zh-CN' ? 'font-semibold text-accent' : 'text-text-muted'
              }
            >
              中
            </span>
            <span className="text-text-subtle">/</span>
            <span
              className={
                locale === 'en-US' ? 'font-semibold text-accent' : 'text-text-muted'
              }
            >
              EN
            </span>
          </button>
        </Tooltip>

        {/* User Avatar Chip / Sign In */}
        {principal ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                className="flex h-8 items-center gap-2 rounded-full border border-border-default bg-bg-panel pl-1 pr-2.5 text-xs text-text-primary hover:bg-bg-hover hover:border-border-strong transition-colors cursor-pointer"
              >
                <span className="flex h-6 w-6 items-center justify-center rounded-full bg-accent text-text-inverse text-[11px] font-bold shrink-0">
                  {userInitial}
                </span>
                <span className="hidden xl:inline max-w-[92px] truncate font-medium">
                  {principal.username}
                </span>
                <ChevronDown className="h-3 w-3 text-text-muted shrink-0" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-60">
              <div className="flex items-center gap-2.5 px-2.5 py-2">
                <span className="flex h-8 w-8 items-center justify-center rounded-full bg-accent text-text-inverse text-xs font-bold shrink-0">
                  {userInitial}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="text-xs font-semibold text-text-primary truncate">
                    {principal.username}
                  </div>
                  <div className="text-[10px] text-text-muted font-mono truncate">
                    {t('topbar.authMethodLabel')}: {principal.authMethod}
                  </div>
                </div>
              </div>
              {principal.roles.length > 0 && (
                <div className="px-2.5 pb-2 flex flex-wrap gap-1">
                  {principal.roles.map((role) => (
                    <Badge key={role} variant="default" className="text-[10px]">
                      {role}
                    </Badge>
                  ))}
                </div>
              )}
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
            variant={connectionState === 'auth_required' ? 'primary' : 'outline'}
            leftIcon={<LogIn className="h-3.5 w-3.5" />}
            className="rounded-full"
            onClick={() => navigate('/login')}
          >
            <span className="hidden lg:inline">{t('topbar.signIn')}</span>
          </Button>
        )}
      </div>
    </header>
  );
}
