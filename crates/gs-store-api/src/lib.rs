//! GeoServer-RS Core Data Store Contracts (`gs-store-api`).
//!
//! Clean-room trait and DTO boundary decoupling vector, raster, mosaic, cascading,
//! and pre-tiled storage drivers from catalog, security ACL, rendering, and OGC protocols.

pub mod factory;
pub mod feature;
pub mod query;
pub mod raster;
pub mod schema;
pub mod tile;
pub mod vector;

pub use factory::{
    ConnectionTestResult, JsonSchemaParamBuilder, ParamFieldDescriptor, StoreCapabilities,
    StoreFactory, StoreFactoryDescriptor, StoreFactoryRegistry, StoreHandle, StoreKind,
};
pub use feature::{Feature, FeatureBatch, PropertyValue};
pub use query::{
    DimensionDomain, DimensionSlice, DimensionValue, NativeMvtRequest, QueryHints, SortDirection,
    SortSpec, VectorQuery,
};
pub use raster::{
    BandMetadata, ColorInterpretation, CoverageMetadata, CoverageReader, OverviewMeta,
    OverviewPolicy, RasterDataType, RasterPixelSample, RasterReadPlan, RasterSampleData,
    RasterTileBuffer, ResamplingMethod,
};
pub use schema::{FeatureSchema, FieldDef, FieldStats, FieldType, NativeLayerMeta};
pub use tile::{TileCoord, TileFormat, TileSource, TileSourceMetadata};
pub use vector::{
    FeatureStream, TransactionOp, TransactionResult, VectorStore, VectorTransactionalStore,
};

#[cfg(test)]
mod tests {
    use super::*;
    use gs_cql2::{BinaryOp, Expr, Literal};
    use gs_crs::CrsRef;
    use gs_geo::GeometryType;
    use gs_kernel::BBox2D;

    #[test]
    fn schema_projection_and_query_rewriting() {
        let schema = FeatureSchema::new(
            "cities",
            vec![
                FieldDef::new("id", FieldType::Int64).not_null(),
                FieldDef::new("name", FieldType::String),
                FieldDef::new("secret_note", FieldType::String),
                FieldDef::geometry("geom", GeometryType::Point, Some(4326)),
            ],
        );
        assert_eq!(schema.geometry_column.as_deref(), Some("geom"));
        assert_eq!(schema.native_crs, Some(CrsRef::epsg(4326)));

        let projected = schema.project(&["name".into()], true);
        assert_eq!(projected.fields.len(), 2);
        assert!(projected.field("secret_note").is_none());
        assert!(projected.field("geom").is_some());

        let mut query = VectorQuery::new("cities")
            .with_bbox(
                BBox2D::new(100.0, 20.0, 125.0, 45.0).unwrap(),
                Some(CrsRef::epsg(4326)),
            )
            .with_filter(Expr::Binary {
                op: BinaryOp::Gt,
                left: Box::new(Expr::Property("pop".into())),
                right: Box::new(Expr::Literal(Literal::Int(100_000))),
            });

        query.and_filter(Expr::Binary {
            op: BinaryOp::Eq,
            left: Box::new(Expr::Property("country".into())),
            right: Box::new(Expr::Literal(Literal::String("CN".into()))),
        });
        assert!(matches!(
            query.filter,
            Some(Expr::Binary {
                op: BinaryOp::And,
                ..
            })
        ));

        query.restrict_properties(&["name".into()]);
        assert_eq!(query.properties, Some(vec!["name".into()]));

        assert!(query.intersect_bbox(BBox2D::new(110.0, 30.0, 120.0, 40.0).unwrap()));
        assert_eq!(query.bbox, BBox2D::new(110.0, 30.0, 120.0, 40.0));
        assert!(!query.intersect_bbox(BBox2D::new(0.0, 0.0, 10.0, 10.0).unwrap()));
    }

    #[test]
    fn raster_overview_selection_and_sampling() {
        let meta = CoverageMetadata {
            native_name: "dem_cog".into(),
            crs: CrsRef::epsg(3857),
            bounds: BBox2D::new(0.0, 0.0, 1024.0, 1024.0).unwrap(),
            width: 1024,
            height: 1024,
            pixel_size_x: 1.0,
            pixel_size_y: 1.0,
            bands: vec![BandMetadata {
                index: 0,
                name: "elevation".into(),
                data_type: RasterDataType::Float32,
                nodata: Some(-9999.0),
                scale: None,
                offset: None,
                color_interpretation: ColorInterpretation::GrayIndex,
                min_value: Some(0.0),
                max_value: Some(8848.0),
                has_rat: false,
            }],
            overviews: vec![
                OverviewMeta {
                    level: 1,
                    width: 512,
                    height: 512,
                    res_x: 2.0,
                    res_y: 2.0,
                },
                OverviewMeta {
                    level: 2,
                    width: 256,
                    height: 256,
                    res_x: 4.0,
                    res_y: 4.0,
                },
            ],
            has_internal_mask: false,
            dimensions: Vec::new(),
            metadata_tags: Default::default(),
        };

        let plan = RasterReadPlan {
            bbox: meta.bounds,
            target_crs: None,
            out_width: 256,
            out_height: 256,
            bands: Some(vec![0]),
            overview_policy: OverviewPolicy::Auto,
            resampling: ResamplingMethod::Bilinear,
            dimensions: DimensionSlice::default(),
            acl_clip_geometry: None,
        };
        assert_eq!(plan.select_overview(&meta), Some(2));

        let buf = RasterTileBuffer {
            width: 2,
            height: 2,
            band_count: 1,
            bounds: meta.bounds,
            crs: meta.crs,
            nodata: vec![Some(-9999.0)],
            data: RasterSampleData::F32(vec![100.5, -9999.0, 200.0, 300.0]),
            alpha_mask: Some(vec![255, 255, 0, 255]),
        };
        assert_eq!(buf.sample_as_f64(0, 0, 0), Some(100.5));
        assert_eq!(buf.sample_as_f64(0, 1, 0), None); // NoData
        assert_eq!(buf.sample_as_f64(0, 0, 1), None); // Masked by alpha_mask == 0
        assert_eq!(buf.sample_as_f64(0, 1, 1), Some(300.0));
    }

    #[test]
    fn json_schema_builder_and_tile_coord_flip() {
        let (schema, secrets) = JsonSchemaParamBuilder::new("PostGIS Connection")
            .field(ParamFieldDescriptor {
                name: "host".into(),
                title: "Host".into(),
                description: "Database hostname".into(),
                json_type: "string".into(),
                required: true,
                secret: false,
                default_value: Some(serde_json::json!("localhost")),
                enum_values: Vec::new(),
            })
            .field(ParamFieldDescriptor {
                name: "password".into(),
                title: "Password".into(),
                description: "Database password".into(),
                json_type: "string".into(),
                required: true,
                secret: true,
                default_value: None,
                enum_values: Vec::new(),
            })
            .build();
        assert_eq!(secrets, vec!["password"]);
        assert_eq!(schema["properties"]["password"]["writeOnly"], true);

        let xyz = TileCoord::new(2, 1, 0);
        let tms = xyz.flip_y();
        assert_eq!(tms, TileCoord::new(2, 1, 3));
        assert_eq!(tms.flip_y(), xyz);
    }
}
