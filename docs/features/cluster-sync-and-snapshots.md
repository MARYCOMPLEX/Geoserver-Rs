# Cluster Sync, Legacy Migration, and Configuration Snapshots

GeoServer-RS provides three operational workflows spanning the enterprise spatial catalog lifecycle: **Legacy Migration -> Local Desktop Authoring -> Incremental Cluster Sync -> GitOps Snapshot Rollback**.

---

## 1. Cluster and Remote Instance Sync (`/sync`)

![Cluster Sync view showing structured catalog diff and incremental apply controls](/images/en/15-sync.webp)

- **Declarative catalog diffing**: Select a target remote `gs-server` instance from the desktop workstation or primary node to compute a structured diff across workspaces, stores, layers, layer groups, styles, and Spatial ACL rules (categorized as additions, modifications, deletions, and conflicts).
- **Optimistic conflict protection and atomic apply**: Verifies remote catalog revisions and `ETag` headers before committing changes to prevent clobbering concurrent production edits. Approved diffs apply incrementally in a single operation and are recorded in the synchronization history for auditability.

---

## 2. Legacy Java GeoServer Migration Wizard (`/migration`)

![Legacy Java GeoServer migration wizard with dry-run diagnostics and path remapping](/images/en/16-migration.webp)

- **Automated `data_dir` parsing**: Clean-room parser covering legacy workspaces, namespaces, vector and raster stores, layers, layer groups, SLD styles, security rules, and GWC configurations.
- **Dry-run validation first**:
  - Enable **Dry-Run** mode to preview the full list of discovered entities, path remapping rules (`OLD_PREFIX=NEW_PREFIX`), and itemized diagnostics for any approximated or unsupported entries before writing to the target catalog.
  - Execute the full import directly from Studio once the dry-run report is verified.

---

## 3. Configuration Snapshots and GitOps Rollback (`/snapshots`)

![Configuration Snapshots view for exporting and restoring deterministic YAML/JSON catalog archives](/images/en/17-snapshots.webp)

- **Human-readable declarative archives**: Export the complete catalog (workspaces, store configurations, layers, layer groups, styles, and service settings) as deterministically ordered **YAML or JSON** files suitable for Git version control and code review.
- **Redacted secrets and selectable merge policies**: Exported snapshots automatically redact plaintext credentials. Restoring or promoting snapshots across environments supports `Skip`, `Overwrite`, and `Fail` conflict policies for predictable disaster recovery and environment cloning.
