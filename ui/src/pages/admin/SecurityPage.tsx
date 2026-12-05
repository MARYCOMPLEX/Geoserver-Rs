import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  CheckCircle2,
  Edit3,
  KeyRound,
  Lock,
  Plus,
  Save,
  Shield,
  ShieldAlert,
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
  return Array.from(buf, (b) => alphabet[b % alphabet.length]).join('');
}

export function SecurityPage() {
  const queryClient = useQueryClient();
  const activeInstanceId = useInstanceStore((s) => s.activeInstanceId);

  const [activeTab, setActiveTab] = useState('users');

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

  const invalidateAll = () => {
    void queryClient.invalidateQueries({ queryKey: ['instance', activeInstanceId, 'security'] });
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
      toast.success(editingUser ? 'User updated' : 'User created', u.username);
      invalidateAll();
      setUserModalOpen(false);
    },
  });

  const deleteUserMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.deleteUser(id),
    onSuccess: () => {
      toast.success('User deleted');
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
      toast.success('Role created', r.name);
      invalidateAll();
      setRoleModalOpen(false);
    },
  });

  const deleteRoleMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.deleteRole(id),
    onSuccess: () => {
      toast.success('Role deleted');
      invalidateAll();
    },
  });

  const createApiKeyMutation = useMutation({
    mutationFn: () =>
      apiClient.security.createApiKey({
        name: kName.trim(),
        scopes: kScopes,
        allow_url_param: kAllowUrlParam,
        expires_at: kExpiresAt.trim() ? new Date(kExpiresAt).toISOString() : null,
      }),
    onSuccess: (key) => {
      toast.success('API Key issued', key.name);
      invalidateAll();
      setKeyModalOpen(false);
      setCreatedKeySecret(key);
    },
  });

  const revokeApiKeyMutation = useMutation({
    mutationFn: (id: string) => apiClient.security.revokeApiKey(id),
    onSuccess: () => {
      toast.success('API Key revoked');
      invalidateAll();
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
      toast.success('Auth provider updated', p.name);
      invalidateAll();
      setSelectedProvider(null);
    },
    onError: (err) => {
      if (err instanceof SyntaxError) {
        toast.error('Invalid JSON configuration', err.message);
      }
    },
  });

  /* Columns */
  const userColumns = useMemo<ColumnDef<UserInfo, unknown>[]>(
    () => [
      {
        accessorKey: 'username',
        header: 'Username',
        cell: ({ row }) => (
          <div className="flex items-center gap-2 font-medium text-text-primary">
            <span>{row.original.username}</span>
            {row.original.totp_enabled && (
              <Badge variant="info" className="text-[9px]">
                2FA
              </Badge>
            )}
          </div>
        ),
      },
      {
        accessorKey: 'enabled',
        header: 'Status',
        cell: ({ row }) => <StatusPill enabled={row.original.enabled} />,
      },
      {
        accessorKey: 'roles',
        header: 'Roles',
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.roles.map((r) => (
              <Badge key={r} variant={r === 'ROLE_ADMIN' ? 'default' : 'outline'}>
                {r}
              </Badge>
            ))}
          </div>
        ),
      },
      {
        accessorKey: 'last_login_at',
        header: 'Last Login',
        cell: ({ row }) => (
          <span className="text-[11px] text-text-muted">{formatTimestamp(row.original.last_login_at)}</span>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex items-center gap-1">
            <Button
              size="xs"
              variant="ghost"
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
              className="text-status-err"
              onClick={() => deleteUserMutation.mutate(row.original.id)}
            >
              <Trash2 className="h-3 w-3" />
            </Button>
          </div>
        ),
      },
    ],
    [deleteUserMutation],
  );

  const roleColumns = useMemo<ColumnDef<RoleInfo, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: 'Role Name',
        cell: ({ row }) => (
          <div className="flex items-center gap-2 font-mono font-medium text-text-primary">
            <span>{row.original.name}</span>
            {row.original.system_role && <Badge variant="default">System</Badge>}
          </div>
        ),
      },
      {
        accessorKey: 'parent_role',
        header: 'Inherits From',
        cell: ({ row }) =>
          row.original.parent_role ? (
            <Badge variant="outline" className="font-mono">
              {row.original.parent_role}
            </Badge>
          ) : (
            <span className="text-text-muted">—</span>
          ),
      },
      {
        accessorKey: 'description',
        header: 'Description',
        cell: ({ row }) => (
          <span className="text-text-secondary">{row.original.description || '—'}</span>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        enableSorting: false,
        cell: ({ row }) => (
          <Button
            size="xs"
            variant="ghost"
            disabled={row.original.system_role}
            className="text-status-err"
            onClick={() => deleteRoleMutation.mutate(row.original.id)}
          >
            <Trash2 className="h-3 w-3" />
          </Button>
        ),
      },
    ],
    [deleteRoleMutation],
  );

  const groupColumns = useMemo<ColumnDef<GroupInfo, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: 'Group Name',
        cell: ({ row }) => <span className="font-medium text-text-primary">{row.original.name}</span>,
      },
      {
        accessorKey: 'roles',
        header: 'Assigned Roles',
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
        header: 'Members',
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.members.length === 0 ? (
              <span className="text-text-muted">No members</span>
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
    [],
  );

  const apiKeyColumns = useMemo<ColumnDef<ApiKeyInfo, unknown>[]>(
    () => [
      {
        accessorKey: 'name',
        header: 'Key Name',
        cell: ({ row }) => <span className="font-medium text-text-primary">{row.original.name}</span>,
      },
      {
        accessorKey: 'prefix',
        header: 'Prefix',
        cell: ({ row }) => <code className="font-mono text-xs text-accent">{row.original.prefix}…</code>,
      },
      {
        accessorKey: 'scopes',
        header: 'Scopes',
        enableSorting: false,
        cell: ({ row }) => (
          <div className="flex flex-wrap gap-1">
            {row.original.scopes.map((s) => (
              <Badge key={s} variant="outline" className="font-mono text-[10px]">
                {s}
              </Badge>
            ))}
          </div>
        ),
      },
      {
        accessorKey: 'allow_url_param',
        header: 'URL AuthKey',
        cell: ({ row }) =>
          row.original.allow_url_param ? (
            <Badge variant="warning">URL ?authkey Allowed</Badge>
          ) : (
            <Badge variant="success">Header-Only (X-API-Key)</Badge>
          ),
      },
      {
        accessorKey: 'expires_at',
        header: 'Expires',
        cell: ({ row }) => (
          <span className="text-[11px] text-text-muted">
            {row.original.expires_at ? formatTimestamp(row.original.expires_at) : 'Never'}
          </span>
        ),
      },
      {
        accessorKey: 'last_used_at',
        header: 'Last Used',
        cell: ({ row }) => (
          <span className="text-[11px] text-text-muted">{formatTimestamp(row.original.last_used_at)}</span>
        ),
      },
      {
        id: 'actions',
        header: 'Actions',
        enableSorting: false,
        cell: ({ row }) => (
          <Button
            size="xs"
            variant="destructive"
            onClick={() => revokeApiKeyMutation.mutate(row.original.id)}
          >
            Revoke
          </Button>
        ),
      },
    ],
    [revokeApiKeyMutation],
  );

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <AdminPageHeader
        title="Security, Identity & API Keys"
        subtitle="Manage Argon2id local users, hierarchical roles, groups, header-first API keys (with per-key URL authkey disable), and authentication providers."
        icon={<Shield className="h-4 w-4" />}
        actions={<RefreshButton onClick={invalidateAll} />}
      />

      <Tabs
        value={activeTab}
        onValueChange={setActiveTab}
        className="flex flex-1 flex-col overflow-hidden"
      >
        <TabsList className="shrink-0">
          <TabsTrigger value="users">
            <Users className="h-3.5 w-3.5" />
            Users ({users.length})
          </TabsTrigger>
          <TabsTrigger value="roles">
            <Shield className="h-3.5 w-3.5" />
            Roles ({roles.length})
          </TabsTrigger>
          <TabsTrigger value="groups">
            <UsersRound className="h-3.5 w-3.5" />
            Groups ({groups.length})
          </TabsTrigger>
          <TabsTrigger value="api-keys">
            <KeyRound className="h-3.5 w-3.5" />
            API Keys ({apiKeys.length})
          </TabsTrigger>
          <TabsTrigger value="providers">
            <Lock className="h-3.5 w-3.5" />
            Auth Providers ({providers.length})
          </TabsTrigger>
        </TabsList>

        {/* USERS */}
        <TabsContent value="users" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex items-center justify-between">
            <span className="text-xs text-text-muted">
              Local credentials use Argon2id hashing and brute-force lockout protection (AUTH-02 / AUTH-14).
            </span>
            <Button
              size="sm"
              variant="primary"
              leftIcon={<UserPlus className="h-3.5 w-3.5" />}
              onClick={() => {
                setEditingUser(null);
                setUUsername('');
                setUPassword(generateStrongPassword());
                setURoles(['ROLE_USER']);
                setUEnabled(true);
                setUserModalOpen(true);
              }}
            >
              Create User
            </Button>
          </div>
          <div className="flex-1 overflow-hidden">
            <DataTable
              data={users}
              columns={userColumns}
              loading={usersQuery.isLoading}
              getRowId={(r) => r.id}
              emptyMessage="No users returned."
            />
          </div>
        </TabsContent>

        {/* ROLES */}
        <TabsContent value="roles" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex items-center justify-between">
            <span className="text-xs text-text-muted">
              Roles support parent inheritance (e.g. ROLE_WORKSPACE_ADMIN → ROLE_EDITOR → ROLE_USER).
            </span>
            <Button
              size="sm"
              variant="primary"
              leftIcon={<Plus className="h-3.5 w-3.5" />}
              onClick={() => {
                setRName('');
                setRParent('__none__');
                setRDesc('');
                setRoleModalOpen(true);
              }}
            >
              Create Role
            </Button>
          </div>
          <div className="flex-1 overflow-hidden">
            <DataTable
              data={roles}
              columns={roleColumns}
              loading={rolesQuery.isLoading}
              getRowId={(r) => r.id}
              emptyMessage="No roles returned."
            />
          </div>
        </TabsContent>

        {/* GROUPS */}
        <TabsContent value="groups" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <span className="text-xs text-text-muted">
            User groups bind sets of users to shared role grants (including LDAP/OIDC external group mappings).
          </span>
          <div className="flex-1 overflow-hidden">
            <DataTable
              data={groups}
              columns={groupColumns}
              loading={groupsQuery.isLoading}
              getRowId={(r) => r.id}
              emptyMessage="No groups configured."
            />
          </div>
        </TabsContent>

        {/* API KEYS */}
        <TabsContent value="api-keys" className="flex-1 flex flex-col overflow-hidden p-4 gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-xs text-text-muted">
              Issue scoped <code className="font-mono">X-API-Key</code> credentials. Disable URL <code className="font-mono">?authkey=</code> per key to prevent credential leaks in proxy logs (AUTH-07).
            </span>
            <Button
              size="sm"
              variant="primary"
              leftIcon={<KeyRound className="h-3.5 w-3.5" />}
              onClick={() => {
                setKName('');
                setKScopes(['ogc:read', 'tiles:read']);
                setKAllowUrlParam(false);
                setKExpiresAt('');
                setKeyModalOpen(true);
              }}
            >
              Issue API Key
            </Button>
          </div>

          {createdKeySecret?.plaintext_key && (
            <div className="rounded-md border border-status-ok/40 bg-status-ok/10 p-3 text-xs space-y-1.5">
              <div className="flex items-center justify-between">
                <span className="flex items-center gap-1.5 font-semibold text-status-ok">
                  <CheckCircle2 className="h-4 w-4" />
                  New API Key Created — Copy Now (Shown Once Only)
                </span>
                <Button size="xs" variant="ghost" onClick={() => setCreatedKeySecret(null)}>
                  Dismiss
                </Button>
              </div>
              <div className="flex items-center gap-2">
                <code className="flex-1 rounded bg-bg-input px-2.5 py-1.5 font-mono text-xs text-text-primary break-all">
                  {createdKeySecret.plaintext_key}
                </code>
                <CopyInlineButton value={createdKeySecret.plaintext_key} label="Copy Key" />
              </div>
            </div>
          )}

          <div className="flex-1 overflow-hidden">
            <DataTable
              data={apiKeys}
              columns={apiKeyColumns}
              loading={apiKeysQuery.isLoading}
              getRowId={(r) => r.id}
              emptyMessage="No API keys issued yet."
            />
          </div>
        </TabsContent>

        {/* AUTH PROVIDERS */}
        <TabsContent value="providers" className="flex-1 overflow-auto p-4">
          <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-3">
            {providers.length === 0 ? (
              <Card className="p-6 text-xs text-text-muted md:col-span-3 text-center">
                No authentication providers returned by server.
              </Card>
            ) : (
              [...providers]
                .sort((a, b) => a.priority - b.priority)
                .map((p) => (
                  <Card key={p.id}>
                    <CardHeader className="py-2.5">
                      <div className="flex items-center gap-2 min-w-0">
                        <Badge variant="outline" className="font-mono text-[10px]">
                          #{p.priority}
                        </Badge>
                        <CardTitle className="truncate">{p.name}</CardTitle>
                      </div>
                      <StatusPill enabled={p.enabled} />
                    </CardHeader>
                    <CardContent className="p-3 space-y-2.5 text-xs">
                      <div className="flex items-center justify-between">
                        <Badge variant="secondary">{p.kind}</Badge>
                        <Button
                          size="xs"
                          variant="outline"
                          onClick={() => {
                            setSelectedProvider(p);
                            setProviderEnabled(p.enabled);
                            setProviderPriority(p.priority);
                            setProviderConfigJson(JSON.stringify(p.config ?? {}, null, 2));
                          }}
                        >
                          Configure
                        </Button>
                      </div>
                      <pre className="max-h-24 overflow-auto rounded bg-bg-input p-2 font-mono text-[10px] text-text-muted">
                        {JSON.stringify(p.config ?? {}, null, 2)}
                      </pre>
                    </CardContent>
                  </Card>
                ))
            )}
          </div>
        </TabsContent>
      </Tabs>

      {/* User Modal */}
      <Dialog open={userModalOpen} onOpenChange={setUserModalOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>{editingUser ? `Edit User: ${editingUser.username}` : 'Create Local User'}</DialogTitle>
            <DialogDescription>Assign role memberships and account status.</DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div>
              <FieldLabel required>Username</FieldLabel>
              <Input
                disabled={Boolean(editingUser)}
                value={uUsername}
                onChange={(e) => setUUsername(e.target.value)}
                placeholder="e.g. gis_analyst"
              />
            </div>
            <div>
              <FieldLabel required={!editingUser} hint={editingUser ? 'Leave blank to keep existing password' : 'Argon2id hashed'}>
                Password
              </FieldLabel>
              <div className="flex items-center gap-1.5">
                <Input
                  type="text"
                  className="font-mono"
                  value={uPassword}
                  onChange={(e) => setUPassword(e.target.value)}
                />
                <Button size="sm" variant="outline" onClick={() => setUPassword(generateStrongPassword())}>
                  Generate
                </Button>
              </div>
            </div>
            <div>
              <FieldLabel>Roles</FieldLabel>
              <div className="flex flex-wrap gap-1.5 rounded border border-border-subtle bg-bg-panel/40 p-2.5">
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
                        'rounded-full border px-2.5 py-0.5 font-mono text-[11px] cursor-pointer transition-colors',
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
            <Switch checked={uEnabled} onCheckedChange={setUEnabled} label="Account Enabled" />
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setUserModalOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={saveUserMutation.isPending}
              disabled={!uUsername.trim() || (!editingUser && !uPassword)}
              onClick={() => saveUserMutation.mutate()}
            >
              {editingUser ? 'Save User' : 'Create User'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Role Modal */}
      <Dialog open={roleModalOpen} onOpenChange={setRoleModalOpen}>
        <DialogContent size="sm">
          <DialogHeader>
            <DialogTitle>Create Role</DialogTitle>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div>
              <FieldLabel required>Role Name</FieldLabel>
              <Input
                className="font-mono"
                placeholder="ROLE_REGIONAL_VIEWER"
                value={rName}
                onChange={(e) => setRName(e.target.value)}
              />
            </div>
            <div>
              <FieldLabel>Parent Role (Optional Inheritance)</FieldLabel>
              <Select
                value={rParent}
                onValueChange={setRParent}
                options={[
                  { value: '__none__', label: 'None (Root Role)' },
                  ...availableRoleNames.map((rn) => ({ value: rn, label: rn })),
                ]}
              />
            </div>
            <div>
              <FieldLabel>Description</FieldLabel>
              <Input value={rDesc} onChange={(e) => setRDesc(e.target.value)} />
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setRoleModalOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={createRoleMutation.isPending}
              disabled={!rName.trim()}
              onClick={() => createRoleMutation.mutate()}
            >
              Create Role
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Issue API Key Modal (with per-key disable URL authkey toggle) */}
      <Dialog open={keyModalOpen} onOpenChange={setKeyModalOpen}>
        <DialogContent size="md">
          <DialogHeader>
            <DialogTitle>Issue Scoped API Key</DialogTitle>
            <DialogDescription>
              API keys authenticate via <code className="font-mono">X-API-Key</code> header by default.
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div>
              <FieldLabel required>Key Name / Consumer</FieldLabel>
              <Input
                placeholder="e.g. QGIS Field Team Tablet"
                value={kName}
                onChange={(e) => setKName(e.target.value)}
              />
            </div>
            <div>
              <FieldLabel>Scopes</FieldLabel>
              <div className="flex flex-wrap gap-1.5 rounded border border-border-subtle bg-bg-panel/40 p-2.5">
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
                        'rounded-full border px-2.5 py-0.5 font-mono text-[11px] cursor-pointer transition-colors',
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
              <FieldLabel hint="Optional ISO date">Expiration Date</FieldLabel>
              <Input
                type="date"
                value={kExpiresAt}
                onChange={(e) => setKExpiresAt(e.target.value)}
              />
            </div>
            <div className="rounded-md border border-border-subtle bg-bg-panel/50 p-3 space-y-2">
              <Switch
                checked={!kAllowUrlParam}
                onCheckedChange={(disabled) => setKAllowUrlParam(!disabled)}
                label="Disable URL ?authkey= Parameter (Recommended)"
                description="When enabled, this key is strictly rejected if supplied in query strings; only X-API-Key header is accepted (AUTH-07 / B3)."
              />
              {kAllowUrlParam && (
                <div className="flex items-start gap-1.5 text-[11px] text-status-warn">
                  <ShieldAlert className="h-3.5 w-3.5 shrink-0 mt-0.5" />
                  <span>
                    Warning: Allowing URL query parameters may expose the API key in web server logs, browser history, or Referer headers.
                  </span>
                </div>
              )}
            </div>
          </DialogBody>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setKeyModalOpen(false)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={createApiKeyMutation.isPending}
              disabled={!kName.trim() || kScopes.length === 0}
              onClick={() => createApiKeyMutation.mutate()}
            >
              Issue API Key
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Edit Auth Provider Modal */}
      <Dialog open={Boolean(selectedProvider)} onOpenChange={(o) => !o && setSelectedProvider(null)}>
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>Configure Auth Provider: {selectedProvider?.name}</DialogTitle>
            <DialogDescription>
              Type: {selectedProvider?.kind}. Lower priority numbers execute earlier in the authentication chain.
            </DialogDescription>
          </DialogHeader>
          <DialogBody className="space-y-3">
            <div className="grid grid-cols-2 gap-3">
              <div>
                <FieldLabel>Chain Priority</FieldLabel>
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
                  label="Provider Enabled"
                />
              </div>
            </div>
            <div>
              <FieldLabel>Provider Config (JSON)</FieldLabel>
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
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={saveProviderMutation.isPending}
              leftIcon={<Save className="h-3.5 w-3.5" />}
              onClick={() => saveProviderMutation.mutate()}
            >
              Save Provider
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
