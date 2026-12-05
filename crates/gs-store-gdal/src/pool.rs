//! Thread-local GDAL/OGR Dataset pool (`GDAL-04`, `R9`, `R12`).
//!
//! Per `SPEC_REVIEW.md` risk `R9`, native `GDALDataset` handles must not be shared
//! concurrently across threads. [`ThreadLocalDatasetPool`] confines each opened
//! [`GdalDataset`] to the OS thread that created it (typically a Tokio blocking pool
//! thread), enforces per-thread LRU capacity and idle TTL eviction, supports cross-thread
//! cache invalidation (`POOL-10`), and wraps blocking closures in [`gs_kernel::run_isolated`]
//! (`catch_unwind` panic isolation, `KRN-13` / `R12`).

use crate::backend::{DatasetOpenSpec, GdalDataset, GdalDriverBackend};
use crate::config::GdalRuntimeConfig;
use crate::error::gdal_runtime_disabled_error;
use gs_kernel::{run_isolated, GsError, GsResult, RequestContext};
use parking_lot::RwLock;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

static NEXT_POOL_ID: AtomicU64 = AtomicU64::new(1);

struct CachedDatasetEntry {
    uri: String,
    dataset: Box<dyn GdalDataset>,
    last_used: Instant,
    opened_generation: u64,
    uri_version: u64,
}

#[derive(Default)]
struct ThreadPoolSlot {
    entries: HashMap<String, CachedDatasetEntry>,
    seen_generation: u64,
}

thread_local! {
    static THREAD_LOCAL_POOLS: RefCell<HashMap<u64, ThreadPoolSlot>> = RefCell::new(HashMap::new());
}

/// Snapshot of [`ThreadLocalDatasetPool`] observability counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolStatsSnapshot {
    pub opens: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub evictions_capacity: u64,
    pub evictions_ttl: u64,
    pub evictions_invalidated: u64,
    pub errors: u64,
}

#[derive(Debug, Default)]
struct PoolMetrics {
    opens: AtomicU64,
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
    evictions_capacity: AtomicU64,
    evictions_ttl: AtomicU64,
    evictions_invalidated: AtomicU64,
    errors: AtomicU64,
}

impl PoolMetrics {
    fn snapshot(&self) -> PoolStatsSnapshot {
        PoolStatsSnapshot {
            opens: self.opens.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            cache_misses: self.cache_misses.load(Ordering::Relaxed),
            evictions_capacity: self.evictions_capacity.load(Ordering::Relaxed),
            evictions_ttl: self.evictions_ttl.load(Ordering::Relaxed),
            evictions_invalidated: self.evictions_invalidated.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
        }
    }
}

/// Thread-safe handle to a per-thread GDAL/OGR Dataset pool (`GDAL-04`, `R9`).
///
/// Cloning [`ThreadLocalDatasetPool`] shares the same logical pool ID, invalidation
/// generation counters, backend provider, and metrics across threads, while keeping every
/// actual [`GdalDataset`] strictly confined to thread-local storage.
#[derive(Debug, Clone)]
pub struct ThreadLocalDatasetPool {
    pool_id: u64,
    backend: Arc<dyn GdalDriverBackend>,
    config: Arc<GdalRuntimeConfig>,
    generation: Arc<AtomicU64>,
    uri_versions: Arc<RwLock<HashMap<String, u64>>>,
    metrics: Arc<PoolMetrics>,
}

impl ThreadLocalDatasetPool {
    /// Construct a new [`ThreadLocalDatasetPool`], validating `config` and applying GDAL options.
    pub fn new(
        backend: Arc<dyn GdalDriverBackend>,
        config: GdalRuntimeConfig,
    ) -> GsResult<Self> {
        config.validate()?;
        backend.apply_config(&config)?;
        Ok(Self {
            pool_id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
            backend,
            config: Arc::new(config),
            generation: Arc::new(AtomicU64::new(1)),
            uri_versions: Arc::new(RwLock::new(HashMap::new())),
            metrics: Arc::new(PoolMetrics::default()),
        })
    }

