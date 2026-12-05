import { registerPages } from '@/router/registry';
import { LoginPage } from '../LoginPage';

/**
 * Extension hook for the Admin/Ops UI page worker.
 * Replace or extend `registerPages(...)` inside this module to plug in:
 * services, settings, security, acl, tile-cache, tasks, observability,
 * demo, sync, migration, snapshots, about.
 */
export function registerAdminPages(): void {
  registerPages({
    login: LoginPage,
  });
}
