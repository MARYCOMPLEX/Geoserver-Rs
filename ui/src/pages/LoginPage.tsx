import React, { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';
import { KeyRound, Lock, ShieldCheck, User } from 'lucide-react';
import { apiClient } from '@/api/client';
import { usePlatform } from '@/platform';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Input,
} from '@/components/ui';

export function LoginPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const platform = usePlatform();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);
  const setAuthSession = useInstanceStore((s) => s.setAuthSession);

  const [username, setUsername] = useState('admin');
  const [password, setPassword] = useState('');
  const [totpCode, setTotpCode] = useState('');
  const [submitting, setSubmitting] = useState(false);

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
    <div className="flex h-full w-full items-center justify-center p-6 overflow-auto">
      <Card className="w-full max-w-md">
        <CardHeader>
          <div className="flex items-center gap-2">
            <ShieldCheck className="h-4 w-4 text-accent" />
            <CardTitle>{t('login.title')}</CardTitle>
          </div>
          <Badge variant="outline">{activeInstanceId}</Badge>
        </CardHeader>

        <CardContent className="space-y-4">
          <CardDescription>{t('login.subtitle')}</CardDescription>

          {platform.isDesktop() && activeInstanceId === 'local' && (
            <div className="rounded-md border border-accent/30 bg-accent-soft px-3 py-2 text-xs text-accent">
              {t('login.desktopNotice')}
            </div>
          )}

          <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3">
            <div className="space-y-1">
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

            <div className="space-y-1">
              <label className="block text-xs font-medium text-text-secondary">
                {t('login.password')}
              </label>
              <Input
                required
                type="password"
                leftIcon={<Lock className="h-3.5 w-3.5" />}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="current-password"
              />
            </div>

            <div className="space-y-1">
              <label className="block text-xs font-medium text-text-secondary">
                {t('login.totp')}
              </label>
              <Input
                leftIcon={<KeyRound className="h-3.5 w-3.5" />}
                value={totpCode}
                onChange={(e) => setTotpCode(e.target.value)}
                placeholder="000000"
              />
            </div>

            <Button
              type="submit"
              variant="primary"
              loading={submitting}
              className="w-full mt-2"
            >
              {t('login.submit')}
            </Button>
          </form>
        </CardContent>
      </Card>
    </div>
  );
}
