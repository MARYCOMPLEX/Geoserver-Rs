//! Disk quota eviction tracker and tile cache observability metrics (`TILE-12`, `TILE-16`).

use crate::TileCacheKey;
use dashmap::DashMap;
use gs_kernel::LayerId;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// Eviction ordering policy when L2 disk cache exceeds configured quota (`TILE-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvictionPolicy {
    /// Evict least-recently-used tiles first.
    #[default]
    Lru,
    /// Evict least-frequently-used tiles first (ties broken by oldest access).
    Lfu,
    /// Evict oldest inserted tiles first.
    Fifo,
}

/// Configuration for L2 disk quota enforcement (`TILE-12`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskQuotaConfig {
    /// Maximum total bytes allowed in L2 cache (`None` disables quota enforcement).
    pub max_bytes: Option<u64>,
    /// Fraction of `max_bytes` at which eviction triggers (default `0.95`).
    pub high_watermark: f64,
    /// Fraction of `max_bytes` to evict down to (default `0.80`).
    pub low_watermark: f64,
    pub policy: EvictionPolicy,
}

impl Default for DiskQuotaConfig {
    fn default() -> Self {
        Self {
            max_bytes: None,
            high_watermark: 0.95,
            low_watermark: 0.80,
            policy: EvictionPolicy::Lru,
        }
    }
}

impl DiskQuotaConfig {
    /// Create an enabled quota config with `max_bytes` and LRU eviction.
    #[must_use]
    pub fn with_limit(max_bytes: u64, policy: EvictionPolicy) -> Self {
        Self {
            max_bytes: Some(max_bytes),
            high_watermark: 0.95,
            low_watermark: 0.80,
            policy,
        }
    }

    #[must_use]
    fn high_threshold_bytes(&self) -> Option<u64> {
        self.max_bytes.map(|m| {
            let ratio = self.high_watermark.clamp(0.1, 1.0);
            ((m as f64) * ratio).round() as u64
        })
    }

    #[must_use]
    fn low_threshold_bytes(&self) -> Option<u64> {
        self.max_bytes.map(|m| {
            let high = self.high_watermark.clamp(0.1, 1.0);
            let low = self.low_watermark.clamp(0.0, high);
            ((m as f64) * low).round() as u64
        })
    }
}

#[derive(Debug, Clone)]
struct TrackedTileEntry {
    size_bytes: u64,
    inserted_seq: u64,
    last_accessed_seq: u64,
    hit_count: u64,
}

/// Thread-safe L2 disk quota & eviction candidate tracker (`TILE-12`).
#[derive(Debug)]
pub struct DiskQuotaTracker {
    config: DiskQuotaConfig,
    seq: AtomicU64,
    total_bytes: AtomicU64,
    per_layer_bytes: DashMap<LayerId, AtomicU64>,
    entries: Mutex<HashMap<TileCacheKey, TrackedTileEntry>>,
}

