import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  CheckCircle2,
  KeyRound,
  Lock,
  Plug,
  Plus,
  Server,
  ShieldCheck,
  Trash2,
  XCircle,
} from 'lucide-react';
import { apiClient } from '@/api/client';
import { usePlatform, type RemoteAuthKind, type RemoteInstanceProfile } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { useWorkbenchStore } from '@/store/workbenchStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  Select,
  cn,
} from '@/components/ui';

export function RemoteInstanceModal() {
  const { t } = useTranslation();
  const platform = usePlatform();
  const open = useWorkbenchStore((s) => s.remoteModalOpen);
  const setOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const remoteProfiles = useInstanceStore((s) => s.remoteProfiles);
  const upsertRemoteProfile = useInstanceStore((s) => s.upsertRemoteProfile);
  const removeRemoteProfile = useInstanceStore((s) => s.removeRemoteProfile);
  const setActiveInstance = useInstanceStore((s) => s.setActiveInstance);

  const [name, setName] = useState('');
  const [baseUrl, setBaseUrl] = useState('');
  const [environment, setEnvironment] =
    useState<NonNullable<RemoteInstanceProfile['environment']>>('production');
  const [authKind, setAuthKind] = useState<RemoteAuthKind>('bearer');
  const [secret, setSecret] = useState('');
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<{ ok: boolean; detail: string } | null>(null);

  const isDesktop = platform.isDesktop();

  const resetForm = () => {
    setName('');
    setBaseUrl('');
    setEnvironment('production');
    setAuthKind('bearer');
    setSecret('');
    setTestResult(null);
  };

  const handleTest = async () => {
    if (!baseUrl.trim()) return;
    setTesting(true);
    setTestResult(null);
    try {
      const status = await apiClient.system.status({
        silent: true,
        overrideTarget: {
          baseUrl: baseUrl.trim(),
          token: secret.trim() || null,
          authKind,
        },
      });
      setTestResult({
        ok: true,
        detail: `${status.product} v${status.version} (${status.catalog_backend}, rev ${status.catalog_revision})`,
      });
    } catch (err) {
      setTestResult({
        ok: false,
        detail: err instanceof Error ? err.message : t('connection.connectionFailed'),
      });
    } finally {
      setTesting(false);
    }
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || !baseUrl.trim()) return;
    const profile: RemoteInstanceProfile = {
      id: `remote-${Date.now()}`,
      name: name.trim(),
      baseUrl: baseUrl.trim().replace(/\/+$/, ''),
      authKind,
      environment,
      createdAt: new Date().toISOString(),
    };
    await upsertRemoteProfile(profile, secret.trim() || undefined);
    await setActiveInstance(profile.id);
    toast.success(t('connection.connectionSuccess'), profile.name);
    resetForm();
    setOpen(false);
  };

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent size="lg">
        <DialogHeader>
          <div className="flex flex-wrap items-center justify-between gap-2 pr-4">
            <DialogTitle className="flex items-center gap-2.5">
              <span className="flex h-8 w-8 items-center justify-center rounded-lg bg-accent-soft text-accent border border-accent/25">
                <Server className="h-4 w-4" />
              </span>
              <span>{t('remoteModal.title')}</span>
            </DialogTitle>
            <Badge variant="success" dot>
              <ShieldCheck className="h-3 w-3" />
              <span>
                {isDesktop ? t('remoteModal.keyringBadge') : t('remoteModal.sessionMemoryBadge')}
              </span>
            </Badge>
          </div>
          <DialogDescription className="mt-1">{t('remoteModal.description')}</DialogDescription>
        </DialogHeader>

        <form onSubmit={(e) => void handleSave(e)}>
          <DialogBody className="space-y-4">
            {/* OS Keyring / Session Isolation Security Callout */}
            <div className="flex items-start gap-2.5 rounded-xl border border-status-ok/35 bg-status-ok-soft px-3.5 py-2.5 text-xs">
              <KeyRound className="h-4 w-4 text-status-ok shrink-0 mt-0.5" />
              <p className="text-text-secondary leading-relaxed">
                {isDesktop
                  ? t('remoteModal.keyringDescDesktop')
                  : t('remoteModal.keyringDescBrowser')}
              </p>
            </div>

            {/* Saved Remote Instance Status Cards */}
            {remoteProfiles.length > 0 && (
              <div className="space-y-2">
                <div className="flex items-center justify-between text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                  <span>{t('remoteModal.savedProfiles')}</span>
                  <span className="font-mono tabular-nums">{remoteProfiles.length}</span>
                </div>
                <div className="space-y-2 max-h-44 overflow-auto pr-0.5">
                  {remoteProfiles.map((p) => {
                    const isActive = activeInstanceId === p.id;
                    return (
                      <div
                        key={p.id}
                        className={cn(
                          'flex items-center justify-between gap-3 rounded-xl border px-3 py-2.5 text-xs transition-colors',
                          isActive
                            ? 'border-accent/50 bg-accent-soft/50'
                            : 'border-border-subtle bg-bg-panel hover:border-border-default',
                        )}
                      >
                        <div className="flex items-center gap-2.5 min-w-0 flex-1">
                          <span
                            className={cn(
                              'h-2.5 w-2.5 rounded-full shrink-0',
                              isActive ? 'bg-status-ok' : 'bg-text-subtle',
                            )}
                          />
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5">
                              <span className="font-semibold text-text-primary truncate">
                                {p.name}
                              </span>
                              {p.environment && (
                                <Badge
                                  variant={
                                    p.environment === 'production'
                                      ? 'warning'
                                      : p.environment === 'staging'
                                        ? 'info'
                                        : p.environment === 'development'
                                          ? 'success'
                                          : 'secondary'
                                  }
                                  className="text-[10px] py-0"
                                >
                                  {p.environment}
                                </Badge>
                              )}
                              <Badge variant="outline" className="text-[10px] py-0 font-mono">
                                {p.authKind}
                              </Badge>
                            </div>
                            <div className="font-mono text-[11px] text-text-muted truncate mt-0.5">
                              {p.baseUrl}
                            </div>
                          </div>
                        </div>

                        <div className="flex items-center gap-1.5 shrink-0">
                          {isActive ? (
                            <Badge variant="success" dot>
                              {t('remoteModal.activeInstance')}
                            </Badge>
                          ) : (
                            <Button
                              size="xs"
                              variant="secondary"
                              onClick={async () => {
                                await setActiveInstance(p.id);
                                setOpen(false);
                              }}
                            >
                              {t('remoteModal.switchAction')}
                            </Button>
                          )}
                          <Button
                            size="icon-sm"
                            variant="ghost"
                            aria-label={t('remoteModal.deleteProfile')}
                            onClick={() => void removeRemoteProfile(p.id)}
                          >
                            <Trash2 className="h-3.5 w-3.5 text-status-err" />
                          </Button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {/* Add New Remote Profile Form Card */}
            <div className="rounded-xl border border-border-subtle bg-bg-surface p-3.5 space-y-3">
              <div className="flex items-center gap-1.5 text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                <Plus className="h-3.5 w-3.5 text-accent" />
                <span>{t('remoteModal.addNewProfile')}</span>
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <div className="space-y-1">
                  <label className="block text-xs font-medium text-text-secondary">
                    {t('remoteModal.name')} *
                  </label>
                  <Input
                    required
                    value={name}
                    onChange={(e) => setName(e.target.value)}
                    placeholder={t('remoteModal.namePlaceholder')}
                  />
                </div>
                <div className="space-y-1">
                  <label className="block text-xs font-medium text-text-secondary">
                    {t('remoteModal.environment')}
                  </label>
                  <Select
                    value={environment}
                    onValueChange={(v) =>
                      setEnvironment(v as NonNullable<RemoteInstanceProfile['environment']>)
                    }
                    options={[
                      { value: 'production', label: t('remoteModal.envProd') },
                      { value: 'staging', label: t('remoteModal.envStaging') },
                      { value: 'development', label: t('remoteModal.envDev') },
                      { value: 'custom', label: t('remoteModal.envCustom') },
                    ]}
                  />
                </div>
              </div>

              <div className="space-y-1">
                <label className="block text-xs font-medium text-text-secondary">
                  {t('remoteModal.baseUrl')} *
                </label>
                <Input
                  required
                  className="font-mono"
                  value={baseUrl}
                  onChange={(e) => setBaseUrl(e.target.value)}
                  placeholder={t('remoteModal.baseUrlPlaceholder')}
                />
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
                <div className="space-y-1">
                  <label className="block text-xs font-medium text-text-secondary">
                    {t('remoteModal.authKind')}
                  </label>
                  <Select
                    value={authKind}
                    onValueChange={(v) => setAuthKind(v as RemoteAuthKind)}
                    options={[
                      { value: 'bearer', label: t('remoteModal.authBearer') },
                      { value: 'api_key', label: t('remoteModal.authApiKey') },
                      { value: 'basic', label: t('remoteModal.authBasic') },
                    ]}
                  />
                </div>
                <div className="space-y-1">
                  <label className="block text-xs font-medium text-text-secondary">
                    {t('remoteModal.secret')}
                  </label>
                  <Input
                    type="password"
                    leftIcon={<Lock className="h-3.5 w-3.5" />}
                    value={secret}
                    onChange={(e) => setSecret(e.target.value)}
                    placeholder={t('remoteModal.secretPlaceholder')}
                  />
                </div>
              </div>

              {testResult && (
                <div
                  className={cn(
                    'flex items-center gap-2 rounded-lg border px-3 py-2 text-xs',
                    testResult.ok
                      ? 'border-status-ok/40 bg-status-ok-soft text-status-ok'
                      : 'border-status-err/40 bg-status-err-soft text-status-err',
                  )}
                >
                  {testResult.ok ? (
                    <CheckCircle2 className="h-4 w-4 shrink-0" />
                  ) : (
                    <XCircle className="h-4 w-4 shrink-0" />
                  )}
                  <span className="truncate font-mono">{testResult.detail}</span>
                </div>
              )}
            </div>
          </DialogBody>

          <DialogFooter>
            <Button
              variant="outline"
              loading={testing}
              leftIcon={<Plug className="h-3.5 w-3.5" />}
              onClick={() => void handleTest()}
              disabled={!baseUrl.trim()}
            >
              {t('connection.testConnection')}
            </Button>
            <Button variant="ghost" onClick={() => setOpen(false)}>
              {t('common.cancel')}
            </Button>
            <Button variant="primary" type="submit" disabled={!name.trim() || !baseUrl.trim()}>
              {t('remoteModal.saveAndConnect')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
