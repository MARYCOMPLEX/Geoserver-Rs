import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ArrowRight,
  CheckCircle2,
  Clock,
  Edit3,
  Fingerprint,
  GitBranch,
  KeyRound,
  Lock,
  Plus,
  RefreshCw,
  Save,
  Search,
  Shield,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  UserPlus,
  Users,
  UsersRound,
} from 'lucide-react';
import {
  apiClient,
  queryKeys,
  type ApiKeyInfo,
  type AuthProviderConfig,
  type GroupInfo,
  type RoleInfo,
  type UserInfo,
} from '@/api';
import { useInstanceStore } from '@/store/instanceStore';
import { toast } from '@/store/toastStore';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  DataTable,
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
  Select,
  Switch,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  cn,
  type ColumnDef,
} from '@/components/ui';
import { MonacoCodeEditor } from '@/components/editor';
import { useStudioTr } from '@/pages/studio/studioUtils';
import {
  AdminPageHeader,
  CopyInlineButton,
  FieldLabel,
  RefreshButton,
  StatusPill,
  formatTimestamp,
} from './shared';

const ALL_API_KEY_SCOPES = [
  'ogc:read',
  'ogc:write',
  'tiles:read',
  'styles:read',
  'styles:write',
  'admin:read',
  'admin:write',
  'sync:push',
];

function generateStrongPassword(): string {
  const alphabet = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*';
  const buf = new Uint8Array(18);
  crypto.getRandomValues(buf);
  return Array.from(buf, (b) => alphabet[b % alphabet.length] ?? 'A').join('');
}

function buildRoleInheritanceChain(role: RoleInfo, allRoles: RoleInfo[]): string[] {
  const byName = new Map<string, RoleInfo>();
  for (const r of allRoles) {
    byName.set(r.name, r);
  }
  const chain: string[] = [role.name];
  const visited = new Set<string>([role.name]);
  let current = role.parent_role ?? null;
  while (current && !visited.has(current)) {
    chain.push(current);
    visited.add(current);
    const parentObj = byName.get(current);
    current = parentObj?.parent_role ?? null;
  }
  return chain;
}

function providerKindLabel(kind: AuthProviderConfig['kind']): string {
  switch (kind) {
    case 'OIDC':
      return 'OIDC SSO (PKCE)';
    case 'LOCAL':
      return 'Local Argon2id';
    case 'JWT':
      return 'JWT Bearer';
    case 'API_KEY':
      return 'X-API-Key';
    case 'BASIC':
      return 'HTTP Basic';
    case 'LDAP':
      return 'LDAP / AD';
    case 'PROXY_HEADER':
      return 'Trusted Proxy Header';
    default:
      return kind;
  }
}

