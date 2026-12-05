import { registerPages } from '@/router/registry';
import { LoginPage } from '../LoginPage';
import { WorkspacesPage } from './WorkspacesPage';
import { StoresPage } from './StoresPage';
import { LayersPage } from './LayersPage';
import { LayerGroupsPage } from './LayerGroupsPage';
import { ServicesPage, SettingsPage } from './ServicesSettingsPages';
import { SecurityPage } from './SecurityPage';
import { AclStudioPage } from './AclStudioPage';
import { TileCachePage } from './TileCachePage';
import { TasksPage } from './TasksPage';
import { ObservabilityPage } from './ObservabilityPage';
import { ImportPage } from './ImportPage';
import { SyncPage } from './SyncPage';
import { AboutPage, MigrationPage, SnapshotsPage } from './MigrationSnapshotsAboutPages';

/**
 * Registers all GeoServer-RS Admin, Catalog, Security/ACL, Operations,
 * Sync, Migration, Snapshots, and About pages cleanly against canonical Studio routes.
 */
export function registerAdminPages(): void {
  registerPages({
    workspaces: WorkspacesPage,
    stores: StoresPage,
    layers: LayersPage,
    'layer-groups': LayerGroupsPage,
    services: ServicesPage,
    settings: SettingsPage,
    security: SecurityPage,
    acl: AclStudioPage,
    'tile-cache': TileCachePage,
    tasks: TasksPage,
    observability: ObservabilityPage,
    import: ImportPage,
    sync: SyncPage,
    migration: MigrationPage,
    snapshots: SnapshotsPage,
    about: AboutPage,
    login: LoginPage,
  });
}
