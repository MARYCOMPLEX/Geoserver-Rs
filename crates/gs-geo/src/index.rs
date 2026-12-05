//! R-tree spatial index wrapper over `rstar` (`GEO-14`).
//!
//! Provides fast STR bulk-loaded bounding-box intersection, containment, point-in-box,
//! k-nearest-neighbor, radius search, and cartographic label collision indexing.

use gs_kernel::BBox2D;
use rstar::{Envelope, PointDistance, RTree, RTreeObject, AABB};

/// A single item indexed in [`SpatialIndex<T>`] paired with its 2D bounding box (`GEO-14`).
#[derive(Debug, Clone, PartialEq)]
pub struct SpatialEntry<T> {
    pub bbox: BBox2D,
    pub item: T,
}

impl<T> SpatialEntry<T> {
    /// Create a spatial entry from a bounding box and payload.
    #[must_use]
    pub const fn new(bbox: BBox2D, item: T) -> Self {
        Self { bbox, item }
    }

    /// Create a point-sized spatial entry at `(x, y)` if coordinates are finite.
    #[must_use]
    pub fn from_point(x: f64, y: f64, item: T) -> Option<Self> {
        BBox2D::new(x, y, x, y).map(|bbox| Self { bbox, item })
    }
}

fn bbox_to_aabb(bbox: BBox2D) -> AABB<[f64; 2]> {
    AABB::from_corners([bbox.min_x, bbox.min_y], [bbox.max_x, bbox.max_y])
}

impl<T> RTreeObject for SpatialEntry<T> {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        bbox_to_aabb(self.bbox)
    }
}

impl<T> PointDistance for SpatialEntry<T> {
    fn distance_2(&self, point: &[f64; 2]) -> f64 {
        self.envelope().distance_2(point)
    }

    fn contains_point(&self, point: &[f64; 2]) -> bool {
        self.envelope().contains_point(point)
    }
}

/// Ergonomic R*-tree spatial index storing payloads `T` keyed by [`BBox2D`] (`GEO-14`).
#[derive(Debug, Clone)]
pub struct SpatialIndex<T> {
    tree: RTree<SpatialEntry<T>>,
}

impl<T> Default for SpatialIndex<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SpatialIndex<T> {
    /// Construct an empty spatial index.
    #[must_use]
    pub fn new() -> Self {
        Self { tree: RTree::new() }
    }

    /// Construct a spatially balanced R-tree via O(n log n) STR bulk loading.
    #[must_use]
    pub fn bulk_load(entries: Vec<SpatialEntry<T>>) -> Self {
        Self {
            tree: RTree::bulk_load(entries),
        }
    }

    /// Convenience bulk loader accepting `(BBox2D, T)` pairs.
    #[must_use]
    pub fn from_bboxes(items: impl IntoIterator<Item = (BBox2D, T)>) -> Self {
        let entries: Vec<SpatialEntry<T>> = items
            .into_iter()
            .map(|(bbox, item)| SpatialEntry::new(bbox, item))
            .collect();
        Self::bulk_load(entries)
    }

    /// Insert an item with its bounding box.
    pub fn insert(&mut self, bbox: BBox2D, item: T) {
        self.tree.insert(SpatialEntry::new(bbox, item));
    }

    /// Insert a point item at `(x, y)`. Returns `false` if coordinates are non-finite.
    pub fn insert_point(&mut self, x: f64, y: f64, item: T) -> bool {
        if let Some(entry) = SpatialEntry::from_point(x, y, item) {
            self.tree.insert(entry);
            true
        } else {
            false
        }
    }

