import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import {
  ArrowLeft,
  Eye,
  EyeOff,
  HardDrive,
  KeyRound,
  Lock,
  Moon,
  Server,
  ShieldCheck,
  Sun,
  User,
  WifiOff,
} from 'lucide-react';
import { apiClient } from '@/api/client';
import { usePlatform } from '@/platform';
import { useHasShellLoginChrome } from '@/components/layout/AppShell';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import i18n from '@/i18n';
import { Badge, Button, Input, Switch, cn } from '@/components/ui';

export function LoginPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const platform = usePlatform();
  const hasShellLoginChrome = useHasShellLoginChrome();

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const localSession = useInstanceStore((s) => s.localSession);
  const remoteProfiles = useInstanceStore((s) => s.remoteProfiles);
  const setAuthSession = useInstanceStore((s) => s.setAuthSession);

  const theme = useWorkbenchStore((s) => s.theme);
  const setTheme = useWorkbenchStore((s) => s.setTheme);
  const locale = useWorkbenchStore((s) => s.locale);
  const setLocale = useWorkbenchStore((s) => s.setLocale);
  const setRemoteModalOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

  const [username, setUsername] = useState('admin');
  const [password, setPassword] = useState('');
  const [totpCode, setTotpCode] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [rememberKeyring, setRememberKeyring] = useState(platform.isDesktop());
  const [submitting, setSubmitting] = useState(false);

  const isDesktop = platform.isDesktop();
  const activeRemote = remoteProfiles.find((p) => p.id === activeInstanceId);
  const targetServerLabel =
    activeInstanceId === 'local'
      ? localSession
        ? `127.0.0.1:${localSession.port}`
        : typeof window !== 'undefined' && window.location.host
          ? window.location.host
          : '127.0.0.1'
      : (activeRemote?.baseUrl ?? activeInstanceId);

  const handleToggleLocale = () => {
    const next = locale === 'zh-CN' ? 'en-US' : 'zh-CN';
    setLocale(next);
    void i18n.changeLanguage(next);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!username.trim() || !password) return;
    setSubmitting(true);
    try {
      const res = await apiClient.auth.login({
        username: username.trim(),
        password,
        totp_code: totpCode.trim() || undefined,
      });
      setAuthSession(activeInstanceId, res.access_token, {
        id: res.user.id,
        username: res.user.username,
        roles: res.user.roles,
        authMethod: res.user.auth_method,
      });
      toast.success(t('connection.connected'), res.user.username);
      navigate('/');
    } catch {
      // handled by global ApiClient error toast
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="relative flex min-h-full w-full flex-col items-center justify-center p-6 overflow-auto bg-bg-canvas">
      {/* Dual-theme subtle dot matrix + top radial accent glow */}
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 opacity-60"
        style={{
          backgroundImage:
            'radial-gradient(var(--gs-border-default) 1px, transparent 1px)',
          backgroundSize: '24px 24px',
        }}
      />
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-0"
        style={{
          background:
            'radial-gradient(ellipse 68% 44% at 50% 0%, var(--gs-accent-soft), transparent 72%)',
        }}
      />

      {/* Standalone top-right quick theme + locale switcher (deferred to AppShell chrome when mounted inside AppShell) */}
      {!hasShellLoginChrome && (
        <div className="fixed right-4 top-4 z-30 flex items-center gap-2 rounded-full px-2 py-1.5 gs-glass-hud">
          <div
            role="group"
            aria-label={t('topbar.toggleTheme')}
            className="inline-flex items-center rounded-full border border-border-default bg-bg-panel p-0.5"
          >
            <button
              type="button"
              aria-pressed={theme === 'dark'}
              onClick={() => setTheme('dark')}
              className={cn(
                'inline-flex h-6 items-center gap-1 rounded-full px-2.5 text-[11px] font-medium transition-all cursor-pointer',
                theme === 'dark'
                  ? 'bg-bg-elevated text-accent border border-accent/40 shadow-xs'
                  : 'text-text-muted hover:text-text-primary border border-transparent',
              )}
            >
              <Moon className="h-3 w-3" />
              <span>{t('theme.dark')}</span>
            </button>
            <button
              type="button"
              aria-pressed={theme === 'light'}
              onClick={() => setTheme('light')}
              className={cn(
                'inline-flex h-6 items-center gap-1 rounded-full px-2.5 text-[11px] font-medium transition-all cursor-pointer',
                theme === 'light'
                  ? 'bg-bg-surface text-accent border border-accent/40 shadow-xs'
                  : 'text-text-muted hover:text-text-primary border border-transparent',
              )}
            >
              <Sun
                className={cn(
                  'h-3 w-3',
                  theme === 'light' ? 'text-status-warn' : 'text-current',
                )}
              />
              <span>{t('theme.light')}</span>
            </button>
          </div>

          <button
            type="button"
            onClick={handleToggleLocale}
            aria-label={t('topbar.toggleLanguage')}
            className="inline-flex h-7 items-center gap-1 rounded-full border border-border-default bg-bg-panel px-2.5 text-[11px] font-mono hover:bg-bg-hover transition-colors cursor-pointer"
          >
            <span className={locale === 'zh-CN' ? 'font-semibold text-accent' : 'text-text-muted'}>
              中
            </span>
            <span className="text-text-subtle">/</span>
            <span className={locale === 'en-US' ? 'font-semibold text-accent' : 'text-text-muted'}>
              EN
            </span>
          </button>
        </div>
      )}

      {/* Centered Zero-Trust Login Card (Figma Board 14) */}
      <div className="relative z-10 w-full max-w-[440px] space-y-4">
        <div className="rounded-2xl border border-border-default bg-bg-surface/95 backdrop-blur-md gs-card-elevated overflow-hidden">
          {/* Card Brand Header */}
          <div className="flex flex-col items-center text-center px-6 pt-7 pb-5 border-b border-border-subtle">
            <div className="flex h-12 w-12 items-center justify-center rounded-xl bg-accent text-text-inverse font-bold text-lg tracking-tight gs-glow-accent">
              GS
            </div>
            <h1 className="mt-3.5 text-lg font-semibold tracking-tight text-text-primary">
              {t('login.title')}
            </h1>
            <p className="mt-1 text-xs text-text-muted leading-relaxed max-w-sm">
              {t('login.subtitle')}
            </p>

            {/* Target Server Indicator Pill */}
            <button
              type="button"
              onClick={() => setRemoteModalOpen(true)}
              className="mt-4 inline-flex max-w-full items-center gap-2 rounded-full border border-border-default bg-bg-panel px-3 py-1 text-[11px] text-text-secondary hover:border-accent/45 hover:bg-bg-hover transition-colors cursor-pointer"
            >
              <span className="h-2 w-2 rounded-full bg-status-ok shrink-0" />
              {activeInstanceId === 'local' ? (
                <HardDrive className="h-3.5 w-3.5 text-accent shrink-0" />
              ) : (
                <Server className="h-3.5 w-3.5 text-status-info shrink-0" />
              )}
              <span className="text-text-muted shrink-0">{t('login.targetServer')}:</span>
              <span className="font-mono font-medium text-text-primary truncate">
                {targetServerLabel}
              </span>
            </button>
          </div>

          {/* Card Body */}
          <div className="p-6 space-y-4">
            {isDesktop && activeInstanceId === 'local' && (
              <div className="rounded-xl border border-accent/30 bg-accent-soft px-3.5 py-2.5 text-xs text-accent leading-relaxed">
                {t('login.desktopNotice')}
              </div>
            )}

            <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3.5">
              <div className="space-y-1.5">
                <label className="block text-xs font-medium text-text-secondary">
                  {t('login.username')}
                </label>
                <Input
                  required
                  leftIcon={<User className="h-3.5 w-3.5" />}
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  autoComplete="username"
                />
              </div>

              <div className="space-y-1.5">
                <label className="block text-xs font-medium text-text-secondary">
                  {t('login.password')}
                </label>
                <Input
                  required
                  type={showPassword ? 'text' : 'password'}
                  leftIcon={<Lock className="h-3.5 w-3.5" />}
                  rightElement={
                    <button
                      type="button"
                      onClick={() => setShowPassword((prev) => !prev)}
                      aria-label={showPassword ? 'Hide password' : 'Show password'}
                      className="text-text-muted hover:text-text-primary p-0.5 rounded cursor-pointer"
                    >
                      {showPassword ? (
                        <EyeOff className="h-3.5 w-3.5" />
                      ) : (
                        <Eye className="h-3.5 w-3.5" />
                      )}
                    </button>
                  }
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  autoComplete="current-password"
                />
              </div>

              <div className="space-y-1.5">
                <div className="flex items-center justify-between">
                  <label className="block text-xs font-medium text-text-secondary">
                    {t('login.totp')}
                  </label>
                  <Badge variant="outline" className="text-[10px] py-0">
                    {t('login.totpOptional')}
                  </Badge>
                </div>
                <Input
                  leftIcon={<KeyRound className="h-3.5 w-3.5" />}
                  className="font-mono tracking-widest"
                  value={totpCode}
                  onChange={(e) => setTotpCode(e.target.value)}
                  placeholder="000000"
                  inputMode="numeric"
                />
              </div>

              {/* Remember Session in OS Keyring Row */}
              <div className="flex items-center justify-between gap-3 rounded-xl border border-border-subtle bg-bg-panel px-3 py-2.5">
                <div className="flex items-center gap-2 min-w-0">
                  <KeyRound className="h-3.5 w-3.5 text-accent shrink-0" />
                  <span className="text-[11.5px] text-text-secondary leading-snug">
                    {isDesktop ? t('login.rememberKeyring') : t('login.rememberSession')}
                  </span>
                </div>
                <Switch
                  checked={rememberKeyring}
                  onCheckedChange={setRememberKeyring}
                  aria-label={isDesktop ? t('login.rememberKeyring') : t('login.rememberSession')}
                />
              </div>

              <Button
                type="submit"
                size="lg"
                variant="primary"
                loading={submitting}
                className="w-full gs-glow-accent"
              >
                {t('login.submit')}
              </Button>
            </form>

            {/* Green Zero Hardcoded Default Password Security Commitment Card */}
            <div className="rounded-xl border border-status-ok/35 bg-status-ok-soft p-3.5">
              <div className="flex items-start gap-2.5">
                <ShieldCheck className="h-4 w-4 text-status-ok shrink-0 mt-0.5" />
                <div className="space-y-1 min-w-0">
                  <div className="text-xs font-semibold text-status-ok">
                    {t('login.zeroTrustTitle')}
                  </div>
                  <p className="text-[11.5px] text-text-secondary leading-relaxed">
                    {t('login.zeroTrustDesc')}
                  </p>
                </div>
              </div>
            </div>
          </div>
        </div>

        {/* Footer Air-Gapped Status & Back Link */}
        <div className="flex items-center justify-between gap-2 px-1 text-[11px] text-text-muted">
          <span className="inline-flex items-center gap-1.5">
            <WifiOff className="h-3.5 w-3.5 text-status-ok" />
            <span>{t('login.airGappedNote')}</span>
          </span>
          <button
            type="button"
            onClick={() => navigate('/')}
            className="inline-flex items-center gap-1 text-text-secondary hover:text-accent transition-colors cursor-pointer"
          >
            <ArrowLeft className="h-3 w-3" />
            <span>{t('login.backToWorkbench')}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
