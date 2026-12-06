//! OGR vector adapter implementing [`gs_store_api::VectorStore`] (`GDAL-03`).

use crate::backend::DatasetOpenSpec;
use crate::error::gdal_worker_error;
use crate::factory::{store_types, OgrVectorParams};
use crate::ipc::{GdalWorkerOp, GdalWorkerPayload, WorkerProcessClient};
use crate::pool::ThreadLocalDatasetPool;
use async_trait::async_trait;
use futures::stream;
use gs_kernel::{BBox2D, GsError, GsResult, RequestContext};
use gs_store_api::{
    ConnectionTestResult, Feature, FeatureBatch, FeatureSchema, FeatureStream, FieldStats,
    NativeLayerMeta, StoreCapabilities, StoreKind, VectorQuery, VectorStore,
};
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone)]
enum VectorExecutionBackend {
    InProcess(Arc<ThreadLocalDatasetPool>),
    Worker(Arc<WorkerProcessClient>),
}

/// OGR-backed implementation of [`VectorStore`] supporting both thread-local in-process
/// pooling (`R9`) and process-isolated worker IPC (`R12`, `GDAL-03`, `GDAL-05`).
#[derive(Debug, Clone)]
pub struct OgrVectorStore {
    backend: VectorExecutionBackend,
    spec: DatasetOpenSpec,
    restricted_layer: Option<String>,
    sql_dialect: String,
    charset: Option<String>,
}

impl OgrVectorStore {
    /// Open an OGR vector store backed by an in-process [`ThreadLocalDatasetPool`].
    pub async fn open_in_process(
        ctx: &RequestContext,
        pool: Arc<ThreadLocalDatasetPool>,
        params: OgrVectorParams,
    ) -> GsResult<Self> {
        ctx.check_cancelled()?;
        let spec = params.to_open_spec();
        let restricted = params.layer.clone();
        // Verify readability & optional restricted layer existence upfront.
        let layers = pool
            .execute_blocking(ctx, spec.clone(), |ds| ds.list_vector_layers())
            .await?;
        if let Some(wanted) = restricted
            .as_deref()
            .filter(|w| !layers.iter().any(|l| l.native_name == *w))
        {
            return Err(GsError::not_found("ogr_layer", wanted));
        }
        Ok(Self {
            backend: VectorExecutionBackend::InProcess(pool),
            spec,
            restricted_layer: restricted,
            sql_dialect: params.sql_dialect,
            charset: params.charset,
        })
    }

    /// Open an OGR vector store via an isolated [`WorkerProcessClient`] (`GDAL-05`, `R12`).
    pub async fn open_worker(
        ctx: &RequestContext,
        worker: Arc<WorkerProcessClient>,
        params: OgrVectorParams,
    ) -> GsResult<Self> {
        ctx.check_cancelled()?;
        let spec = params.to_open_spec();
        let restricted = params.layer.clone();
        let payload = worker
            .call(
                ctx,
                GdalWorkerOp::ListVectorLayers {
                    uri: spec.uri.clone(),
                    driver: spec.driver.clone(),
                    open_options: spec.open_options.clone(),
                },
            )
            .await?;
        let layers = match payload {
            GdalWorkerPayload::VectorLayers { layers } => layers,
            other => {
                return Err(gdal_worker_error(format!(
                    "unexpected worker payload for ListVectorLayers: {other:?}"
                )));
            }
        };
        if let Some(wanted) = restricted
            .as_deref()
            .filter(|w| !layers.iter().any(|l| l.native_name == *w))
        {
            return Err(GsError::not_found("ogr_layer", wanted));
        }
        Ok(Self {
            backend: VectorExecutionBackend::Worker(worker),
            spec,
            restricted_layer: restricted,
            sql_dialect: params.sql_dialect,
            charset: params.charset,
        })
    }

    /// Borrow the underlying open specification.
    #[must_use]
    pub const fn spec(&self) -> &DatasetOpenSpec {
        &self.spec
    }

    /// Configured OGR SQL dialect (`OGRSQL` or `SQLITE`).
    #[must_use]
    pub fn sql_dialect(&self) -> &str {
        &self.sql_dialect
    }

    /// Optional character set hint configured for legacy OGR encodings.
    #[must_use]
    pub fn charset(&self) -> Option<&str> {
        self.charset.as_deref()
    }