    /// Number of indexed entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tree.size()
    }

    /// Returns true if the index contains zero entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }

    /// Return the combined bounding box enclosing all indexed items, or `None` if empty.
    #[must_use]
    pub fn bounds(&self) -> Option<BBox2D> {
        if self.is_empty() {
            return None;
        }
        let env = self.tree.root().envelope();
        let lo = env.lower();
        let hi = env.upper();
        BBox2D::new(lo[0], lo[1], hi[0], hi[1])
    }

    /// Find all items whose bounding boxes intersect `bbox` (inclusive of boundaries).
    #[must_use]
    pub fn query_bbox(&self, bbox: BBox2D) -> Vec<&T> {
        let env = bbox_to_aabb(bbox);
        self.tree
            .locate_in_envelope_intersecting(env)
            .map(|e| &e.item)
            .collect()
    }

    /// Find all `(BBox2D, &T)` entries whose bounding boxes intersect `bbox`.
    #[must_use]
    pub fn query_bbox_entries(&self, bbox: BBox2D) -> Vec<&SpatialEntry<T>> {
        let env = bbox_to_aabb(bbox);
        self.tree.locate_in_envelope_intersecting(env).collect()
    }

    /// Find all items whose bounding boxes are completely contained inside `bbox`.
    #[must_use]
    pub fn query_contained_in(&self, bbox: BBox2D) -> Vec<&T> {
        let env = bbox_to_aabb(bbox);
        self.tree
            .locate_in_envelope(env)
            .map(|e| &e.item)
            .collect()
    }

    /// Find all items whose bounding box contains `(x, y)`.
    #[must_use]
    pub fn query_point(&self, x: f64, y: f64) -> Vec<&T> {
        if !x.is_finite() || !y.is_finite() {
            return Vec::new();
        }
        self.tree
            .locate_all_at_point([x, y])
            .map(|e| &e.item)
            .collect()
    }

    /// Returns true if any indexed bounding box intersects `bbox`.
    #[must_use]
    pub fn intersects_any(&self, bbox: BBox2D) -> bool {
        let env = bbox_to_aabb(bbox);
        self.tree.locate_in_envelope_intersecting(env).next().is_some()
    }

    /// Return the nearest neighbor to `(x, y)` by minimum Euclidean distance to entry bbox.
    #[must_use]
    pub fn nearest_neighbor(&self, x: f64, y: f64) -> Option<&T> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        self.tree.nearest_neighbor([x, y]).map(|e| &e.item)
    }

    /// Return up to `k` nearest neighbors to `(x, y)` ordered by increasing distance.
    #[must_use]
    pub fn nearest_k(&self, x: f64, y: f64, k: usize) -> Vec<&T> {
        if !x.is_finite() || !y.is_finite() || k == 0 {
            return Vec::new();
        }
        self.tree
            .nearest_neighbor_iter([x, y])
            .take(k)
            .map(|e| &e.item)
            .collect()
    }

    /// Return all items within Euclidean `max_distance` of `(x, y)`.
    #[must_use]
    pub fn within_distance(&self, x: f64, y: f64, max_distance: f64) -> Vec<&T> {
        if !x.is_finite() || !y.is_finite() || !max_distance.is_finite() || max_distance < 0.0 {
            return Vec::new();
        }
        let max_dist_sq = max_distance * max_distance;
        self.tree
            .locate_within_distance([x, y], max_dist_sq)
            .map(|e| &e.item)
            .collect()
    }

    /// Iterate over all indexed entries.
    pub fn iter(&self) -> impl Iterator<Item = &SpatialEntry<T>> {
        self.tree.iter()
    }

    /// Remove all entries matching a predicate, returning how many were removed.
    pub fn retain_entries(&mut self, mut predicate: impl FnMut(&SpatialEntry<T>) -> bool) -> usize
    where
        T: PartialEq,
    {
        let before = self.len();
        let kept: Vec<SpatialEntry<T>> = self
            .tree
            .drain()
            .filter(|e| predicate(e))
            .collect();
        let after = kept.len();
        self.tree = RTree::bulk_load(kept);
        before.saturating_sub(after)
    }

    /// Clear all entries from the index.
    pub fn clear(&mut self) {
        self.tree = RTree::new();
    }
}

/// Fast R-tree collision detector for cartographic label placement (`LBL-08`, `GEO-14`).
#[derive(Debug, Clone, Default)]
pub struct LabelCollisionIndex {
    index: SpatialIndex<()>,
}

impl LabelCollisionIndex {
    /// Create an empty collision index.
    #[must_use]
    pub fn new() -> Self {
        Self {
            index: SpatialIndex::new(),
        }
    }

    /// Attempt to reserve `bbox` (expanded by optional `padding`).
    ///
    /// Returns `true` and inserts the box if no previously placed label overlaps it;
    /// returns `false` without mutating the index on collision.
    pub fn try_place(&mut self, bbox: BBox2D, padding: f64) -> bool {
        let padded = bbox.expand_by(padding.max(0.0));
        if self.index.intersects_any(padded) {
            false
        } else {
            self.index.insert(padded, ());
            true
        }
    }

    /// Number of placed labels currently tracked.
    #[must_use]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// Returns true if no labels have been placed yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Remove all placed label boxes.
    pub fn clear(&mut self) {
        self.index.clear();
    }
}
