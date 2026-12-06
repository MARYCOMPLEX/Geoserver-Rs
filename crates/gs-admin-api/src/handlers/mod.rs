//! HTTP endpoint handlers for `/api/v1/*`, `/healthz`, `/readyz`, and `/metrics`.

pub mod auth;
pub mod catalog;
pub mod crs_resources;
pub mod import;
pub mod security_mgmt;
pub mod sse;
pub mod styles;
pub mod sync;
pub mod system;
pub mod tilecache_tasks;
