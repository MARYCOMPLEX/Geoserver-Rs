//! Module status registry (`KRN-23`), health aggregation (`KRN-22`),
//! and graceful shutdown coordinator (`KRN-21`).

use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// Functional category of a registered GeoServer-RS module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleCategory {
    Core,
    Store,
    Protocol,
    Style,
    Render,
    Cache,
    Security,
    Extension,
}

/// Runtime status metadata for an installed module or optional Cargo feature (`KRN-23`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleStatus {
    pub id: String,
    pub name: String,
    pub component: String,
    pub category: ModuleCategory,
    pub version: String,
    pub is_available: bool,
    pub is_enabled: bool,
    pub message: Option<String>,
    pub standards: Vec<String>,
}

/// Thread-safe registry collecting all loaded crate/extension [`ModuleStatus`] descriptors.
#[derive(Debug, Default)]
pub struct ModuleRegistry {
    modules: DashMap<String, ModuleStatus>,
}

impl ModuleRegistry {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Register or update a module descriptor.
    pub fn register(&self, status: ModuleStatus) {
        self.modules.insert(status.id.clone(), status);
    }

    /// List all registered modules sorted by `id`.
    #[must_use]
    pub fn list(&self) -> Vec<ModuleStatus> {
        let mut out: Vec<ModuleStatus> = self.modules.iter().map(|e| e.value().clone()).collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Look up a single module by ID.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<ModuleStatus> {
        self.modules.get(id).map(|e| e.value().clone())
    }
}

/// Overall liveness/readiness state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    Healthy,
    Degraded,
    Unhealthy,
}

/// Individual subsystem health report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentHealth {
    pub name: String,
    pub status: HealthStatus,
    pub detail: Option<String>,
}

/// Aggregated health snapshot returned by `/healthz` and `/readyz`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthReport {
    pub status: HealthStatus,
    pub components: Vec<ComponentHealth>,
}

/// Registry aggregating health signals across catalog DB, object store, and cluster listeners.
#[derive(Debug, Default)]
pub struct HealthRegistry {
    components: DashMap<String, ComponentHealth>,
}

impl HealthRegistry {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn set_component(
        &self,
        name: impl Into<String>,
        status: HealthStatus,
        detail: Option<String>,
    ) {
        let name = name.into();
        self.components.insert(
            name.clone(),
            ComponentHealth {
                name,
                status,
                detail,
            },
        );
    }

    #[must_use]
    pub fn report(&self) -> HealthReport {
        let mut components: Vec<ComponentHealth> =
            self.components.iter().map(|e| e.value().clone()).collect();
        components.sort_by(|a, b| a.name.cmp(&b.name));

        let status = if components
            .iter()
            .any(|c| c.status == HealthStatus::Unhealthy)
        {
            HealthStatus::Unhealthy
        } else if components
            .iter()
            .any(|c| c.status == HealthStatus::Degraded)
        {
            HealthStatus::Degraded
        } else {
            HealthStatus::Healthy
        };

        HealthReport { status, components }
    }
}

/// Graceful shutdown coordinator tracking in-flight operations (`KRN-21`).
#[derive(Debug)]
pub struct ShutdownCoordinator {
    token: CancellationToken,
    in_flight: AtomicUsize,
    drained: Notify,
}

/// RAII guard representing one in-flight request tracked by [`ShutdownCoordinator`].
#[derive(Debug)]
pub struct InFlightGuard {
    coordinator: Arc<ShutdownCoordinator>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let prev = self.coordinator.in_flight.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            self.coordinator.drained.notify_waiters();
        }
    }
}

impl ShutdownCoordinator {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            token: CancellationToken::new(),
            in_flight: AtomicUsize::new(0),
            drained: Notify::new(),
        })
    }

    /// Borrow the global shutdown cancellation token.
    #[must_use]
    pub fn token(&self) -> CancellationToken {
        self.token.clone()
    }

    /// Signal shutdown to all listeners.
    pub fn trigger_shutdown(&self) {
        self.token.cancel();
    }

    /// Returns true once shutdown has been triggered.
    #[must_use]
    pub fn is_shutting_down(&self) -> bool {
        self.token.is_cancelled()
    }

    /// Register an in-flight request; returns `None` if already shutting down.
    pub fn track_request(self: &Arc<Self>) -> Option<InFlightGuard> {
        if self.token.is_cancelled() {
            return None;
        }
        self.in_flight.fetch_add(1, Ordering::AcqRel);
        Some(InFlightGuard {
            coordinator: Arc::clone(self),
        })
    }

    /// Current number of active in-flight requests.
    #[must_use]
    pub fn in_flight_count(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }

    /// Wait until all in-flight requests drain or `timeout` elapses.
    /// Returns `true` if cleanly drained, `false` on timeout.
    pub async fn wait_drained(&self, timeout: std::time::Duration) -> bool {
        let drain_fut = async {
            loop {
                if self.in_flight.load(Ordering::Acquire) == 0 {
                    return;
                }
                self.drained.notified().await;
            }
        };
        tokio::time::timeout(timeout, drain_fut).await.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_and_health_registries_work() {
        let mods = ModuleRegistry::new();
        mods.register(ModuleStatus {
            id: "gs-kernel".into(),
            name: "GeoServer-RS Kernel".into(),
            component: "gs-kernel".into(),
            category: ModuleCategory::Core,
            version: "0.1.0".into(),
            is_available: true,
            is_enabled: true,
            message: None,
            standards: vec!["RFC 7807".into(), "RFC 9562".into()],
        });
        assert_eq!(mods.list().len(), 1);

        let health = HealthRegistry::new();
        health.set_component("db", HealthStatus::Healthy, None);
        assert_eq!(health.report().status, HealthStatus::Healthy);
        health.set_component(
            "cluster",
            HealthStatus::Degraded,
            Some("reconnecting".into()),
        );
        assert_eq!(health.report().status, HealthStatus::Degraded);
    }

    #[tokio::test]
    async fn shutdown_coordinator_drains_inflight() {
        let coord = ShutdownCoordinator::new();
        let guard = coord.track_request().unwrap();
        assert_eq!(coord.in_flight_count(), 1);

        coord.trigger_shutdown();
        assert!(coord.track_request().is_none());

        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
            drop(guard);
        });

        assert!(coord.wait_drained(std::time::Duration::from_secs(1)).await);
        assert_eq!(coord.in_flight_count(), 0);
    }
}
