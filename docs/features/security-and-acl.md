# Security Center and Spatial ACL

Enterprise geospatial deployments frequently require finer granularity than layer-level visibility—for example, restricting field operators to features inside an assigned administrative boundary while concealing sensitive attribute columns. GeoServer-RS embeds **RBAC authentication** and a **streaming Spatial ACL engine (`gs-security`)** directly in the core request pipeline so identical rules are enforced across every OGC protocol.

---

## 1. Spatial ACL Matrix and Rule Simulator (`/acl`)

![Spatial ACL matrix view showing ordered rules, CQL2 predicates, and the interactive rule simulator](/images/en/19-acl-studio.webp)

### Four-Dimensional Access Enforcement

1. **Principal and resource matching**: Define ordered, drag-reprioritized rules scoped by role, workspace, layer, protocol (WMS, WFS, WMTS, WCS, OGC API), and action (Read, Write, Admin).
2. **Row-level CQL2 predicates**: Attach standard CQL2 filters (such as `region_code = '3301' AND status = 'PUBLIC'`) that are forcibly injected during database SQL pushdown or streaming file scans.
3. **Attribute column allowlists**: Specify permitted attribute columns explicitly so restricted fields are stripped during `DescribeFeatureType`, `GetFeature`, `GetFeatureInfo`, and MVT vector tile encoding.
4. **Polygon spatial fence clipping**: Define permitted geographic boundaries in WKT or GeoJSON. Vector geometries crossing a fence boundary are clipped in pure Rust via `i_overlay` prior to serialization, and raster/map rendering is masked strictly to the allowed polygon.
5. **Interactive ACL Rule Simulator**: Test any combination of role, layer, protocol operation, and coordinate point to inspect the matched rule, final decision (`ALLOW` / `DENY`), effective CQL2 filter, and visible attribute set before deploying rule changes.

---

## 2. Security Center: Users, Roles, API Keys, and Audit Logs (`/security`)

![Security Center view managing local users, RBAC roles, scoped API keys, and audit logs](/images/en/20-security.webp)

- **User and role management**: Local account passwords are hashed with **Argon2id**; roles support hierarchical inheritance and granular permission binding.
- **Multi-provider authentication chain**: Supports **JWT Bearer tokens**, **HTTP Basic**, **Scoped API Keys** (with explicit permission scopes, expiration timestamps, and instant revocation), and external **OIDC / OAuth2** single sign-on.
- **Full-lifecycle security audit trail**: Records actor identity, client IP, `request_id`, affected resource, and timestamp for all administrative mutations and security events, with filtered querying and export via `/api/v1/audit/export`.
- **Defense-in-depth defaults**: Enforces outbound URL SSRF filtering (blocking internal/reserved IP ranges in remote SLD or cascading store requests), strict Host/Origin validation, and header-only token transport (query-string tokens are rejected). See the [Security Hardening Guide](/SECURITY_HARDENING) for details.
