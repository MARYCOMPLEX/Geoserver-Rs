//! GDAL raster coverage adapter implementing [`gs_store_api::CoverageReader`] (`GDAL-02`).

use crate::backend::DatasetOpenSpec;
use crate::error::gdal_worker_error;
use crate::factory::GdalRasterParams;
use crate::ipc::{GdalWorkerOp, GdalWorkerPayload, WorkerProcessClient};
use crate::pool::ThreadLocalDatasetPool;
use async_trait::async_trait;
use geo_types::Coord;
use gs_kernel::{GsError, GsResult, RequestContext};
use gs_store_api::{
    CoverageMetadata, CoverageReader, DimensionSlice, OverviewPolicy, RasterPixelSample,
    RasterReadPlan, RasterTileBuffer, ResamplingMethod,
};
use std::sync::Arc;

#[derive(Debug, Clone)]
enum RasterExecutionBackend {
    InProcess(Arc<ThreadLocalDatasetPool>),
    Worker(Arc<WorkerProcessClient>),
}

/// GDAL-backed implementation of [`CoverageReader`] supporting both thread-local in-process
/// pooling (`R9`) and process-isolated worker IPC (`R12`, `GDAL-02`, `GDAL-05`).
#[derive(Debug, Clone)]
pub struct GdalCoverageReader {
    backend: RasterExecutionBackend,
    spec: DatasetOpenSpec,
    metadata: CoverageMetadata,
    default_overview_policy: OverviewPolicy,
    default_resampling: ResamplingMethod,
}

impl GdalCoverageReader {
    /// Open a GDAL raster coverage using an in-process [`ThreadLocalDatasetPool`].
    pub async fn open_in_process(
        ctx: &RequestContext,
        pool: Arc<ThreadLocalDatasetPool>,
        params: GdalRasterParams,
    ) -> GsResult<Self> {
        ctx.check_cancelled()?;
        let spec = params.to_open_spec();
        let mut metadata = pool
            .execute_blocking(ctx, spec.clone(), |ds| ds.coverage_metadata())
            .await?;
        if let Some(crs) = params.declared_crs {
            metadata.crs = crs;
        }
        Ok(Self {
            backend: RasterExecutionBackend::InProcess(pool),
            spec,
            metadata,
            default_overview_policy: params.overview_policy,
            default_resampling: params.resampling,
        })
    }

    /// Open a GDAL raster coverage via an isolated [`WorkerProcessClient`] (`GDAL-05`, `R12`).
    pub async fn open_worker(
        ctx: &RequestContext,
        worker: Arc<WorkerProcessClient>,
        params: GdalRasterParams,
    ) -> GsResult<Self> {
        ctx.check_cancelled()?;
        let spec = params.to_open_spec();
        let payload = worker
            .call(
                ctx,
                GdalWorkerOp::InspectCoverage {
                    uri: spec.uri.clone(),
                    driver: spec.driver.clone(),
                    open_options: spec.open_options.clone(),
                    subdataset: spec.subdataset.clone(),
                },
            )
            .await?;

        let mut metadata = match payload {
            GdalWorkerPayload::CoverageMetadata { metadata } => metadata,
            other => {
                return Err(gdal_worker_error(format!(
                    "unexpected worker payload for InspectCoverage: {other:?}"
                )));
            }
        };
        if let Some(crs) = params.declared_crs {
            metadata.crs = crs;
        }
        Ok(Self {
            backend: RasterExecutionBackend::Worker(worker),
            spec,
            metadata,
            default_overview_policy: params.overview_policy,
            default_resampling: params.resampling,
        })
    }

    /// Borrow the dataset open specification.
    #[must_use]
    pub const fn spec(&self) -> &DatasetOpenSpec {
        &self.spec
    }

    /// Default overview policy configured on this reader.
    #[must_use]
    pub const fn default_overview_policy(&self) -> OverviewPolicy {
        self.default_overview_policy
    }

    /// Default resampling method configured on this reader.
    #[must_use]
    pub const fn default_resampling(&self) -> ResamplingMethod {
        self.default_resampling
    }

    fn validate_plan(&self, plan: &RasterReadPlan) -> GsResult<()> {
        if plan.out_width == 0 || plan.out_height == 0 {
            return Err(GsError::invalid_param(
                "out_width/out_height",
                "output raster dimensions must be > 0",
            ));
        }
        if let Some(bands) = &plan.bands {
            if bands.is_empty() {
                return Err(GsError::invalid_param(
                    "bands",
                    "explicit band selection cannot be empty",
                ));
            }
            for &band_idx in bands {
                if band_idx >= self.metadata.bands.len() {
                    return Err(GsError::invalid_param(
                        "bands",
                        format!(
                            "band index {band_idx} exceeds available band count ({})",
                            self.metadata.bands.len()
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

#[async_trait]
impl CoverageReader for GdalCoverageReader {
    fn metadata(&self) -> &CoverageMetadata {
        &self.metadata
    }

    async fn read_window(
        &self,
        ctx: &RequestContext,
        plan: &RasterReadPlan,
    ) -> GsResult<RasterTileBuffer> {
        ctx.check_cancelled()?;
        self.validate_plan(plan)?;

        let overview_level = plan.select_overview(&self.metadata);
        match &self.backend {
            RasterExecutionBackend::InProcess(pool) => {
                let plan_owned = plan.clone();
                pool.execute_blocking(ctx, self.spec.clone(), move |ds| {
                    ds.read_raster_window(&plan_owned, overview_level)
                })
                .await
            }
            RasterExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::ReadRasterWindow {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                            subdataset: self.spec.subdataset.clone(),
                            plan: plan.clone(),
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::RasterWindow { tile } => tile.try_into_buffer(),
                    other => Err(gdal_worker_error(format!(
                        "unexpected worker payload for ReadRasterWindow: {other:?}"
                    ))),
                }
            }
        }
    }

    async fn sample_point(
        &self,
        ctx: &RequestContext,
        coord_native: Coord<f64>,
        dimensions: &DimensionSlice,
    ) -> GsResult<Option<RasterPixelSample>> {
        ctx.check_cancelled()?;
        let b = self.metadata.bounds;
        if coord_native.x < b.min_x
            || coord_native.x > b.max_x
            || coord_native.y < b.min_y
            || coord_native.y > b.max_y
        {
            return Ok(None);
        }

        match &self.backend {
            RasterExecutionBackend::InProcess(pool) => {
                let dims = dimensions.clone();
                pool.execute_blocking(ctx, self.spec.clone(), move |ds| {
                    ds.sample_raster_point(coord_native, &dims)
                })
                .await
            }
            RasterExecutionBackend::Worker(worker) => {
                let payload = worker
                    .call(
                        ctx,
                        GdalWorkerOp::SampleRasterPoint {
                            uri: self.spec.uri.clone(),
                            driver: self.spec.driver.clone(),
                            open_options: self.spec.open_options.clone(),
                            subdataset: self.spec.subdataset.clone(),
                            coord: [coord_native.x, coord_native.y],
                            dimensions: dimensions.clone(),
                        },
                    )
                    .await?;
                match payload {
                    GdalWorkerPayload::RasterPointSample { sample } => Ok(sample),
                    other => Err(gdal_worker_error(format!(
                        "unexpected worker payload for SampleRasterPoint: {other:?}"
                    ))),
                }
            }
        }
    }
}