    /// Borrow the underlying [`GdalDriverBackend`].
    #[must_use]
    pub fn backend(&self) -> &Arc<dyn GdalDriverBackend> {
        &self.backend
    }

    /// Borrow the active [`GdalRuntimeConfig`].
    #[must_use]
    pub fn config(&self) -> &GdalRuntimeConfig {
        &self.config
    }

    /// Return a snapshot of pool hit/miss/eviction metrics.
    #[must_use]
    pub fn stats(&self) -> PoolStatsSnapshot {
        self.metrics.snapshot()
    }

    /// Trigger global invalidation of all thread-local dataset entries on next thread access (`POOL-10`).
    pub fn invalidate_all(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Trigger invalidation of a specific dataset URI across all threads on next access (`POOL-10`).
    pub fn invalidate_uri(&self, uri: &str) {
        let mut map = self.uri_versions.write();
        let entry = map.entry(uri.to_owned()).or_insert(0);
        *entry = entry.saturating_add(1);
    }

    /// Explicitly drop all cached datasets belonging to this pool on the **calling thread**.
    pub fn clear_current_thread(&self) {
        THREAD_LOCAL_POOLS.with(|pools| {
            if let Some(slot) = pools.borrow_mut().remove(&self.pool_id) {
                let dropped = slot.entries.len() as u64;
                if dropped > 0 {
                    self.metrics
                        .evictions_invalidated
                        .fetch_add(dropped, Ordering::Relaxed);
                }
            }
        });
    }

    /// Number of datasets currently cached for this pool on the **calling thread**.
    #[must_use]
    pub fn current_thread_cached_count(&self) -> usize {
        THREAD_LOCAL_POOLS.with(|pools| {
            pools
                .borrow()
                .get(&self.pool_id)
                .map_or(0, |slot| slot.entries.len())
        })
    }

    /// Borrow (or lazily open) a thread-local [`GdalDataset`] for `spec` on the calling thread
    /// and execute `f` synchronously (`R9`).
    pub fn with_dataset<F, R>(&self, spec: &DatasetOpenSpec, f: F) -> GsResult<R>
    where
        F: FnOnce(&mut dyn GdalDataset) -> GsResult<R>,
    {
        if !self.config.enabled {
            return Err(gdal_runtime_disabled_error(format!(
                "open_dataset({})",
                spec.uri
            )));
        }

        let now = Instant::now();
        let cur_gen = self.generation.load(Ordering::Acquire);
        let cur_uri_ver = self
            .uri_versions
            .read()
            .get(&spec.uri)
            .copied()
            .unwrap_or(0);
        let cache_key = spec.cache_key();
        let ttl = self.config.dataset_idle_ttl_secs.map(Duration::from_secs);
        let max_entries = self.config.max_datasets_per_thread.max(1);

        // Step 1: Take an existing valid entry out of thread-local storage (avoid holding RefCell
        // borrow across user closure or backend open_dataset calls!).
        let cached = THREAD_LOCAL_POOLS.with(|pools| -> Option<CachedDatasetEntry> {
            let mut pools_ref = pools.borrow_mut();
            let slot = pools_ref.entry(self.pool_id).or_default();

            // Global generation bump flushes the whole thread-local slot.
            if slot.seen_generation < cur_gen {
                let evicted = slot.entries.len() as u64;
                slot.entries.clear();
                slot.seen_generation = cur_gen;
                if evicted > 0 {
                    self.metrics
                        .evictions_invalidated
                        .fetch_add(evicted, Ordering::Relaxed);
                }
            }

            // Evict any TTL-expired entries on this thread.
            if let Some(ttl_dur) = ttl {
                let before = slot.entries.len();
                slot.entries
                    .retain(|_, entry| now.saturating_duration_since(entry.last_used) <= ttl_dur);
                let removed = before.saturating_sub(slot.entries.len()) as u64;
                if removed > 0 {
                    self.metrics
                        .evictions_ttl
                        .fetch_add(removed, Ordering::Relaxed);
                }
            }

            let entry = slot.entries.remove(&cache_key)?;
            if entry.opened_generation < cur_gen
                || entry.uri_version < cur_uri_ver
                || !entry.dataset.is_valid()
            {
                self.metrics
                    .evictions_invalidated
                    .fetch_add(1, Ordering::Relaxed);
                return None;
            }
            Some(entry)
        });

        let mut entry = match cached {
            Some(mut hit) => {
                self.metrics.cache_hits.fetch_add(1, Ordering::Relaxed);
                hit.last_used = now;
                hit
            }
            None => {
                self.metrics.cache_misses.fetch_add(1, Ordering::Relaxed);
                match self.backend.open_dataset(spec, &self.config) {
                    Ok(dataset) => {
                        self.metrics.opens.fetch_add(1, Ordering::Relaxed);
                        CachedDatasetEntry {
                            uri: spec.uri.clone(),
                            dataset,
                            last_used: now,
                            opened_generation: cur_gen,
                            uri_version: cur_uri_ver,
                        }
                    }
                    Err(err) => {
                        self.metrics.errors.fetch_add(1, Ordering::Relaxed);
                        return Err(err);
                    }
                }
            }
        };

        // Step 2: Execute closure while dataset is detached from the RefCell (safe even on panic).
        let outcome = f(entry.dataset.as_mut());

        // Step 3: Return healthy dataset to thread-local cache if still valid and not invalidated.
        let still_fresh = entry.dataset.is_valid()
            && self.generation.load(Ordering::Acquire) == entry.opened_generation
            && self
                .uri_versions
                .read()
                .get(&entry.uri)
                .copied()
                .unwrap_or(0)
                == entry.uri_version;

        if outcome.is_ok() && still_fresh {
            entry.last_used = Instant::now();
            THREAD_LOCAL_POOLS.with(|pools| {
                let mut pools_ref = pools.borrow_mut();
                let slot = pools_ref.entry(self.pool_id).or_default();
                slot.seen_generation = cur_gen;

                while slot.entries.len() >= max_entries {
                    let oldest_key = slot
                        .entries
                        .iter()
                        .min_by_key(|(_, e)| e.last_used)
                        .map(|(k, _)| k.clone());
                    match oldest_key {
                        Some(k) => {
                            slot.entries.remove(&k);
                            self.metrics
                                .evictions_capacity
                                .fetch_add(1, Ordering::Relaxed);
                        }
                        None => break,
                    }
                }
                slot.entries.insert(cache_key, entry);
            });
        } else if outcome.is_err() {
            self.metrics.errors.fetch_add(1, Ordering::Relaxed);
        } else {
            self.metrics
                .evictions_invalidated
                .fetch_add(1, Ordering::Relaxed);
        }

        outcome
    }

    /// Offload a GDAL/OGR dataset operation onto Tokio's blocking thread pool with
    /// cooperative cancellation (`KRN-05`) and `catch_unwind` panic isolation (`KRN-13`, `R9`, `R12`).
    pub async fn execute_blocking<F, R>(
        &self,
        ctx: &RequestContext,
        spec: DatasetOpenSpec,
        f: F,
    ) -> GsResult<R>
    where
        F: FnOnce(&mut dyn GdalDataset) -> GsResult<R> + Send + 'static,
        R: Send + 'static,
    {
        ctx.check_cancelled()?;
        let pool = self.clone();
        let cancel_token = ctx.cancel_token.clone();

        let handle = tokio::task::spawn_blocking(move || {
            if cancel_token.is_cancelled() {
                return Err(GsError::Cancelled);
            }
            run_isolated("gs-store-gdal", || pool.with_dataset(&spec, f))
        });

        let result = tokio::select! {
            biased;
            () = ctx.cancel_token.cancelled() => Err(GsError::Cancelled),
            joined = handle => match joined {
                Ok(res) => res,
                Err(join_err) => Err(GsError::Internal {
                    message: format!("GDAL blocking worker task join error: {join_err}"),
                }),
            }
        }?;

        ctx.check_cancelled()?;
        Ok(result)
    }
}
