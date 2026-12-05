//! Domain event bus and catalog/mutation event types (`KRN-09`).

use crate::ids::{LayerGroupId, LayerId, ResourceId, RuleId, StoreId, StyleId, WorkspaceId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// Lightweight 2D axis-aligned bounding box shared across kernel events and store APIs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BBox2D {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl BBox2D {
    /// Construct a bounding box if finite and well-ordered (`min <= max`).
    #[must_use]
    pub fn new(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Option<Self> {
        if min_x.is_finite()
            && min_y.is_finite()
            && max_x.is_finite()
            && max_y.is_finite()
            && min_x <= max_x
            && min_y <= max_y
        {
            Some(Self {
                min_x,
                min_y,
                max_x,
                max_y,
            })
        } else {
            None
        }
    }

    /// Global WGS84 geographic extent `[-180, -90, 180, 90]`.
    #[must_use]
    pub const fn world_wgs84() -> Self {
        Self {
            min_x: -180.0,
            min_y: -90.0,
            max_x: 180.0,
            max_y: 90.0,
        }
    }

    /// Width (`max_x - min_x`).
    #[must_use]
    pub fn width(&self) -> f64 {
        self.max_x - self.min_x
    }

    /// Height (`max_y - min_y`).
    #[must_use]
    pub fn height(&self) -> f64 {
        self.max_y - self.min_y
    }

    /// Returns true if two bounding boxes overlap (inclusive of boundaries).
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.min_x <= other.max_x
            && self.max_x >= other.min_x
            && self.min_y <= other.max_y
            && self.max_y >= other.min_y
    }

    /// Compute the union (minimum enclosing box) of two bounding boxes.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    /// Compute the intersection of two bounding boxes, or `None` if disjoint.
    #[must_use]
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let min_x = self.min_x.max(other.min_x);
        let min_y = self.min_y.max(other.min_y);
        let max_x = self.max_x.min(other.max_x);
        let max_y = self.max_y.min(other.max_y);
        if min_x <= max_x && min_y <= max_y {
            Some(Self {
                min_x,
                min_y,
                max_x,
                max_y,
            })
        } else {
            None
        }
    }

    /// Expand the bounding box uniformly in all four directions.
    #[must_use]
    pub fn expand_by(&self, delta: f64) -> Self {
        let d = delta.max(0.0);
        Self {
            min_x: self.min_x - d,
            min_y: self.min_y - d,
            max_x: self.max_x + d,
            max_y: self.max_y + d,
        }
    }

    /// Convert to `[min_x, min_y, max_x, max_y]`.
    #[must_use]
    pub const fn to_array(&self) -> [f64; 4] {
        [self.min_x, self.min_y, self.max_x, self.max_y]
    }
}

/// Entity mutation operation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeOp {
    Added,
    Modified,
    Removed,
}

/// Core catalog & runtime events broadcast across subsystems (ResourcePool, TileCache, SSE).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CatalogEvent {
    WorkspaceChanged {
        op: ChangeOp,
        workspace_id: WorkspaceId,
    },
    StoreChanged {
        op: ChangeOp,
        workspace_id: WorkspaceId,
        store_id: StoreId,
    },
    ResourceChanged {
        op: ChangeOp,
        workspace_id: WorkspaceId,
        store_id: StoreId,
        resource_id: ResourceId,
    },
    LayerChanged {
        op: ChangeOp,
        workspace_id: WorkspaceId,
        layer_id: LayerId,
    },
    LayerGroupChanged {
        op: ChangeOp,
        workspace_id: Option<WorkspaceId>,
        layer_group_id: LayerGroupId,
    },
    StyleChanged {
        op: ChangeOp,
        workspace_id: Option<WorkspaceId>,
        style_id: StyleId,
    },
    AclRuleChanged {
        op: ChangeOp,
        rule_id: RuleId,
    },
    ServiceConfigChanged {
        workspace_id: Option<WorkspaceId>,
        service_type: String,
    },
    /// Fired after WFS-T or OGC API Features writes so TileCache can invalidate precisely.
    FeaturesMutated {
        workspace_id: WorkspaceId,
        layer_id: LayerId,
        affected_bbox: Option<BBox2D>,
        crs_code: Option<String>,
    },
    /// Fired when a cluster node catches up or full catalog reload occurs.
    CatalogReloaded {
        revision: u64,
    },
    /// Explicit cache truncation notification.
    TileCacheInvalidated {
        layer_id: LayerId,
        affected_bbox: Option<BBox2D>,
    },
}

/// Envelope carrying revision metadata alongside a [`CatalogEvent`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub revision: u64,
    pub timestamp: DateTime<Utc>,
    pub actor: String,
    pub event: CatalogEvent,
}

impl EventEnvelope {
    #[must_use]
    pub fn new(revision: u64, actor: impl Into<String>, event: CatalogEvent) -> Self {
        Self {
            revision,
            timestamp: Utc::now(),
            actor: actor.into(),
            event,
        }
    }
}

/// Cloneable multi-subscriber asynchronous broadcast event bus.
#[derive(Debug, Clone)]
pub struct EventBus {
    tx: broadcast::Sender<EventEnvelope>,
}

impl EventBus {
    /// Default ring-buffer capacity for broadcast subscribers.
    pub const DEFAULT_CAPACITY: usize = 1024;

    /// Create a new event bus with the specified buffer capacity.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(16));
        Self { tx }
    }

    /// Publish an event envelope; returns the number of active subscribers notified.
    pub fn publish(&self, envelope: EventEnvelope) -> usize {
        self.tx.send(envelope).unwrap_or(0)
    }

    /// Subscribe to subsequent events on this bus.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.tx.subscribe()
    }

    /// Number of active subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(Self::DEFAULT_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn event_bus_delivers_events() {
        let bus = EventBus::default();
        let mut rx = bus.subscribe();
        let lid = LayerId::new();
        let wid = WorkspaceId::new();

        let count = bus.publish(EventEnvelope::new(
            42,
            "admin",
            CatalogEvent::FeaturesMutated {
                workspace_id: wid,
                layer_id: lid,
                affected_bbox: BBox2D::new(116.0, 39.0, 117.0, 40.0),
                crs_code: Some("EPSG:4326".to_owned()),
            },
        ));
        assert_eq!(count, 1);

        let received = rx.recv().await.unwrap();
        assert_eq!(received.revision, 42);
        assert!(matches!(
            received.event,
            CatalogEvent::FeaturesMutated { layer_id, .. } if layer_id == lid
        ));
    }

    #[test]
    fn bbox_operations() {
        let a = BBox2D::new(0.0, 0.0, 10.0, 10.0).unwrap();
        let b = BBox2D::new(5.0, 5.0, 15.0, 15.0).unwrap();
        assert!(a.intersects(&b));
        assert_eq!(a.intersection(&b), BBox2D::new(5.0, 5.0, 10.0, 10.0));
        assert_eq!(a.union(&b), BBox2D::new(0.0, 0.0, 15.0, 15.0).unwrap());
        assert!(BBox2D::new(10.0, 0.0, 5.0, 10.0).is_none());
    }
}