    fn enforce_layer_scope(&self, native_name: &str) -> GsResult<()> {
        if self
            .restricted_layer
            .as_deref()
            .is_some_and(|allowed| allowed != native_name)
        {
            return Err(GsError::not_found("ogr_layer", native_name));
        }
        Ok(())
    }
}

/// Apply property projection, geometry inclusion, offset, and limit consistently on vector rows.
fn project_and_slice_features(
    schema: &FeatureSchema,
    features: Vec<Feature>,
    query: &VectorQuery,
) -> (Arc<FeatureSchema>, Vec<Feature>) {
    let out_schema = match &query.properties {
        Some(allowed) => Arc::new(schema.project(allowed, query.include_geometry)),
        None if !query.include_geometry => {
            let non_geom: Vec<String> = schema
                .fields
                .iter()
                .filter(|f| !f.field_type.is_geometry())
                .map(|f| f.name.clone())
                .collect();
            Arc::new(schema.project(&non_geom, false))
        }
        None => Arc::new(schema.clone()),
    };

    let offset = query.offset.unwrap_or(0) as usize;
    let iter = features.into_iter().skip(offset);
    let sliced: Vec<Feature> = match query.limit {
        Some(limit) => iter.take(limit as usize).collect(),
        None => iter.collect(),
    };

    let projected = sliced
        .into_iter()
        .map(|mut feat| {
            if let Some(allowed) = &query.properties {
                feat.retain_properties(allowed);
            }
            if !query.include_geometry {
                feat.geometry = None;
            }
            feat
        })
        .collect();

    (out_schema, projected)
}

