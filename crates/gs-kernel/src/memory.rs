//! Global and per-request byte-level memory budget controller (`KRN-17`, `QOS-06`).
//!
//! Render pipelines, WCS/WFS exporters, and processing jobs acquire RAII
//! [`MemoryReservation`] guards before allocating large buffers, preventing OOM
//! under concurrent high-resolution requests.

use crate::error::{GsError, GsResult};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Thread-safe lock-free memory budget enforcing a hard upper limit in bytes.
#[derive(Debug)]
pub struct MemoryBudget {
    limit_bytes: usize,
    used_bytes: AtomicUsize,
    peak_bytes: AtomicUsize,
}

impl MemoryBudget {
    /// Create a new memory budget with the given ceiling in bytes.
    #[must_use]
    pub fn new(limit_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            limit_bytes,
            used_bytes: AtomicUsize::new(0),
            peak_bytes: AtomicUsize::new(0),
        })
    }

    /// Create a budget specified in mebibytes (MiB).
    #[must_use]
    pub fn from_mib(mib: usize) -> Arc<Self> {
        Self::new(mib.saturating_mul(1024 * 1024))
    }

    /// Maximum configured budget in bytes.
    #[must_use]
    pub fn limit_bytes(&self) -> usize {
        self.limit_bytes
    }

    /// Currently reserved bytes across all live [`MemoryReservation`] guards.
    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.used_bytes.load(Ordering::Acquire)
    }

    /// Remaining reservable bytes.
    #[must_use]
    pub fn available_bytes(&self) -> usize {
        self.limit_bytes.saturating_sub(self.used_bytes())
    }

    /// Historical peak reserved bytes observed by this budget.
    #[must_use]
    pub fn peak_bytes(&self) -> usize {
        self.peak_bytes.load(Ordering::Relaxed)
    }

    /// Attempt to reserve `bytes` from this budget, returning an RAII guard on success
    /// or [`GsError::MemoryBudgetExceeded`] if insufficient headroom exists.
    pub fn try_acquire(self: &Arc<Self>, bytes: usize) -> GsResult<MemoryReservation> {
        let mut current = self.used_bytes.load(Ordering::Acquire);
        loop {
            let next = match current.checked_add(bytes) {
                Some(n) if n <= self.limit_bytes => n,
                _ => {
                    metrics::counter!("gs_memory_budget_rejections_total").increment(1);
                    return Err(GsError::MemoryBudgetExceeded {
                        requested_bytes: bytes,
                        available_bytes: self.limit_bytes.saturating_sub(current),
                    });
                }
            };
            match self.used_bytes.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.update_peak(next);
                    metrics::gauge!("gs_memory_budget_used_bytes").set(next as f64);
                    return Ok(MemoryReservation {
                        budget: Arc::clone(self),
                        bytes,
                    });
                }
                Err(observed) => current = observed,
            }
        }
    }

    fn update_peak(&self, candidate: usize) {
        let mut peak = self.peak_bytes.load(Ordering::Relaxed);
        while candidate > peak {
            match self.peak_bytes.compare_exchange_weak(
                peak,
                candidate,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => peak = observed,
            }
        }
    }

    fn release(&self, bytes: usize) {
        let prev = self.used_bytes.fetch_sub(bytes, Ordering::AcqRel);
        let now = prev.saturating_sub(bytes);
        metrics::gauge!("gs_memory_budget_used_bytes").set(now as f64);
    }
}

/// RAII memory reservation automatically returned to its [`MemoryBudget`] on drop.
#[derive(Debug)]
pub struct MemoryReservation {
    budget: Arc<MemoryBudget>,
    bytes: usize,
}

impl MemoryReservation {
    /// Bytes held by this reservation.
    #[must_use]
    pub const fn bytes(&self) -> usize {
        self.bytes
    }

    /// Grow this reservation by `additional_bytes`, preserving atomicity on failure.
    pub fn try_grow(&mut self, additional_bytes: usize) -> GsResult<()> {
        let extra = self.budget.try_acquire(additional_bytes)?;
        self.bytes += extra.bytes;
        // Prevent double-release: transfer ownership by forgetting extra after zeroing its accounting.
        std::mem::forget(extra);
        Ok(())
    }

    /// Shrink this reservation early, immediately returning `release_bytes` to the budget.
    pub fn shrink(&mut self, release_bytes: usize) {
        let actual = release_bytes.min(self.bytes);
        if actual > 0 {
            self.bytes -= actual;
            self.budget.release(actual);
        }
    }
}

impl Drop for MemoryReservation {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.budget.release(self.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_enforces_limit_and_releases_on_drop() {
        let budget = MemoryBudget::new(1000);
        let mut r1 = budget.try_acquire(600).unwrap();
        assert_eq!(budget.used_bytes(), 600);
        assert_eq!(budget.available_bytes(), 400);

        assert!(matches!(
            budget.try_acquire(500),
            Err(GsError::MemoryBudgetExceeded {
                requested_bytes: 500,
                available_bytes: 400
            })
        ));

        r1.try_grow(300).unwrap();
        assert_eq!(budget.used_bytes(), 900);
        assert_eq!(budget.peak_bytes(), 900);

        r1.shrink(400);
        assert_eq!(budget.used_bytes(), 500);

        drop(r1);
        assert_eq!(budget.used_bytes(), 0);
        assert_eq!(budget.peak_bytes(), 900);
    }
}
