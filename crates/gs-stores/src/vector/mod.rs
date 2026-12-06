//! Pure-Rust vector data store drivers (`VEC-01`..`VEC-27`).

pub mod csv_store;
pub mod flatgeobuf_store;
pub mod geojson;
pub mod geopackage;
pub mod geoparquet;
pub mod memory;
pub mod postgis;
pub mod shapefile_store;

pub use csv_store::{CsvStoreFactory, CsvStoreOptions, CsvVectorStore};
pub use flatgeobuf_store::{write_features_to_fgb, FlatGeobufStore, FlatGeobufStoreFactory};
pub use geojson::{GeoJsonStore, GeoJsonStoreFactory};
pub use geopackage::{GeoPackageStore, GeoPackageStoreFactory};
pub use geoparquet::{
    build_minimal_geoparquet_bytes, parse_parquet_footer, GeoParquetColumnMeta, GeoParquetMetadata,
    GeoParquetStore, GeoParquetStoreFactory, ParquetFooterSummary,
};
pub use memory::{MemoryStoreFactory, MemoryVectorStore};
pub use postgis::{
    build_postgis_mvt_sql, build_postgis_select_sql, compile_sql_view, BoundSqlParam,
    BuiltPostGisQuery, PostGisConfig, PostGisPoolManager, PostGisStore, PostGisStoreFactory,
    SqlViewDefinition, SqlViewParamSpec, SqlViewParamType,
};
pub use shapefile_store::{ShapefileStore, ShapefileStoreFactory};