export function SecurityPage() {
  const tr = useStudioTr();
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [activeTab, setActiveTab] = useState('api-keys');

  // API Keys filter & rotation state
  const [keySearch, setKeySearch] = useState('');
  const [keyPolicyFilter, setKeyPolicyFilter] = useState<'ALL' | 'HEADER_ONLY' | 'LEGACY_URL'>('ALL');
  const [rotatingFromKey, setRotatingFromKey] = useState<ApiKeyInfo | null>(null);
  const [revokeOldOnRotate, setRevokeOldOnRotate] = useState(false);

  // Users modal
  const [userModalOpen, setUserModalOpen] = useState(false);
  const [editingUser, setEditingUser] = useState<UserInfo | null>(null);
  const [uUsername, setUUsername] = useState('');
  const [uPassword, setUPassword] = useState('');
  const [uRoles, setURoles] = useState<string[]>(['ROLE_USER']);
  const [uEnabled, setUEnabled] = useState(true);

  // Roles modal
  const [roleModalOpen, setRoleModalOpen] = useState(false);
  const [rName, setRName] = useState('');
  const [rParent, setRParent] = useState('__none__');
  const [rDesc, setRDesc] = useState('');

  // API Key modal & created plaintext secret banner
  const [keyModalOpen, setKeyModalOpen] = useState(false);
  const [kName, setKName] = useState('');
  const [kScopes, setKScopes] = useState<string[]>(['ogc:read', 'tiles:read']);
  const [kAllowUrlParam, setKAllowUrlParam] = useState(false); // Default FALSE per AUTH-07 / B3!
  const [kExpiresAt, setKExpiresAt] = useState('');
  const [createdKeySecret, setCreatedKeySecret] = useState<ApiKeyInfo | null>(null);

  // Auth Provider editor
  const [selectedProvider, setSelectedProvider] = useState<AuthProviderConfig | null>(null);
  const [providerEnabled, setProviderEnabled] = useState(true);
  const [providerPriority, setProviderPriority] = useState(10);
  const [providerConfigJson, setProviderConfigJson] = useState('{}');

  const usersQuery = useQuery({
    queryKey: queryKeys.users(activeInstanceId),
    queryFn: () => apiClient.security.listUsers(),
    retry: false,
  });

  const rolesQuery = useQuery({
    queryKey: queryKeys.roles(activeInstanceId),
    queryFn: () => apiClient.security.listRoles(),
    retry: false,
  });

  const groupsQuery = useQuery({
    queryKey: queryKeys.groups(activeInstanceId),
    queryFn: () => apiClient.security.listGroups(),
    retry: false,
  });

  const apiKeysQuery = useQuery({
    queryKey: queryKeys.apiKeys(activeInstanceId),
    queryFn: () => apiClient.security.listApiKeys(),
    retry: false,
  });

  const providersQuery = useQuery({
    queryKey: queryKeys.authProviders(activeInstanceId),
    queryFn: () => apiClient.security.listAuthProviders(),
    retry: false,
  });

  const users = usersQuery.data ?? [];
  const roles = rolesQuery.data ?? [];
  const groups = groupsQuery.data ?? [];
  const apiKeys = apiKeysQuery.data ?? [];
  const providers = providersQuery.data ?? [];

  const availableRoleNames = useMemo(() => {
    const base = new Set(['ROLE_ADMIN', 'ROLE_WORKSPACE_ADMIN', 'ROLE_EDITOR', 'ROLE_USER']);
    for (const r of roles) base.add(r.name);
    return Array.from(base);
  }, [roles]);

  const sortedProviders = useMemo(
    () => [...providers].sort((a, b) => a.priority - b.priority),
    [providers],
  );

  const headerOnlyKeyCount = useMemo(
    () => apiKeys.filter((k) => !k.allow_url_param).length,
    [apiKeys],
  );
  const legacyUrlKeyCount = useMemo(
    () => apiKeys.filter((k) => k.allow_url_param).length,
    [apiKeys],
  );

  const filteredApiKeys = useMemo(() => {
    const q = keySearch.trim().toLowerCase();
    return apiKeys.filter((k) => {
      if (keyPolicyFilter === 'HEADER_ONLY' && k.allow_url_param) return false;
      if (keyPolicyFilter === 'LEGACY_URL' && !k.allow_url_param) return false;
      if (!q) return true;
      return (
        k.name.toLowerCase().includes(q) ||
        k.prefix.toLowerCase().includes(q) ||
        k.scopes.some((s) => s.toLowerCase().includes(q))
      );
    });
  }, [apiKeys, keySearch, keyPolicyFilter]);

  const enabledUsersCount = useMemo(() => users.filter((u) => u.enabled).length, [users]);
  const totpUsersCount = useMemo(() => users.filter((u) => u.totp_enabled).length, [users]);
  const oidcProvider = useMemo(
    () => sortedProviders.find((p) => p.kind === 'OIDC') ?? null,
    [sortedProviders],
  );

  const invalidateAll = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'security'] });
  };

  const openCreateUserModal = () => {
    setEditingUser(null);
    setUUsername('');
    setUPassword(generateStrongPassword());
    setURoles(['ROLE_USER']);
    setUEnabled(true);
    setUserModalOpen(true);
  };

  const openCreateRoleModal = () => {
    setRName('');
    setRParent('__none__');
    setRDesc('');
    setRoleModalOpen(true);
  };

  const openCreateKeyModal = () => {
    setRotatingFromKey(null);
    setRevokeOldOnRotate(false);
    setKName('');
    setKScopes(['ogc:read', 'tiles:read']);
    setKAllowUrlParam(false);
    setKExpiresAt('');
    setKeyModalOpen(true);
  };

  const openRotatePolicyModal = (key: ApiKeyInfo, nextHeaderOnly: boolean) => {
    setRotatingFromKey(key);
    setRevokeOldOnRotate(false);
    setKName(key.name);
    setKScopes([...key.scopes]);
    setKAllowUrlParam(!nextHeaderOnly);
    setKExpiresAt(key.expires_at ? key.expires_at.slice(0, 10) : '');
    setKeyModalOpen(true);
  };

  const openProviderEditor = (p: AuthProviderConfig) => {
    setSelectedProvider(p);
    setProviderEnabled(p.enabled);
    setProviderPriority(p.priority);
    setProviderConfigJson(JSON.stringify(p.config ?? {}, null, 2));
  };

  /* Mutations */
  const saveUserMutation = useMutation({
    mutationFn: () => {
      if (editingUser) {
        return apiClient.security.updateUser(editingUser.id, {
          enabled: uEnabled,
          roles: uRoles,
          ...(uPassword.trim() ? { password: uPassword } : {}),
        });
      }
      return apiClient.security.createUser({
        username: uUsername.trim(),
        password: uPassword,
        roles: uRoles,
        enabled: uEnabled,
      });
    },
    onSuccess: (u) => {
      toast.success(
        editingUser ? tr('Account updated', '账户已更新') : tr('Local account created', '本地账户已创建'),
        u.username,
      );
      invalidateAll();
      setUserModalOpen(false);
    },
  });

  const deleteUserMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.deleteUser(id),
    onSuccess: () => {
      toast.success(tr('Account deleted', '账户已删除'));
      invalidateAll();
    },
  });

  const createRoleMutation = useMutation({
    mutationFn: () =>
      apiClient.security.createRole({
        name: rName.trim(),
        parent_role: rParent === '__none__' ? null : rParent,
        description: rDesc.trim() || undefined,
      }),
    onSuccess: (r) => {
      toast.success(tr('Role created', '角色已创建'), r.name);
      invalidateAll();
      setRoleModalOpen(false);
    },
  });

  const deleteRoleMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.deleteRole(id),
    onSuccess: () => {
      toast.success(tr('Role deleted', '角色已删除'));
      invalidateAll();
    },
  });

  const revokeApiKeyMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.revokeApiKey(id),
    onSuccess: () => {
      toast.success(tr('API key revoked', 'API Key 已吊销'));
      invalidateAll();
    },
  });

  const createApiKeyMutation = useMutation({
    mutationFn: async () => {
      const issued = await apiClient.security.createApiKey({
        name: kName.trim(),
        scopes: kScopes,
        allow_url_param: kAllowUrlParam,
        expires_at: kExpiresAt.trim() ? new Date(kExpiresAt).toISOString() : null,
      });
      if (rotatingFromKey && revokeOldOnRotate) {
        await apiClient.security.revokeApiKey(rotatingFromKey.id);
      }
      return issued;
    },
    onSuccess: (key) => {
      toast.success(
        rotatingFromKey
          ? tr('API key rotated with new policy', 'API Key 策略已轮换签发')
          : tr('API key issued', 'API Key 签发成功'),
        `${key.name} · ${
          key.allow_url_param
            ? tr('Allow ?authkey= (Legacy)', '允许 ?authkey= (遗留)')
            : tr('Header-Only (Secure)', '仅请求头 (安全)')
        }`,
      );
      invalidateAll();
      setKeyModalOpen(false);
      setRotatingFromKey(null);
      setRevokeOldOnRotate(false);
      setCreatedKeySecret(key);
    },
  });

  const saveProviderMutation = useMutation({
    mutationFn: () => {
      if (!selectedProvider) throw new Error('No provider selected');
      const parsed = JSON.parse(providerConfigJson) as Record<string, unknown>;
      return apiClient.security.updateAuthProvider(selectedProvider.id, {
        enabled: providerEnabled,
        priority: providerPriority,
        config: parsed,
      });
    },
    onSuccess: (p) => {
      toast.success(tr('Auth provider updated', '认证提供程序已更新'), p.name);
      invalidateAll();
      setSelectedProvider(null);
    },
    onError: (err) => {
      if (err instanceof SyntaxError) {
        toast.error(tr('Invalid JSON configuration', 'JSON 配置格式无效'), err.message);
      }
    },
  });

  /* Columns */
  const userColumns = useMemo<ColumnDef<UserInfo, unknown>[]>(
    () => [
      {
        accessorKey: 'username',
        header: tr('Username', '用户名'),
        cell: ({ row }) => (
          <div className="flex items-center gap-2.5 font-medium text-text-primary">
            <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-accent-soft text-xs font-semibold text-accent uppercase">
              {row.original.username.slice(0, 1)}
            </span>
            <span className="truncate">{row.original.username}</span>
            {row.original.totp_enabled && <Badge variant="info">2FA TOTP</Badge>}
          </div>
        ),
      },
      {
        accessorKey: 'enabled',
        header: tr('Status', '状态'),
        cell: ({ row }) => (
          <StatusPill
            enabled={row.original.enabled}
            trueLabel={tr('Enabled', '启用')}
            falseLabel={tr('Disabled', '停用')}
          />
        ),
      },
      {
        accessorKey: 'roles',
        header: tr('Assigned Roles', '绑定角色'),
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1.5">
            {row.original.roles.map((r) => (
              <Badge key={r} variant={r === 'ROLE_ADMIN' ? 'default' : 'outline'} className="font-mono">
                {r}
              </Badge>
            ))}
          </div>
        ),
      },
      {
        accessorKey: 'last_login_at',
        header: tr('Last Login', '最近登录'),
        cell: ({ row }) => (
          <span className="font-mono text-xs text-text-muted tabular-nums">
            {formatTimestamp(row.original.last_login_at)}
          </span>
        ),
      },
      {
        id: 'actions',
        header: tr('Actions', '操作'),
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex items-center gap-1">
            <Button
              size="xs"
              variant="ghost"
              title={tr('Edit account', '编辑账户')}
              onClick={() => {
                setEditingUser(row.original);
                setUUsername(row.original.username);
                setUPassword('');
                setURoles([...row.original.roles]);
                setUEnabled(row.original.enabled);
                setUserModalOpen(true);
              }}
            >
              <Edit3 className="h-3 w-3" />
            </Button>
            <Button
              size="xs"
              variant="ghost"
              title={tr('Delete account', '删除账户')}
              className="text-status-err hover:text-status-err"
              onClick={() => deleteUserMutation.mutate(row.original.id)}
            >
              <Trash2 className="h-3 w-3" />
            </Button>
          </div>
        ),
      },
    ],
    [deleteUserMutation, tr],
  );

  const roleColumns = useMemo<ColumnDef<RoleInfo, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: tr('Role Name', '角色标识'),
        cell: ({ row }) => (
          <div className="flex items-center gap-2 font-mono font-medium text-text-primary">
            <span>{row.original.name}</span>
            {row.original.system_role && <Badge variant="default">{tr('System', '系统内置')}</Badge>}
          </div>
        ),
      },
      {
        accessorKey: 'parent_role',
        header: tr('Inherits From', '继承自父角色'),
        cell: ({ row }) =>
          row.original.parent_role ? (
            <Badge variant="sync" className="font-mono">
              ↳ {row.original.parent_role}
            </Badge>
          ) : (
            <span className="text-text-subtle">{tr('Root role', '根角色')}</span>
          ),
      },
      {
        accessorKey: 'description',
        header: tr('Description', '职责说明'),
        cell: ({ row }) => (
          <span className="text-text-secondary">{row.original.description || '—'}</span>
        ),
      },
      {
        id: 'actions',
        header: tr('Actions', '操作'),
        enableSorting: false,
        cell: ({ row }) => (
          <Button
            size="xs"
            variant="ghost"
            disabled={row.original.system_role}
            className="text-status-err hover:text-status-err"
            onClick={() => deleteRoleMutation.mutate(row.original.id)}
          >
            <Trash2 className="h-3 w-3" />
          </Button>
        ),
      },
    ],
    [deleteRoleMutation, tr],
  );

  const groupColumns = useMemo<ColumnDef<GroupInfo, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: tr('Group Name', '用户组名称'),
        cell: ({ row }) => <span className="font-medium text-text-primary">{row.original.name}</span>,
      },
      {
        accessorKey: 'roles',
        header: tr('Roles', '关联角色'),
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.roles.map((r) => (
              <Badge key={r} variant="outline" className="font-mono">
                {r}
              </Badge>
            ))}
          </div>
        ),
      },
      {
        accessorKey: 'members',
        header: tr('Members', '组成员'),
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.members.length === 0 ? (
              <span className="text-text-muted">{tr('No members', '暂无成员')}</span>
            ) : (
              row.original.members.map((m) => (
                <Badge key={m} variant="secondary">
                  {m}
                </Badge>
              ))
            )}
          </div>
        ),
      },
    ],
    [tr],
  );

  const isAnyFetching =
    usersQuery.isFetching ||
    rolesQuery.isFetching ||
    groupsQuery.isFetching ||
    apiKeysQuery.isFetching ||
    providersQuery.isFetching;

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg-canvas">
      <AdminPageHeader
        title={tr('Zero-Trust Auth & Security Governance', '零信任认证与安全治理')}
        subtitle={tr(
          'Argon2id local accounts, OIDC SSO (PKCE) auth chain, RBAC role matrix, and B3 header-first API key governance.',
          'Argon2id 本地账户、OIDC SSO (PKCE) 认证链、角色继承矩阵与 B3 请求头优先 API Keys 管控。',
        )}
        icon={<Shield className="h-5 w-5" />}
        badge={
          <Badge variant="default" dot>
            Zero-Trust · B3
          </Badge>
        }
        actions={
          <>
            <RefreshButton loading={isAnyFetching} onClick={invalidateAll} label={tr('Refresh Status', '刷新状态')} />
            <Button
              size="sm"
              variant="primary"
              leftIcon={<KeyRound className="h-4 w-4" />}
              onClick={openCreateKeyModal}
            >
              {tr('Issue API Key', '签发 API Key')}
            </Button>
          </>
        }
      />

      {/* B3 Prominent Header-Only Security Policy Banner */}
      <div className="shrink-0 border-b border-border-subtle bg-bg-panel/50 px-6 py-4">
        <div className="mx-auto max-w-7xl flex flex-wrap items-center justify-between gap-4 rounded-xl border border-accent/35 bg-accent-soft px-5 py-3.5 text-accent">
          <div className="flex items-start gap-3 min-w-0 flex-1">
            <div className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-accent/30 bg-bg-surface/80 text-accent">
              <ShieldCheck className="h-5 w-5" />
            </div>
            <div className="min-w-0 space-y-1">
              <div className="flex flex-wrap items-center gap-2 text-sm font-semibold text-accent">
                <span>
                  {tr(
                    'B3 Header-First X-API-Key Policy Enforced (AUTH-07)',
                    'B3 默认 X-API-Key 请求头安全策略已强制生效 (AUTH-07)',
                  )}
                </span>
                <Badge variant="default" className="font-mono">
                  Header-First
                </Badge>
              </div>
              <p className="text-xs leading-relaxed text-text-secondary">
                {tr('All newly issued keys disable the URL ', '所有新签发密钥默认禁用 URL ')}
                <code className="rounded bg-bg-surface/80 px-1.5 py-0.5 font-mono text-xs text-accent">
                  ?authkey=
                </code>
                {tr(
                  ' query parameter by default to prevent credential leaks in reverse-proxy logs and Referer headers; legacy compatibility can be enabled per key for older GIS clients.',
                  ' 查询参数，严防凭据泄露至反向代理日志与 Referer；仅针对老旧 GIS 客户端支持按单密钥显式开启遗留兼容。',
                )}
              </p>
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            <Badge variant="success" dot>
              {tr('Header-Only (Secure)', '仅请求头 (安全)')}: {headerOnlyKeyCount}
            </Badge>
            <Badge variant={legacyUrlKeyCount > 0 ? 'warning' : 'secondary'} dot>
              {tr('Allow ?authkey= (Legacy)', '允许 ?authkey= (遗留)')}: {legacyUrlKeyCount}
            </Badge>
          </div>
        </div>
      </div>

      <Tabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <div className="shrink-0 border-b border-border-subtle bg-bg-surface/80 px-6 py-3">
          <div className="mx-auto max-w-7xl">
            <TabsList variant="segmented" className="flex-wrap">
              <TabsTrigger value="api-keys" variant="segmented">
                <KeyRound className="h-4 w-4" />
                {tr('API Keys', 'API Keys 治理')} ({apiKeys.length})
              </TabsTrigger>
              <TabsTrigger value="users" variant="segmented">
                <Users className="h-4 w-4" />
                {tr('Local Accounts', '本地账户')} ({users.length})
              </TabsTrigger>
              <TabsTrigger value="providers" variant="segmented">
                <Lock className="h-4 w-4" />
                {tr('OIDC SSO & Auth Chain', 'OIDC SSO & 认证链')} ({providers.length})
              </TabsTrigger>
              <TabsTrigger value="roles" variant="segmented">
                <GitBranch className="h-4 w-4" />
                {tr('Role Matrix', '角色继承矩阵')} ({roles.length})
              </TabsTrigger>
              <TabsTrigger value="groups" variant="segmented">
                <UsersRound className="h-4 w-4" />
                {tr('Groups', '用户组映射')} ({groups.length})
              </TabsTrigger>
            </TabsList>
          </div>
        </div>

        {/* TAB 1: API KEYS GOVERNANCE + BOTTOM GOVERNANCE MATRIX (Figma Screen 12 Left) */}
        <TabsContent value="api-keys" className="flex-1 overflow-auto p-6">
          <div className="mx-auto max-w-7xl space-y-6">
            {createdKeySecret?.plaintext_key && (
              <div className="rounded-xl border border-status-ok/40 bg-status-ok-soft p-4 text-sm space-y-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="flex items-center gap-2 font-semibold text-status-ok">
                    <CheckCircle2 className="h-4 w-4 shrink-0" />
                    {tr(
                      'New API key issued — copy and save it now (plaintext shown once)',
                      '新 API Key 已签发 — 请立即复制保存（明文仅展示一次）',
                    )}
                  </span>
                  <Button size="sm" variant="ghost" onClick={() => setCreatedKeySecret(null)}>
                    {tr('Dismiss', '关闭提示')}
                  </Button>
                </div>
                <div className="flex items-center gap-2.5">
                  <code className="gs-code-surface flex-1 rounded-lg border border-border-subtle px-3.5 py-2.5 font-mono text-sm text-text-primary break-all select-all">
                    {createdKeySecret.plaintext_key}
                  </code>
                  <CopyInlineButton
                    value={createdKeySecret.plaintext_key}
                    label={tr('Copy Key', '复制密钥')}
                  />
                </div>
                <div className="flex flex-wrap items-center gap-2 text-xs text-text-secondary">
                  <span>{tr('Recommended header usage:', '推荐使用请求头调用：')}</span>
                  <code className="gs-code-surface rounded px-2 py-0.5 font-mono text-xs text-accent">
                    X-API-Key: {createdKeySecret.prefix}…
                  </code>
                </div>
              </div>
            )}

            {/* API Keys Filter Toolbar */}
            <Card className="gs-card-elevated">
              <CardHeader className="flex-wrap gap-3">
                <div className="flex items-center gap-3">
                  <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent-soft text-accent">
                    <KeyRound className="h-4 w-4" />
                  </div>
                  <div>
                    <CardTitle>{tr('Managed API Keys', '受控 API Keys 密钥列表')}</CardTitle>
                    <p className="text-xs text-text-muted mt-1">
                      {tr(
                        'Fine-grained transport policy and least-privilege scopes per key, with instant revocation and rotation.',
                        '按密钥细粒度控制传输方式与最小权限作用域，支持即时吊销与安全策略轮换。',
                      )}
                    </p>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2.5">
                  <div className="w-64">
                    <Input
                      leftIcon={<Search className="h-4 w-4" />}
                      placeholder={tr('Search key name, prefix, or scope...', '搜索密钥名称、前缀或权限...')}
                      value={keySearch}
                      clearable
                      onClear={() => setKeySearch('')}
                      onChange={(e) => setKeySearch(e.target.value)}
                    />
                  </div>
                  <div className="flex items-center gap-1 rounded-lg border border-border-subtle bg-bg-panel p-0.5">
                    {(
                      [
                        { id: 'ALL', label: `${tr('All', '全部')} (${apiKeys.length})` },
                        { id: 'HEADER_ONLY', label: `${tr('Header-Only', '仅请求头')} (${headerOnlyKeyCount})` },
                        { id: 'LEGACY_URL', label: `${tr('Legacy URL', '遗留 URL')} (${legacyUrlKeyCount})` },
                      ] as const
                    ).map((item) => (
                      <Button
                        key={item.id}
                        size="sm"
                        variant={keyPolicyFilter === item.id ? 'primary' : 'ghost'}
                        onClick={() => setKeyPolicyFilter(item.id)}
                      >
                        {item.label}
                      </Button>
                    ))}
                  </div>
                </div>
              </CardHeader>

              <CardContent className="p-5 space-y-3.5">
                {apiKeysQuery.isLoading && apiKeys.length === 0 ? (
                  <div className="py-12 text-center text-sm text-text-muted">
                    {tr('Loading API keys…', '正在加载 API Keys…')}
                  </div>
                ) : filteredApiKeys.length === 0 ? (
                  <div className="flex flex-col items-center justify-center gap-3.5 rounded-xl border border-dashed border-border-default bg-bg-panel/40 px-6 py-12 text-center">
                    <div className="flex h-14 w-14 items-center justify-center rounded-2xl bg-accent-soft text-accent border border-accent/25">
                      <KeyRound className="h-7 w-7" />
                    </div>
                    <div className="space-y-1.5 max-w-md">
                      <p className="text-base font-semibold text-text-primary">
                        {apiKeys.length === 0
                          ? tr('No API keys issued yet', '尚未签发任何 API Key')
                          : tr('No API keys match the current filter', '无匹配筛选条件的 API Key')}
                      </p>
                      <p className="text-sm text-text-muted leading-relaxed">
                        {tr(
                          'Issue least-privilege header-only X-API-Key credentials for QGIS, batch scripts, and tile clients.',
                          '签发默认仅支持 X-API-Key 请求头的最小权限密钥，安全接入 QGIS、批处理脚本与瓦片客户端。',
                        )}
                      </p>
                    </div>
                    {apiKeys.length === 0 && (
                      <Button
                        size="md"
                        variant="primary"
                        leftIcon={<Plus className="h-4 w-4" />}
                        onClick={openCreateKeyModal}
                      >
                        {tr('Issue First API Key', '立即签发首枚 API Key')}
                      </Button>
                    )}
                  </div>
                ) : (
                  filteredApiKeys.map((key) => {
                    const isHeaderOnly = !key.allow_url_param;
                    return (
                      <div
                        key={key.id}
                        className={cn(
                          'rounded-xl border p-4 transition-colors',
                          isHeaderOnly
                            ? 'border-border-subtle bg-bg-panel/45 hover:border-border-default'
                            : 'border-status-warn/40 bg-status-warn-soft/50 hover:border-status-warn/60',
                        )}
                      >
                        <div className="flex flex-wrap items-start justify-between gap-4">
                          {/* Left: Name, Prefix, Policy Badge, Scopes */}
                          <div className="min-w-0 flex-1 space-y-2.5">
                            <div className="flex flex-wrap items-center gap-2.5">
                              <span className="text-sm font-semibold text-text-primary">
                                {key.name}
                              </span>
                              <code className="gs-code-surface rounded-md border border-border-subtle px-2 py-0.5 font-mono text-xs text-accent">
                                {key.prefix}…
                              </code>
                              {isHeaderOnly ? (
                                <Badge variant="success" dot>
                                  {tr('Header-Only (Secure)', '仅请求头 (安全)')}
                                </Badge>
                              ) : (
                                <Badge variant="warning" dot>
                                  {tr('Allow ?authkey= (Legacy)', '允许 ?authkey= (遗留)')}
                                </Badge>
                              )}
                            </div>

                            <div className="flex flex-wrap items-center gap-1.5">
                              {key.scopes.map((scope) => (
                                <Badge key={scope} variant="outline" className="font-mono">
                                  {scope}
                                </Badge>
                              ))}
                            </div>

                            <div className="flex flex-wrap items-center gap-5 text-xs text-text-muted">
                              <span className="inline-flex items-center gap-1.5 tabular-nums">
                                <Clock className="h-3.5 w-3.5 text-text-subtle" />
                                {tr('Expires: ', '过期时间：')}
                                {key.expires_at ? formatTimestamp(key.expires_at) : tr('Never', '永不过期')}
                              </span>
                              <span className="tabular-nums">
                                {tr('Last used: ', '最近使用：')}
                                {formatTimestamp(key.last_used_at)}
                              </span>
                              <span className="tabular-nums">
                                {tr('Issued: ', '签发于：')}
                                {formatTimestamp(key.created_at)}
                              </span>
                            </div>
                          </div>

                          {/* Right: Header-Only Toggle Switch + Revoke */}
                          <div className="flex shrink-0 flex-wrap items-center gap-3 self-center">
                            <div className="flex items-center gap-3 rounded-xl border border-border-subtle bg-bg-surface px-3.5 py-2.5">
                              <div className="text-right">
                                <div className="text-xs font-medium text-text-primary">
                                  {isHeaderOnly
                                    ? tr('Header-Only Guard Active', 'Header-Only 护栏开启')
                                    : tr('Legacy ?authkey= Allowed', '遗留 ?authkey= 已放行')}
                                </div>
                                <div className="text-xs text-text-muted">
                                  {tr('Toggling starts guided key rotation', '切换将引导安全轮换签发')}
                                </div>
                              </div>
                              <Switch
                                aria-label={tr(
                                  `Toggle Header-Only policy for ${key.name}`,
                                  `切换 ${key.name} 的仅请求头策略`,
                                )}
                                checked={isHeaderOnly}
                                onCheckedChange={(checked) => openRotatePolicyModal(key, checked)}
                              />
                            </div>

                            <Button
                              size="sm"
                              variant="destructive"
                              loading={revokeApiKeyMutation.isPending}
                              leftIcon={<Trash2 className="h-3.5 w-3.5" />}
                              onClick={() => revokeApiKeyMutation.mutate(key.id)}
                            >
                              {tr('Revoke', '吊销')}
                            </Button>
                          </div>
                        </div>
                      </div>
                    );
                  })
                )}
              </CardContent>
            </Card>

            {/* Bottom 3-Column Identity & Role Governance Matrix Cards */}
            <div className="grid grid-cols-1 lg:grid-cols-3 gap-5">
              {/* Card 1: Local Accounts (Argon2id) */}
              <Card className="gs-card-elevated flex flex-col">
                <CardHeader>
                  <div className="flex items-center gap-2.5 min-w-0">
                    <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
                      <Users className="h-4 w-4" />
                    </div>
                    <div className="min-w-0">
                      <CardTitle className="truncate">
                        {tr('Local Accounts · Argon2id', '本地账户 · Argon2id')}
                      </CardTitle>
                      <p className="text-xs text-text-muted mt-0.5">
                        {tr('Brute-force lockout protection (AUTH-02 / AUTH-14)', '防暴力破解锁定 (AUTH-02 / AUTH-14)')}
                      </p>
                    </div>
                  </div>
                  <Badge variant="default" className="tabular-nums shrink-0">
                    {enabledUsersCount}/{users.length} {tr('Active', '启用')}
                  </Badge>
                </CardHeader>
                <CardContent className="p-5 flex-1 flex flex-col justify-between gap-4">
                  <div className="space-y-2.5">
                    <div className="flex items-center justify-between rounded-xl border border-border-subtle bg-bg-panel/50 px-3 py-2 text-xs">
                      <span className="text-text-muted">{tr('Password Hash & 2FA', '密码哈希与二步验证')}</span>
                      <div className="flex items-center gap-1.5">
                        <Badge variant="success">Argon2id</Badge>
                        <Badge variant="info">2FA: {totpUsersCount}</Badge>
                      </div>
                    </div>

                    {users.length === 0 ? (
                      <p className="py-4 text-center text-xs text-text-muted">
                        {tr('No local accounts found', '暂无本地账户记录')}
                      </p>
                    ) : (
                      <div className="space-y-2">
                        {users.slice(0, 4).map((u) => (
                          <div
                            key={u.id}
                            className="flex items-center justify-between gap-2 rounded-xl border border-border-subtle/80 bg-bg-panel/35 px-3 py-2 text-sm"
                          >
                            <div className="flex items-center gap-2 min-w-0">
                              <span
                                className={cn(
                                  'h-2 w-2 rounded-full shrink-0',
                                  u.enabled ? 'bg-status-ok' : 'bg-text-subtle',
                                )}
                              />
                              <span className="font-medium text-text-primary truncate">{u.username}</span>
                            </div>
                            <div className="flex items-center gap-1.5 shrink-0">
                              {u.roles.slice(0, 1).map((r) => (
                                <Badge key={r} variant="outline" className="font-mono">
                                  {r}
                                </Badge>
                              ))}
                              {u.roles.length > 1 && (
                                <span className="text-xs text-text-muted">+{u.roles.length - 1}</span>
                              )}
                            </div>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>

                  <div className="flex items-center justify-between gap-2 pt-3 border-t border-border-subtle">
                    <Button size="sm" variant="outline" onClick={() => setActiveTab('users')}>
                      {tr('Manage All Accounts', '管理全部账户')}
                    </Button>
                    <Button
                      size="sm"
                      variant="subtle"
                      leftIcon={<UserPlus className="h-3.5 w-3.5" />}
                      onClick={openCreateUserModal}
                    >
                      {tr('New Account', '新建账户')}
                    </Button>
                  </div>
                </CardContent>
              </Card>

              {/* Card 2: OIDC SSO (PKCE) & Auth Chain */}
              <Card className="gs-card-elevated flex flex-col">
                <CardHeader>
                  <div className="flex items-center gap-2.5 min-w-0">
                    <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-status-sync-soft text-status-sync">
                      <Fingerprint className="h-4 w-4" />
                    </div>
                    <div className="min-w-0">
                      <CardTitle className="truncate">
                        {tr('OIDC SSO (PKCE) & Auth Chain', 'OIDC SSO (PKCE) & 认证链')}
                      </CardTitle>
                      <p className="text-xs text-text-muted mt-0.5">
                        {tr('Priority-ordered JWT / OIDC / Local chain', '按优先级串联校验 JWT / OIDC / Local')}
                      </p>
                    </div>
                  </div>
                  <Badge variant={oidcProvider?.enabled ? 'success' : 'sync'} dot className="shrink-0">
                    {oidcProvider?.enabled
                      ? tr('PKCE Active', 'PKCE 已激活')
                      : `${sortedProviders.filter((p) => p.enabled).length} ${tr('Active', '启用')}`}
                  </Badge>
                </CardHeader>
                <CardContent className="p-5 flex-1 flex flex-col justify-between gap-4">
                  <div className="space-y-2">
                    {sortedProviders.length === 0 ? (
                      <p className="py-4 text-center text-xs text-text-muted">
                        {tr('No auth providers returned by server', '服务端未返回认证提供程序')}
                      </p>
                    ) : (
                      sortedProviders.slice(0, 4).map((p) => (
                        <button
                          key={p.id}
                          type="button"
                          onClick={() => openProviderEditor(p)}
                          className="flex w-full items-center justify-between gap-2 rounded-xl border border-border-subtle/80 bg-bg-panel/35 px-3 py-2 text-left text-sm transition-colors hover:bg-bg-hover cursor-pointer"
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            <Badge variant="outline" className="font-mono">
                              #{p.priority}
                            </Badge>
                            <div className="min-w-0">
                              <div className="font-medium text-text-primary truncate">{p.name}</div>
                              <div className="text-xs text-text-muted">{providerKindLabel(p.kind)}</div>
                            </div>
                          </div>
                          <StatusPill
                            enabled={p.enabled}
                            trueLabel={tr('Enabled', '启用')}
                            falseLabel={tr('Disabled', '停用')}
                          />
                        </button>
                      ))
                    )}
                  </div>

                  <div className="flex items-center justify-between gap-2 pt-3 border-t border-border-subtle">
                    <Button size="sm" variant="outline" onClick={() => setActiveTab('providers')}>
                      {tr('Configure Auth Chain', '配置全部认证链')}
                    </Button>
                    {oidcProvider && (
                      <Button size="sm" variant="subtle" onClick={() => openProviderEditor(oidcProvider)}>
                        {tr('Edit OIDC PKCE', '编辑 OIDC PKCE')}
                      </Button>
                    )}
                  </div>
                </CardContent>
              </Card>

              {/* Card 3: Role Inheritance Matrix */}
              <Card className="gs-card-elevated flex flex-col">
                <CardHeader>
                  <div className="flex items-center gap-2.5 min-w-0">
                    <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-status-info-soft text-status-info">
                      <GitBranch className="h-4 w-4" />
                    </div>
                    <div className="min-w-0">
                      <CardTitle className="truncate">
                        {tr('Role Inheritance Matrix (RBAC)', '角色继承矩阵 (RBAC)')}
                      </CardTitle>
                      <p className="text-xs text-text-muted mt-0.5">
                        {tr('Hierarchical role grants with spatial fences', '层级权限向上继承，配合空间围栏生效')}
                      </p>
                    </div>
                  </div>
                  <Badge variant="info" className="tabular-nums shrink-0">
                    {roles.length} {tr('Roles', '角色')}
                  </Badge>
                </CardHeader>
                <CardContent className="p-5 flex-1 flex flex-col justify-between gap-4">
                  <div className="space-y-2">
                    {roles.length === 0 ? (
                      <div className="rounded-xl border border-border-subtle bg-bg-panel/40 p-3.5 text-xs text-text-muted leading-relaxed">
                        {tr('Default chain: ', '默认继承链：')}
                        <code className="font-mono text-accent">
                          ROLE_WORKSPACE_ADMIN → ROLE_EDITOR → ROLE_USER
                        </code>
                      </div>
                    ) : (
                      roles.slice(0, 4).map((role) => {
                        const chain = buildRoleInheritanceChain(role, roles);
                        return (
                          <div
                            key={role.id}
                            className="rounded-xl border border-border-subtle/80 bg-bg-panel/35 px-3 py-2 space-y-1.5"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <span className="font-mono text-xs font-semibold text-text-primary truncate">
                                {role.name}
                              </span>
                              {role.system_role && <Badge variant="default">{tr('Built-in', '内置')}</Badge>}
                            </div>
                            <div className="flex flex-wrap items-center gap-1.5 text-xs text-text-muted font-mono">
                              {chain.map((node, i) => (
                                <span key={node} className="inline-flex items-center gap-1">
                                  <span
                                    className={cn(
                                      'rounded px-1.5 py-0.5',
                                      i === 0
                                        ? 'bg-accent-soft text-accent'
                                        : 'bg-bg-elevated text-text-secondary',
                                    )}
                                  >
                                    {node}
                                  </span>
                                  {i < chain.length - 1 && (
                                    <ArrowRight className="h-3 w-3 text-text-subtle" />
                                  )}
                                </span>
                              ))}
                            </div>
                          </div>
                        );
                      })
                    )}
                  </div>

                  <div className="flex items-center justify-between gap-2 pt-3 border-t border-border-subtle">
                    <Button size="sm" variant="outline" onClick={() => setActiveTab('roles')}>
                      {tr('Full Role Matrix', '完整角色矩阵')}
                    </Button>
                    <Button
                      size="sm"
                      variant="subtle"
                      leftIcon={<Plus className="h-3.5 w-3.5" />}
                      onClick={openCreateRoleModal}
                    >
                      {tr('New Role', '新建角色')}
                    </Button>
                  </div>
                </CardContent>
              </Card>
            </div>
          </div>
        </TabsContent>

        {/* TAB 2: USERS */}
        <TabsContent value="users" className="flex-1 flex flex-col overflow-hidden p-6">
          <div className="mx-auto flex h-full w-full max-w-7xl flex-col gap-4 overflow-hidden">
            <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
              <div className="flex items-center gap-2.5 text-sm text-text-muted">
                <Badge variant="success">Argon2id</Badge>
                <span>
                  {tr(
                    'Local passwords are stored with Argon2id hashing and protected against brute-force attempts (AUTH-02 / AUTH-14).',
                    '本地账户密码采用高强度 Argon2id 哈希存储，并启用连续失败锁定保护 (AUTH-02 / AUTH-14)。',
                  )}
                </span>
              </div>
              <Button
                size="sm"
                variant="primary"
                leftIcon={<UserPlus className="h-4 w-4" />}
                onClick={openCreateUserModal}
              >
                {tr('New Local Account', '新建本地账户')}
              </Button>
            </div>
            <div className="flex-1 overflow-hidden">
              <DataTable
                data={users}
                columns={userColumns}
                loading={usersQuery.isLoading}
                getRowId={(r) => r.id}
                emptyMessage={tr(
                  'No local accounts yet. Click "New Local Account" to create one.',
                  '暂无本地账户，请点击右上角「新建本地账户」创建。',
                )}
              />
            </div>
          </div>
        </TabsContent>

        {/* TAB 3: AUTH PROVIDERS & OIDC SSO (PKCE) */}
        <TabsContent value="providers" className="flex-1 overflow-auto p-6">
          <div className="mx-auto max-w-7xl space-y-5">
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border-subtle bg-bg-surface px-5 py-3.5 text-sm">
              <div className="flex items-center gap-2.5 text-text-secondary">
                <Fingerprint className="h-4 w-4 text-status-sync shrink-0" />
                <span>
                  {tr('Auth providers run in ascending ', '认证提供程序按 ')}
                  <code className="font-mono text-accent">priority</code>
                  {tr(
                    ' order. Supports Local Argon2id, JWT Bearer, OIDC SSO (PKCE), X-API-Key, and Trusted Proxy Header.',
                    ' 升序执行。支持本地 Argon2id、JWT Bearer、OIDC SSO (PKCE)、X-API-Key 与可信代理头。',
                  )}
                </span>
              </div>
              <Badge variant="sync">
                {sortedProviders.filter((p) => p.enabled).length} / {sortedProviders.length}{' '}
                {tr('Active', '激活')}
              </Badge>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-5">
              {sortedProviders.length === 0 ? (
                <Card className="p-10 text-sm text-text-muted md:col-span-3 text-center">
                  {tr('No auth providers returned by server.', '服务端尚未返回任何认证提供程序。')}
                </Card>
              ) : (
                sortedProviders.map((p) => (
                  <Card key={p.id} className="gs-card-elevated flex flex-col">
                    <CardHeader>
                      <div className="flex items-center gap-2 min-w-0">
                        <Badge variant="outline" className="font-mono">
                          #{p.priority}
                        </Badge>
                        <CardTitle className="truncate">{p.name}</CardTitle>
                      </div>
                      <StatusPill
                        enabled={p.enabled}
                        trueLabel={tr('Enabled', '启用')}
                        falseLabel={tr('Disabled', '停用')}
                      />
                    </CardHeader>
                    <CardContent className="p-5 flex-1 flex flex-col justify-between gap-4 text-sm">
                      <div className="space-y-3">
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex items-center gap-1.5 flex-wrap">
                            <Badge variant={p.kind === 'OIDC' ? 'sync' : 'secondary'}>
                              {providerKindLabel(p.kind)}
                            </Badge>
                            {p.kind === 'OIDC' && <Badge variant="info">PKCE S256</Badge>}
                          </div>
                          <Button size="sm" variant="outline" onClick={() => openProviderEditor(p)}>
                            {tr('Configure', '配置参数')}
                          </Button>
                        </div>
                        <pre className="gs-code-surface max-h-32 overflow-auto rounded-xl border border-border-subtle p-3 font-mono text-xs leading-relaxed text-text-secondary">
                          {JSON.stringify(p.config ?? {}, null, 2)}
                        </pre>
                      </div>
                    </CardContent>
                  </Card>
                ))
              )}
            </div>
          </div>
        </TabsContent>

        {/* TAB 4: ROLES & INHERITANCE MATRIX */}
        <TabsContent value="roles" className="flex-1 flex flex-col overflow-hidden p-6">
          <div className="mx-auto flex h-full w-full max-w-7xl flex-col gap-5 overflow-hidden">
            <div className="flex flex-wrap items-center justify-between gap-3 shrink-0">
              <span className="text-sm text-text-muted">
                {tr('Roles support parent inheritance chains (e.g. ', '角色支持父级继承链（例如 ')}
                <code className="font-mono text-accent">
                  ROLE_WORKSPACE_ADMIN → ROLE_EDITOR → ROLE_USER
                </code>
                {tr(') for least-privilege layered authorization.', '），便于最小权限分层授权。')}
              </span>
              <Button
                size="sm"
                variant="primary"
                leftIcon={<Plus className="h-4 w-4" />}
                onClick={openCreateRoleModal}
              >
                {tr('New Role', '新建角色')}
              </Button>
            </div>

            {roles.length > 0 && (
              <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-4 shrink-0">
                {roles.slice(0, 8).map((role) => {
                  const chain = buildRoleInheritanceChain(role, roles);
                  return (
                    <Card key={role.id} className="p-4 space-y-2">
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-mono text-sm font-semibold text-text-primary truncate">
                          {role.name}
                        </span>
                        {role.system_role && <Badge variant="default">{tr('System', '系统')}</Badge>}
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5 font-mono text-xs text-text-muted">
                        {chain.map((step, idx) => (
                          <span key={step} className="inline-flex items-center gap-1">
                            <span
                              className={cn(
                                'rounded px-1.5 py-0.5',
                                idx === 0
                                  ? 'bg-accent-soft text-accent font-medium'
                                  : 'bg-bg-panel text-text-secondary',
                              )}
                            >
                              {step}
                            </span>
                            {idx < chain.length - 1 && (
                              <ArrowRight className="h-3 w-3 text-text-subtle" />
                            )}
                          </span>
                        ))}
                      </div>
                      {role.description && (
                        <p className="text-xs text-text-muted line-clamp-1">{role.description}</p>
                      )}
                    </Card>
                  );
                })}
              </div>
            )}

            <div className="flex-1 overflow-hidden">
              <DataTable
                data={roles}
                columns={roleColumns}
                loading={rolesQuery.isLoading}
                getRowId={(r) => r.id}
                emptyMessage={tr(
                  'No roles found. Click "New Role" to create one.',
                  '暂无角色记录，请点击右上角「新建角色」创建。',
                )}
              />
            </div>
          </div>
        </TabsContent>

        {/* TAB 5: GROUPS */}
        <TabsContent value="groups" className="flex-1 flex flex-col overflow-hidden p-6">
          <div className="mx-auto flex h-full w-full max-w-7xl flex-col gap-4 overflow-hidden">
            <span className="text-sm text-text-muted shrink-0">
              {tr(
                'Groups bind multiple users to shared role sets and support automatic mapping from external LDAP / OIDC Claims.',
                '用户组将多个用户批量绑定至共享角色集合，并支持与外部 LDAP / OIDC Claims 组自动映射。',
              )}
            </span>
            <div className="flex-1 overflow-hidden">
              <DataTable
                data={groups}
                columns={groupColumns}
                loading={groupsQuery.isLoading}
                getRowId={(r) => r.id}
                emptyMessage={tr('No group mappings configured yet.', '尚未配置用户组映射。')}
              />
            </div>
          </div>
        </TabsContent>
      </Tabs>

      {/* User Modal */}
      <Dialog open={userModalOpen} onOpenChange={setUserModalOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>
              {editingUser
                ? tr(`Edit Account: ${editingUser.username}`, `编辑账户：${editingUser.username}`)
                : tr('New Local Account (Argon2id)', '新建本地账户 (Argon2id)')}
            </DialogTitle>
            <DialogDescription>
              {tr(
                'Configure account status, strong password, and RBAC role assignments.',
                '配置账户启用状态、高强度密码与 RBAC 角色归属。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-4">
            <div>
              <FieldLabel required>{tr('Username', '用户名')}</FieldLabel>
              <Input
                disabled={Boolean(editingUser)}
                value={uUsername}
                onChange={(e) => setUUsername(e.target.value)}
                placeholder={tr('e.g. gis_analyst', '例如 gis_analyst')}
              />
            </div>
            <div>
              <FieldLabel
                required={!editingUser}
                hint={
                  editingUser
                    ? tr('Leave blank to keep current password', '留空则保持原密码不变')
                    : tr('Hashed with Argon2id on server', '服务端使用 Argon2id 安全哈希')
                }
              >
                {tr('Password', '登录密码')}
              </FieldLabel>
              <div className="flex items-center gap-2">
                <Input
                  type="text"
                  className="font-mono"
                  value={uPassword}
                  onChange={(e) => setUPassword(e.target.value)}
                />
                <Button size="md" variant="outline" onClick={() => setUPassword(generateStrongPassword())}>
                  {tr('Generate', '随机生成')}
                </Button>
              </div>
            </div>
            <div>
              <FieldLabel>{tr('Assigned Roles', '分配角色')}</FieldLabel>
              <div className="flex flex-wrap gap-2 rounded-xl border border-border-subtle bg-bg-panel/50 p-3">
                {availableRoleNames.map((role) => {
                  const active = uRoles.includes(role);
                  return (
                    <button
                      key={role}
                      type="button"
                      onClick={() =>
                        setURoles(active ? uRoles.filter((r) => r !== role) : [...uRoles, role])
                      }
                      className={cn(
                        'rounded-full border px-3 py-1 font-mono text-xs cursor-pointer transition-colors',
                        active
                          ? 'border-accent bg-accent-soft text-accent font-semibold'
                          : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                      )}
                    >
                      {role}
                    </button>
                  );
                })}
              </div>
            </div>
            <div className="rounded-xl border border-border-subtle bg-bg-panel/45 p-3.5">
              <Switch
                checked={uEnabled}
                onCheckedChange={setUEnabled}
                label={tr('Enable this local account', '启用该本地账户')}
              />
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setUserModalOpen(false)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={saveUserMutation.isPending}
              disabled={!uUsername.trim() || (!editingUser && !uPassword)}
              onClick={() => saveUserMutation.mutate()}
            >
              {editingUser ? tr('Save Changes', '保存修改') : tr('Create Account', '创建账户')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Role Modal */}
      <Dialog open={roleModalOpen} onOpenChange={setRoleModalOpen}>
        <DialogContent size="sm">
          <DialogHeader>
            <DialogTitle>{tr('New Role', '新建角色')}</DialogTitle>
            <DialogDescription>
              {tr(
                'Create a custom RBAC role with optional parent inheritance.',
                '创建自定义 RBAC 角色并可选继承自现有父角色。',
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-4">
            <div>
              <FieldLabel required>{tr('Role Name', '角色名称')}</FieldLabel>
              <Input
                className="font-mono"
                placeholder="ROLE_REGIONAL_VIEWER"
                value={rName}
                onChange={(e) => setRName(e.target.value)}
              />
            </div>
            <div>
              <FieldLabel>{tr('Parent Role (Optional)', '父角色（可选继承）')}</FieldLabel>
              <Select
                value={rParent}
                onValueChange={setRParent}
                options={[
                  { value: '__none__', label: tr('None (Root role)', '无（独立根角色）') },
                  ...availableRoleNames.map((rn) => ({ value: rn, label: rn })),
                ]}
              />
            </div>
            <div>
              <FieldLabel>{tr('Description', '职责描述')}</FieldLabel>
              <Input
                value={rDesc}
                onChange={(e) => setRDesc(e.target.value)}
                placeholder={tr('e.g. Regional read-only inspector', '例如 区域只读巡检员')}
              />
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setRoleModalOpen(false)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={createRoleMutation.isPending}
              disabled={!rName.trim()}
              onClick={() => createRoleMutation.mutate()}
            >
              {tr('Create Role', '创建角色')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Issue / Rotate API Key Modal (with per-key B3 Header-Only / ?authkey= toggle) */}
      <Dialog
        open={keyModalOpen}
        onOpenChange={(open) => {
          setKeyModalOpen(open);
          if (!open) {
            setRotatingFromKey(null);
            setRevokeOldOnRotate(false);
          }
        }}
      >
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>
              {rotatingFromKey
                ? tr(`Rotate API Key Policy: ${rotatingFromKey.name}`, `安全轮换 API Key 策略：${rotatingFromKey.name}`)
                : tr('Issue Managed API Key', '签发受控 API Key')}
            </DialogTitle>
            <DialogDescription>
              {tr('Enforces the B3 header-only policy by default via the ', '默认启用 B3 仅请求头安全策略，通过 ')}
              <code className="font-mono text-accent">X-API-Key</code>
              {tr(' request header.', ' 请求头鉴权。')}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-4">
            {rotatingFromKey && (
              <div className="rounded-xl border border-accent/35 bg-accent-soft p-3.5 text-xs text-text-secondary space-y-2.5">
                <div className="flex items-center gap-1.5 font-semibold text-accent">
                  <RefreshCw className="h-3.5 w-3.5 shrink-0" />
                  {tr(
                    `Pre-filled scopes from key (${rotatingFromKey.prefix}…) with updated transport policy`,
                    `已预填原密钥（前缀 ${rotatingFromKey.prefix}…）的权限作用域并切换传输策略`,
                  )}
                </div>
                <p className="leading-relaxed">
                  {tr(
                    'Per zero-trust immutable audit rules, issued key policies cannot be edited in place. Issue a new key and revoke the old one once replaced.',
                    '基于零信任不可变审计原则，已签发密钥不可就地修改鉴权策略；请签发新密钥并在确认替换后吊销旧密钥。',
                  )}
                </p>
                <Switch
                  checked={revokeOldOnRotate}
                  onCheckedChange={setRevokeOldOnRotate}
                  label={tr(
                    'Automatically revoke old key after issuing new key',
                    '新密钥签发成功后立即自动吊销原密钥',
                  )}
                />
              </div>
            )}

            <div>
              <FieldLabel required>{tr('Key Name / Caller ID', '密钥名称 / 调用方标识')}</FieldLabel>
              <Input
                placeholder={tr('e.g. QGIS Field Tablet', '例如 QGIS 野外作业平板')}
                value={kName}
                onChange={(e) => setKName(e.target.value)}
              />
            </div>

            <div>
              <FieldLabel required>{tr('Least-Privilege Scopes', '最小权限作用域 (Scopes)')}</FieldLabel>
              <div className="flex flex-wrap gap-2 rounded-xl border border-border-subtle bg-bg-panel/50 p-3">
                {ALL_API_KEY_SCOPES.map((scope) => {
                  const active = kScopes.includes(scope);
                  return (
                    <button
                      key={scope}
                      type="button"
                      onClick={() =>
                        setKScopes(active ? kScopes.filter((s) => s !== scope) : [...kScopes, scope])
                      }
                      className={cn(
                        'rounded-full border px-3 py-1 font-mono text-xs cursor-pointer transition-colors',
                        active
                          ? 'border-accent bg-accent-soft text-accent font-semibold'
                          : 'border-border-default bg-bg-surface text-text-secondary hover:bg-bg-hover',
                      )}
                    >
                      {scope}
                    </button>
                  );
                })}
              </div>
            </div>

            <div>
              <FieldLabel hint={tr('Optional; leave blank for no expiry', '可选，留空表示不过期')}>
                {tr('Expiration Date', '过期日期')}
              </FieldLabel>
              <Input
                type="date"
                value={kExpiresAt}
                onChange={(e) => setKExpiresAt(e.target.value)}
              />
            </div>

            <div
              className={cn(
                'rounded-xl border p-4 space-y-3 transition-colors',
                kAllowUrlParam
                  ? 'border-status-warn/50 bg-status-warn-soft'
                  : 'border-status-ok/35 bg-status-ok-soft',
              )}
            >
              <div className="flex items-center justify-between gap-2">
                <Badge variant={kAllowUrlParam ? 'warning' : 'success'} dot>
                  {kAllowUrlParam
                    ? tr('Allow ?authkey= (Legacy)', '允许 ?authkey= (遗留)')
                    : tr('Header-Only (Secure)', '仅请求头 (安全)')}
                </Badge>
                <span className="font-mono text-xs text-text-muted">AUTH-07 / B3</span>
              </div>
              <Switch
                checked={!kAllowUrlParam}
                onCheckedChange={(disabled) => setKAllowUrlParam(!disabled)}
                label={tr(
                  'Disable URL ?authkey= query parameter (Strongly Recommended)',
                  '强制禁用 URL ?authkey= 查询参数（强烈推荐）',
                )}
                description={tr(
                  'Only accepts X-API-Key headers; any request containing ?authkey= is immediately rejected.',
                  '开启后仅接受 X-API-Key 请求头，任何携带 ?authkey= 的请求将被立即拒绝。',
                )}
              />
              {kAllowUrlParam && (
                <div className="flex items-start gap-2 rounded-lg border border-status-warn/40 bg-bg-surface/80 p-3 text-xs text-status-warn leading-relaxed">
                  <ShieldAlert className="h-4 w-4 shrink-0 mt-0.5" />
                  <span>
                    {tr(
                      'Security warning: transmitting keys via URL parameters can expose credentials in gateway access logs, browser history, or third-party Referer headers.',
                      '安全风险警示：允许 URL 参数传输密钥可能导致凭据残留在网关访问日志、浏览器历史记录或第三方 Referer 头中。',
                    )}
                  </span>
                </div>
              )}
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setKeyModalOpen(false)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant={kAllowUrlParam ? 'warning' : 'primary'}
              loading={createApiKeyMutation.isPending}
              disabled={!kName.trim() || kScopes.length === 0}
              onClick={() => createApiKeyMutation.mutate()}
            >
              {rotatingFromKey ? tr('Confirm Rotation & Issue', '确认轮换并签发') : tr('Issue API Key', '签发 API Key')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Edit Auth Provider Modal */}
      <Dialog open={Boolean(selectedProvider)} onOpenChange={(o) => !o && setSelectedProvider(null)}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>
              {tr(
                `Configure Auth Provider: ${selectedProvider?.name ?? ''}`,
                `配置认证提供程序：${selectedProvider?.name ?? ''}`,
              )}
            </DialogTitle>
            <DialogDescription>
              {tr(
                `Type: ${selectedProvider ? providerKindLabel(selectedProvider.kind) : '—'}. Lower priority values run earlier in the auth chain.`,
                `类型：${selectedProvider ? providerKindLabel(selectedProvider.kind) : '—'}。优先级数值越小，越先在认证链中执行。`,
              )}
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-4">
            <div className="grid grid-cols-2 gap-4">
              <div>
                <FieldLabel>{tr('Auth Chain Priority', '认证链优先级 (Priority)')}</FieldLabel>
                <Input
                  type="number"
                  value={providerPriority}
                  onChange={(e) => setProviderPriority(Number(e.target.value))}
                />
              </div>
              <div className="flex items-end pb-1">
                <Switch
                  checked={providerEnabled}
                  onCheckedChange={setProviderEnabled}
                  label={tr('Enable this auth provider', '启用此认证提供程序')}
                />
              </div>
            </div>
            <div>
              <FieldLabel>{tr('Provider Config (JSON)', '提供程序配置 (JSON)')}</FieldLabel>
              <MonacoCodeEditor
                language="json"
                height={220}
                value={providerConfigJson}
                onChange={setProviderConfigJson}
              />
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setSelectedProvider(null)}>
              {tr('Cancel', '取消')}
            </Button>
            <Button
              variant="primary"
              loading={saveProviderMutation.isPending}
              leftIcon={<Save className="h-4 w-4" />}
              onClick={() => saveProviderMutation.mutate()}
            >
              {tr('Save Config', '保存配置')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