impl DiskQuotaTracker {
    /// Construct a new tracker from [`DiskQuotaConfig`].
    #[must_use]
    pub fn new(config: DiskQuotaConfig) -> Self {
        Self {
            config,
            seq: AtomicU64::new(1),
            total_bytes: AtomicU64::new(0),
            per_layer_bytes: DashMap::new(),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Borrow the active quota configuration.
    #[must_use]
    pub fn config(&self) -> &DiskQuotaConfig {
        &self.config
    }

    /// Record a write to L2 storage and return victim keys to evict if the quota watermark is exceeded.
    pub fn record_put(&self, key: TileCacheKey, size_bytes: u64) -> Vec<(TileCacheKey, u64)> {
        let now_seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let layer_id = key.layer_id;

        let mut guard = self.entries.lock();
        if let Some(prev) = guard.insert(
            key,
            TrackedTileEntry {
                size_bytes,
                inserted_seq: now_seq,
                last_accessed_seq: now_seq,
                hit_count: 1,
            },
        ) {
            self.sub_bytes(layer_id, prev.size_bytes);
        }
        self.add_bytes(layer_id, size_bytes);

        let Some(high_limit) = self.config.high_threshold_bytes() else {
            return Vec::new();
        };
        let low_target = self.config.low_threshold_bytes().unwrap_or(high_limit);
        let current = self.total_bytes.load(Ordering::Relaxed);
        if current <= high_limit {
            return Vec::new();
        }

        // Rank tracked entries according to the configured eviction policy.
        let mut ranked: Vec<(TileCacheKey, u64, u64, u64, u64)> = guard
            .iter()
            .map(|(k, e)| {
                (
                    k.clone(),
                    e.size_bytes,
                    e.last_accessed_seq,
                    e.hit_count,
                    e.inserted_seq,
                )
            })
            .collect();

        match self.config.policy {
            EvictionPolicy::Lru => ranked.sort_by_key(|item| item.2),
            EvictionPolicy::Lfu => ranked.sort_by_key(|item| (item.3, item.2)),
            EvictionPolicy::Fifo => ranked.sort_by_key(|item| item.4),
        }

        let mut victims = Vec::new();
        let mut remaining = current;
        for (victim_key, v_size, _, _, _) in ranked {
            if remaining <= low_target {
                break;
            }
            if guard.remove(&victim_key).is_some() {
                self.sub_bytes(victim_key.layer_id, v_size);
                remaining = remaining.saturating_sub(v_size);
                victims.push((victim_key, v_size));
            }
        }
        victims
    }

    /// Record a cache hit/access for LRU/LFU accounting.
    pub fn record_access(&self, key: &TileCacheKey) {
        let now_seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.entries.lock();
        if let Some(entry) = guard.get_mut(key) {
            entry.last_accessed_seq = now_seq;
            entry.hit_count = entry.hit_count.saturating_add(1);
        }
    }

    /// Remove a single tracked key (e.g. after explicit truncation/deletion).
    pub fn record_remove(&self, key: &TileCacheKey) -> u64 {
        let mut guard = self.entries.lock();
        if let Some(entry) = guard.remove(key) {
            self.sub_bytes(key.layer_id, entry.size_bytes);
            entry.size_bytes
        } else {
            0
        }
    }

    /// Remove all tracked keys belonging to `layer_id` (optionally filtered by a predicate).
    pub fn remove_matching<F>(&self, mut predicate: F) -> (u64, u64)
    where
        F: FnMut(&TileCacheKey) -> bool,
    {
        let mut guard = self.entries.lock();
        let to_remove: Vec<TileCacheKey> = guard
            .keys()
            .filter(|k| predicate(k))
            .cloned()
            .collect();
        let mut removed_count = 0u64;
        let mut removed_bytes = 0u64;
        for key in to_remove {
            if let Some(entry) = guard.remove(&key) {
                self.sub_bytes(key.layer_id, entry.size_bytes);
                removed_count += 1;
                removed_bytes = removed_bytes.saturating_add(entry.size_bytes);
            }
        }
        (removed_count, removed_bytes)
    }

    /// Total bytes currently tracked across all layers.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes.load(Ordering::Relaxed)
    }

    /// Bytes currently tracked for a single layer.
    #[must_use]
    pub fn layer_bytes(&self, layer_id: LayerId) -> u64 {
        self.per_layer_bytes
            .get(&layer_id)
            .map(|c| c.value().load(Ordering::Relaxed))
            .unwrap_or(0)
    }

    /// Total number of tracked L2 tile entries.
    #[must_use]
    pub fn tracked_tile_count(&self) -> usize {
        self.entries.lock().len()
    }

    fn add_bytes(&self, layer_id: LayerId, bytes: u64) {
        self.total_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.per_layer_bytes
            .entry(layer_id)
            .or_insert_with(|| AtomicU64::new(0))
            .fetch_add(bytes, Ordering::Relaxed);
    }

    fn sub_bytes(&self, layer_id: LayerId, bytes: u64) {
        let _ = self
            .total_bytes
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(bytes))
            });
        if let Some(counter) = self.per_layer_bytes.get(&layer_id) {
            let _ = counter.value().fetch_update(
                Ordering::Relaxed,
                Ordering::Relaxed,
                |cur| Some(cur.saturating_sub(bytes)),
            );
        }
    }
}

/// Serializable point-in-time snapshot of tile cache statistics (`TILE-16`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileCacheStatsSnapshot {
    pub l1_hits: u64,
    pub l2_hits: u64,
    pub misses: u64,
    pub pre_tiled_hits: u64,
    pub bypass_renders: u64,
    pub singleflight_coalesced: u64,
    pub metatiles_rendered: u64,
    pub empty_tiles_deduped: u64,
    pub invalidations: u64,
    pub evictions: u64,
    pub evicted_bytes: u64,
    pub bytes_served: u64,
    pub l2_bytes_stored: u64,
}

impl TileCacheStatsSnapshot {
    /// Total tile lookups (L1 + L2 + Miss + PreTiled + Bypass).
    #[must_use]
    pub const fn total_requests(&self) -> u64 {
        self.l1_hits
            + self.l2_hits
            + self.misses
            + self.pre_tiled_hits
            + self.bypass_renders
    }

    /// Fraction of tile lookups served from cache or pre-tiled passthrough in `[0.0, 1.0]`.
    #[must_use]
    pub fn hit_ratio(&self) -> f64 {
        let total = self.total_requests();
        if total == 0 {
            0.0
        } else {
            let hits = self.l1_hits + self.l2_hits + self.pre_tiled_hits;
            (hits as f64) / (total as f64)
        }
    }
}

