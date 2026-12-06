//! GeoServer-RS Coordinate Reference Systems (`gs-crs`).
//!
//! Clean-room implementation based on:
//! - OGC Topic 2 / ISO 19111 (Referencing by Coordinates)
//! - OGC Coordinate Transformation Services (OGC 01-009, WKT1)
//! - ISO 19162:2015 / ISO 19162:2019 (OGC 18-010r7, WKT2)
//! - OGC Name Type Specification (OGC 09-048r5)
//! - OGC WMS 1.1.1 §6.5.5, WMS 1.3.0 §6.7.3 & §7.2.4.6.9
//! - OGC WFS 1.1.0 §9.2, WFS 2.0.0 §7.9.2.4, WCS 2.0.1, WMTS 1.0.0, OGC API CRS
//! - OGC Symbology Encoding 1.1.0 §10.2 (0.28 mm standardized rendering pixel)

pub mod axis;
pub mod id;
pub mod registry;
pub mod scale;
pub mod transform;
pub mod types;
pub mod vertical;
pub mod wkt;

// Preserved public root exports (backwards-compatible with all workspace crates)
pub use axis::{
    from_internal_en_bbox, from_internal_en_coord, from_internal_en_geometry, swap_bbox,
    swap_coord, swap_geometry, to_internal_en_bbox, to_internal_en_coord, to_internal_en_geometry,
    AxisOrder, AxisOrderPolicy, AxisOrderRules, OgcProtocol,
};
pub use id::{CrsIdentifierFormat, CrsRef, ParsedCrsId};
pub use registry::{
    compress_registry_definitions, decompress_registry_definitions, CrsRegistry, CrsSearchFilter,
    DatumFamily, HelmertParams, Ntv2GridInfo, OfflineCrsRegistry,
};
pub use scale::{
    convert_linear_units, degrees_to_meters_at_latitude, meters_per_degree_at_latitude,
    meters_to_degrees_at_latitude, pixel_size_meters, scale_denominator_from_resolution,
    scale_denominator_ogc, scale_denominator_to_zoom, unit_to_meters_equator,
    zoom_to_scale_denominator, METERS_PER_DEGREE_EQUATOR, METERS_PER_FOOT, METERS_PER_INCH,
    METERS_PER_US_SURVEY_FOOT, OGC_STANDARD_DPI, OGC_STANDARD_PIXEL_SIZE_M,
    WGS84_EQUATORIAL_CIRCUMFERENCE_M, WGS84_SEMI_MAJOR_M,
};
pub use transform::{
    apply_domain_policy_wgs84, check_wgs84_bbox_in_domain, check_wgs84_coord_in_domain,
    normalize_longitude, round_bbox, round_coord, round_f64, round_geometry,
    split_antimeridian_bbox, split_antimeridian_linestring, CoordPrecision, CoordTransform,
    DomainCheckResult, OutOfBoundsPolicy, ProjTransform, WEB_MERCATOR_MAX_LAT,
};
pub use types::{CrsDefinition, CrsUnit};
pub use vertical::{
    classify_vertical_or_3d_epsg, is_vertical_or_3d_epsg, reject_3d_transform, validate_2d_crs_ref,
    validate_2d_proj4, validate_2d_wkt, VerticalRejectionKind,
};
pub use wkt::{
    parse_wkt, parse_wkt_to_definition, to_esri_wkt1, to_wkt1, to_wkt2, wkt_to_proj4, ParsedWktCrs,
    WktVersion,
};
