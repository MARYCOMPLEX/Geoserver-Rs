//! Core [`VectorStore`] and [`VectorTransactionalStore`] traits (`SAPI-01`, `SAPI-06`).

use crate::factory::{ConnectionTestResult, StoreCapabilities};
use crate::feature::{Feature, FeatureBatch, PropertyValue};
use crate::query::{NativeMvtRequest, VectorQuery};
use crate::schema::{FeatureSchema, FieldStats, NativeLayerMeta};
use async_trait::async_trait;
use bytes::Bytes;
use futures::stream::BoxStream;
use geo_types::Geometry;
use gs_cql2::Expr;
use gs_kernel::{BBox2D, GsResult, RequestContext};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Boxed asynchronous stream of [`FeatureBatch`] items.
pub type FeatureStream = BoxStream<'static, GsResult<FeatureBatch>>;

/// Atomic WFS-T / OGC API Features Part 4 write operation (`SAPI-06`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TransactionOp {
    Insert {
        native_name: String,
        features: Vec<Feature>,
    },
    Update {
        native_name: String,
        filter: Option<Expr>,
        properties: BTreeMap<String, PropertyValue>,
        geometry: Option<Geometry<f64>>,
    },
    Replace {
        native_name: String,
        fid: String,
        feature: Feature,
    },
    Delete {
        native_name: String,
        filter: Option<Expr>,
        fids: Vec<String>,
    },
}

/// Summary returned after committing a [`VectorTransactionalStore`] transaction.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TransactionResult {
    pub inserted_fids: Vec<String>,
    pub updated_count: u64,
    pub replaced_count: u64,
    pub deleted_count: u64,
    /// Union bounding box of all modified features for targeted tile cache invalidation.
    pub affected_bbox: Option<BBox2D>,
}

/// Optional atomic write capability implemented by writable vector stores (PostGIS, GeoPackage).
#[async_trait]
pub trait VectorTransactionalStore: Send + Sync {
    async fn execute_transaction(
        &self,
        ctx: &RequestContext,
        ops: Vec<TransactionOp>,
    ) -> GsResult<TransactionResult>;
}

/// Core streaming vector data store contract (`SAPI-01`).
#[async_trait]
pub trait VectorStore: Send + Sync + 'static {
    /// Store driver identifier (e.g. `"postgis"`, `"gpkg"`, `"shapefile"`, `"geojson"`, `"fgb"`).
    fn store_type(&self) -> &'static str;

    /// Declare supported pushdown and write capabilities (`SAPI-05`).
    fn capabilities(&self) -> StoreCapabilities;

    /// Verify connectivity and readability of the backing store (`SAPI-12`).
    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult>;

    /// Discover available native tables/layers inside this store (`SAPI-13`).
    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>>;

    /// Inspect the schema of a single native layer (`SAPI-03`).
    async fn schema(&self, ctx: &RequestContext, native_name: &str)
        -> GsResult<Arc<FeatureSchema>>;

    /// Stream features matching [`VectorQuery`] in bounded batches (`SAPI-01`, `SAPI-04`).
    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream>;

    /// Count features matching [`VectorQuery`] (`WFS resultType=hits`, `numberMatched`).
    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64>;

    /// Compute bounding box of features matching [`VectorQuery`].
    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>>;

    /// Optional field statistics for dynamic style classification (`SAPI-14`).
    async fn field_stats(
        &self,
        _ctx: &RequestContext,
        _native_name: &str,
        _field: &str,
    ) -> GsResult<Option<FieldStats>> {
        Ok(None)
    }

    /// Optional fast path emitting pre-encoded Mapbox Vector Tiles directly from the store
    /// (e.g. PostGIS `ST_AsMVT`). Returns `Ok(None)` if not supported.
    async fn native_mvt_tile(
        &self,
        _ctx: &RequestContext,
        _req: &NativeMvtRequest,
    ) -> GsResult<Option<Bytes>> {
        Ok(None)
    }

    /// Return the transactional write handle if this store supports atomic writes (`WFST-10`).
    fn transaction_cap(&self) -> Option<&dyn VectorTransactionalStore> {
        None
    }
}
