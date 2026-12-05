import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { CheckCircle2, Plug, Server, Trash2, XCircle } from 'lucide-react';
import { apiClient } from '@/api/client';
import type { RemoteAuthKind, RemoteInstanceProfile } from '@/platform';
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
} from '@/components/ui';

export function RemoteInstanceModal() {
  const { t } = useTranslation();
  const open = useWorkbenchStore((s) => s.remoteModalOpen);
  const setOpen = useWorkbenchStore((s) => s.setRemoteModalOpen);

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
          <DialogTitle className="flex items-center gap-2">
            <Server className="h-4 w-4 text-accent" />
            <span>{t('remoteModal.title')}</span>
          </DialogTitle>
          <DialogDescription>{t('remoteModal.description')}</DialogDescription>
        </DialogHeader>

        <form onSubmit={(e) => void handleSave(e)}>
          <DialogBody className="space-y-4">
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
                  value={secret}
                  onChange={(e) => setSecret(e.target.value)}
                  placeholder={t('remoteModal.secretPlaceholder')}
                />
              </div>
            </div>

            {testResult && (
              <div
                className={`flex items-center gap-2 rounded-md border px-3 py-2 text-xs ${
                  testResult.ok
                    ? 'border-status-ok/40 bg-status-ok/10 text-status-ok'
                    : 'border-status-err/40 bg-status-err/10 text-status-err'
                }`}
              >
                {testResult.ok ? (
                  <CheckCircle2 className="h-4 w-4 shrink-0" />
                ) : (
                  <XCircle className="h-4 w-4 shrink-0" />
                )}
                <span className="truncate">{testResult.detail}</span>
              </div>
            )}

            {remoteProfiles.length > 0 && (
              <div className="space-y-1.5 pt-2 border-t border-border-subtle">
                <div className="text-[11px] font-semibold uppercase tracking-wider text-text-muted">
                  {t('remoteModal.savedProfiles')}
                </div>
                <div className="space-y-1 max-h-36 overflow-auto">
                  {remoteProfiles.map((p) => (
                    <div
                      key={p.id}
                      className="flex items-center justify-between gap-2 rounded border border-border-subtle bg-bg-panel px-2.5 py-1.5 text-xs"
                    >
                      <div className="min-w-0">
                        <div className="font-medium text-text-primary truncate">{p.name}</div>
                        <div className="text-[11px] text-text-muted truncate">{p.baseUrl}</div>
                      </div>
                      <div className="flex items-center gap-1.5 shrink-0">
                        {p.environment && <Badge variant="outline">{p.environment}</Badge>}
                        <Button
                          size="xs"
                          variant="secondary"
                          onClick={async () => {
                            await setActiveInstance(p.id);
                            setOpen(false);
                          }}
                        >
                          Switch
                        </Button>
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
                  ))}
                </div>
              </div>
            )}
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