#[async_trait]
impl VectorStore for OgrVectorStore {
    fn store_type(&self) -> &'static str {
        store_types::OGR_VECTOR
    }

    fn capabilities(&self) -> StoreCapabilities {
        StoreCapabilities {
            filter_pushdown: true,
            spatial_filter_pushdown: true,
            sort_pushdown: false,
            pagination_pushdown: true,
            fast_count: true,
            simplify_pushdown: false,
            native_mvt: false,
            // Read-only per WFST-10 / R5 (atomic WFS-T is restricted to PostGIS/GeoPackage).
            transactions: false,
            sql_views: false,
            raster_overviews: false,
            dimensions: false,
        }
    }

    async fn test_connection(&self, ctx: &RequestContext) -> GsResult<ConnectionTestResult> {
        ctx.check_cancelled()?;
        let started = Instant::now();
        match &self.backend {
            VectorExecutionBackend::InProcess(pool) => {
                let layers = self.list_native_layers(ctx).await?;
                Ok(ConnectionTestResult {
                    ok: true,
                    latency_ms: started.elapsed().as_millis() as u64,
                    server_version: Some(pool.backend().gdal_version()),
                    message: format!("OGR dataset '{}' accessible", self.spec.uri),
                    native_layer_count: Some(layers.len()),
                })
            }
            VectorExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::TestConnection {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                            kind: StoreKind::Vector,
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::ConnectionTest { result } => Ok(result),
                    other => Err(gdal_worker_error(format!(
                        "unexpected worker payload for TestConnection: {other:?}"
                    ))),
                }
            }
        }
    }

    async fn list_native_layers(&self, ctx: &RequestContext) -> GsResult<Vec<NativeLayerMeta>> {
        ctx.check_cancelled()?;
        let layers = match &self.backend {
            VectorExecutionBackend::InProcess(pool) => {
                pool.execute_blocking(ctx, self.spec.clone(), |ds| ds.list_vector_layers())
                    .await?
            }
            VectorExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::ListVectorLayers {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::VectorLayers { layers } => layers,
                    other => {
                        return Err(gdal_worker_error(format!(
                            "unexpected worker payload for ListVectorLayers: {other:?}"
                        )));
                    }
                }
            }
        };
        Ok(match &self.restricted_layer {
            Some(wanted) => layers
                .into_iter()
                .filter(|l| l.native_name == *wanted)
                .collect(),
            None => layers,
        })
    }

    async fn schema(
        &self,
        ctx: &RequestContext,
        native_name: &str,
    ) -> GsResult<Arc<FeatureSchema>> {
        ctx.check_cancelled()?;
        self.enforce_layer_scope(native_name)?;
        match &self.backend {
            VectorExecutionBackend::InProcess(pool) => {
                let layer = native_name.to_owned();
                let schema = pool
                    .execute_blocking(ctx, self.spec.clone(), move |ds| {
                        ds.vector_layer_schema(&layer)
                    })
                    .await?;
                Ok(Arc::new(schema))
            }
            VectorExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::DescribeVectorSchema {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                            layer_name: native_name.to_owned(),
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::VectorSchema { schema } => Ok(Arc::new(schema)),
                    other => Err(gdal_worker_error(format!(
                        "unexpected worker payload for DescribeVectorSchema: {other:?}"
                    ))),
                }
            }
        }
    }

    async fn query_features(
        &self,
        ctx: &RequestContext,
        query: &VectorQuery,
    ) -> GsResult<FeatureStream> {
        ctx.check_cancelled()?;
        self.enforce_layer_scope(&query.native_name)?;

        let (schema, raw_features) = match &self.backend {
            VectorExecutionBackend::InProcess(pool) => {
                let q = query.clone();
                pool.execute_blocking(ctx, self.spec.clone(), move |ds| {
                    let schema = ds.vector_layer_schema(&q.native_name)?;
                    let features = ds.read_vector_features(&q)?;
                    Ok((schema, features))
                })
                .await?
            }
            VectorExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::QueryVectorFeatures {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                            query: query.clone(),
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::VectorFeatures {
                        schema, features, ..
                    } => (schema, features),
                    other => {
                        return Err(gdal_worker_error(format!(
                            "unexpected worker payload for QueryVectorFeatures: {other:?}"
                        )));
                    }
                }
            }
        };

        let (projected_schema, features) = project_and_slice_features(&schema, raw_features, query);
        let batch_size = query.hints.batch_size.max(1);
        let cancel_token = ctx.cancel_token.clone();

        let mut chunks: Vec<Vec<Feature>> = Vec::new();
        let mut iter = features.into_iter();
        loop {
            let chunk: Vec<Feature> = iter.by_ref().take(batch_size).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(chunk);
        }

        let batches = chunks.into_iter().map(move |chunk| {
            if cancel_token.is_cancelled() {
                Err(GsError::Cancelled)
            } else {
                Ok(FeatureBatch::new(Arc::clone(&projected_schema), chunk))
            }
        });

        Ok(Box::pin(stream::iter(batches)))
    }

    async fn count_features(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<u64> {
        ctx.check_cancelled()?;
        self.enforce_layer_scope(&query.native_name)?;
        match &self.backend {
            VectorExecutionBackend::InProcess(pool) => {
                let q = query.clone();
                pool.execute_blocking(ctx, self.spec.clone(), move |ds| {
                    ds.count_vector_features(&q)
                })
                .await
            }
            VectorExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::CountVectorFeatures {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                            query: query.clone(),
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::VectorCount { count } => Ok(count),
                    other => Err(gdal_worker_error(format!(
                        "unexpected worker payload for CountVectorFeatures: {other:?}"
                    ))),
                }
            }
        }
    }

    async fn bounds(&self, ctx: &RequestContext, query: &VectorQuery) -> GsResult<Option<BBox2D>> {
        ctx.check_cancelled()?;
        self.enforce_layer_scope(&query.native_name)?;
        match &self.backend {
            VectorExecutionBackend::InProcess(pool) => {
                let q = query.clone();
                pool.execute_blocking(ctx, self.spec.clone(), move |ds| ds.vector_bounds(&q))
                    .await
            }
            VectorExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::VectorBounds {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                            query: query.clone(),
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::VectorBounds { bbox } => Ok(bbox),
                    other => Err(gdal_worker_error(format!(
                        "unexpected worker payload for VectorBounds: {other:?}"
                    ))),
                }
            }
        }
    }

    async fn field_stats(
        &self,
        ctx: &RequestContext,
        native_name: &str,
        field: &str,
    ) -> GsResult<Option<FieldStats>> {
        ctx.check_cancelled()?;
        self.enforce_layer_scope(native_name)?;
        match &self.backend {
            VectorExecutionBackend::InProcess(pool) => {
                let layer = native_name.to_owned();
                let col = field.to_owned();
                pool.execute_blocking(ctx, self.spec.clone(), move |ds| {
                    ds.field_stats(&layer, &col)
                })
                .await
            }
            VectorExecutionBackend::Worker(_) => Ok(None),
        }
    }
}