/// Lock-free atomic metrics accumulator with Prometheus `metrics` crate emission (`TILE-16`).
#[derive(Debug, Default)]
pub struct TileCacheMetrics {
    l1_hits: AtomicU64,
    l2_hits: AtomicU64,
    misses: AtomicU64,
    pre_tiled_hits: AtomicU64,
    bypass_renders: AtomicU64,
    singleflight_coalesced: AtomicU64,
    metatiles_rendered: AtomicU64,
    empty_tiles_deduped: AtomicU64,
    invalidations: AtomicU64,
    evictions: AtomicU64,
    evicted_bytes: AtomicU64,
    bytes_served: AtomicU64,
    l2_bytes_stored: AtomicU64,
}

impl TileCacheMetrics {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_l1_hit(&self, bytes: u64) {
        self.l1_hits.fetch_add(1, Ordering::Relaxed);
        self.bytes_served.fetch_add(bytes, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_requests_total", "tier" => "l1").increment(1);
        metrics::counter!("gs_tilecache_bytes_served_total", "tier" => "l1").increment(bytes);
    }

    pub fn record_l2_hit(&self, bytes: u64) {
        self.l2_hits.fetch_add(1, Ordering::Relaxed);
        self.bytes_served.fetch_add(bytes, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_requests_total", "tier" => "l2").increment(1);
        metrics::counter!("gs_tilecache_bytes_served_total", "tier" => "l2").increment(bytes);
    }

    pub fn record_miss(&self, bytes: u64) {
        self.misses.fetch_add(1, Ordering::Relaxed);
        self.bytes_served.fetch_add(bytes, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_requests_total", "tier" => "miss").increment(1);
        metrics::counter!("gs_tilecache_bytes_served_total", "tier" => "miss").increment(bytes);
    }

    pub fn record_pre_tiled_hit(&self, bytes: u64) {
        self.pre_tiled_hits.fetch_add(1, Ordering::Relaxed);
        self.bytes_served.fetch_add(bytes, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_requests_total", "tier" => "pre_tiled").increment(1);
        metrics::counter!("gs_tilecache_bytes_served_total", "tier" => "pre_tiled")
            .increment(bytes);
    }

    pub fn record_bypass_render(&self, bytes: u64) {
        self.bypass_renders.fetch_add(1, Ordering::Relaxed);
        self.bytes_served.fetch_add(bytes, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_requests_total", "tier" => "bypass").increment(1);
    }

    pub fn record_singleflight_coalesced(&self) {
        self.singleflight_coalesced.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_singleflight_coalesced_total").increment(1);
    }

    pub fn record_metatile_rendered(&self) {
        self.metatiles_rendered.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_metatiles_rendered_total").increment(1);
    }

    pub fn record_empty_tile_deduped(&self) {
        self.empty_tiles_deduped.fetch_add(1, Ordering::Relaxed);
        metrics::counter!("gs_tilecache_empty_tiles_deduped_total").increment(1);
    }

    pub fn record_invalidations(&self, count: u64) {
        if count > 0 {
            self.invalidations.fetch_add(count, Ordering::Relaxed);
            metrics::counter!("gs_tilecache_invalidations_total").increment(count);
        }
    }

    pub fn record_evictions(&self, tiles: u64, bytes: u64) {
        if tiles > 0 {
            self.evictions.fetch_add(tiles, Ordering::Relaxed);
            self.evicted_bytes.fetch_add(bytes, Ordering::Relaxed);
            metrics::counter!("gs_tilecache_evictions_total").increment(tiles);
            metrics::counter!("gs_tilecache_evicted_bytes_total").increment(bytes);
        }
    }

    pub fn set_l2_bytes_stored(&self, total_bytes: u64) {
        self.l2_bytes_stored.store(total_bytes, Ordering::Relaxed);
        metrics::gauge!("gs_tilecache_l2_bytes").set(total_bytes as f64);
    }

    /// Capture an immutable [`TileCacheStatsSnapshot`].
    #[must_use]
    pub fn snapshot(&self) -> TileCacheStatsSnapshot {
        TileCacheStatsSnapshot {
            l1_hits: self.l1_hits.load(Ordering::Relaxed),
            l2_hits: self.l2_hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            pre_tiled_hits: self.pre_tiled_hits.load(Ordering::Relaxed),
            bypass_renders: self.bypass_renders.load(Ordering::Relaxed),
            singleflight_coalesced: self.singleflight_coalesced.load(Ordering::Relaxed),
            metatiles_rendered: self.metatiles_rendered.load(Ordering::Relaxed),
            empty_tiles_deduped: self.empty_tiles_deduped.load(Ordering::Relaxed),
            invalidations: self.invalidations.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            evicted_bytes: self.evicted_bytes.load(Ordering::Relaxed),
            bytes_served: self.bytes_served.load(Ordering::Relaxed),
            l2_bytes_stored: self.l2_bytes_stored.load(Ordering::Relaxed),
        }
    }
}
