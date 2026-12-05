//! GeoServer-RS Geometry & Spatial Operators (`gs-geo`).
//!
//! Clean-room implementation based on:
//! - OGC Simple Feature Access - Part 1: Common Architecture (ISO 19125-1)
//! - ISO/IEC 13249-3 (SQL/MM Spatial) WKB Z/M/ZM and curve geometry definitions
//! - PostGIS EWKB / EWKT & TWKB v1 binary wire specifications
//! - IETF RFC 7946 (The GeoJSON Format)
//! - OGC GML 2.1.2, 3.1.1, and 3.2.1 (ISO 19136) geometry encodings
//! - Karney (2013) WGS84 geodesic area & length and Garcia-Castellanos & Lombardo (2007) Polylabel

pub mod curve;
pub mod geojson_codec;
pub mod gml;
pub mod guard;
pub mod index;
pub mod label;
pub mod measure;
pub mod model;
pub mod ops;
pub mod overlay;
pub mod transform;
pub mod validate;
pub mod wkb;
pub mod wkt_codec;

pub use geo;
pub use geo_types;
pub use rstar;

// GEO-01: Unified geometry model & Z/M retention
pub use model::{
    bbox_to_polygon, check_finite_coords, empty_point, geometry_bbox, geometry_depth,
    geometry_vertex_count, is_empty_point, is_geometry_empty, normalize_ogc_geometry,
    CoordDimension, CoordZm, GeometryType, GsGeometry, ZmRetentionPolicy,
};

// GEO-02: WKB / EWKB / GeoPackage Binary / TWKB codecs
pub use wkb::{
    from_ewkb_hex, from_gpkg_binary, from_gpkg_binary_with_limits, from_twkb, from_twkb_gs,
    from_twkb_with_limits, from_wkb, from_wkb_gs, from_wkb_with_limits, to_ewkb, to_ewkb_gs,
    to_ewkb_hex, to_gpkg_binary, to_twkb, to_twkb_gs, to_wkb, to_wkb_gs, ByteOrder,
    TwkbWriteOptions, WkbFlavor, WkbWriteOptions,
};

// GEO-03: WKT / EWKT codec
pub use wkt_codec::{from_wkt, from_wkt_gs, from_wkt_with_limits, to_ewkt, to_wkt, to_wkt_gs};

// GEO-04: GeoJSON geometry codec
pub use geojson_codec::{
    from_geojson, from_geojson_gs, from_geojson_value, from_geojson_with_limits, to_geojson,
    to_geojson_gs, to_geojson_value, GeoJsonWriteOptions,
};

// GEO-05: GML 2 / 3.1 / 3.2 geometry codec
pub use gml::{
    from_gml, from_gml_gs, from_gml_with_options, parse_srid_from_srs_name, to_gml, to_gml_gs,
    GmlReadOptions, GmlVersion, GmlWriteOptions, GML_2_31_NS, GML_32_NS,
};

// GEO-06: Validity check & self-intersection repair
pub use validate::{is_valid_geometry, repair_geometry, validate_geometry, ValidationReport};

// GEO-07 & GEO-10 & SpatialOps trait
pub use ops::{
    buffer_with_options, simplify_preserve_topology, simplify_rdp, BufferCapStyle, BufferJoinStyle,
    BufferOptions, DefaultSpatialOps, SpatialOps,
};

// GEO-08 & GEO-09: Clipping & Boolean operations (`i_overlay`)
pub use overlay::{
    boolean_difference, boolean_intersect, boolean_sym_difference, boolean_union, clip_to_bbox,
    clip_to_multipolygon, clip_to_polygon, clip_to_tile, unary_union_geometries,
};

// GEO-11: Label anchors (centroid, interior point, Polylabel)
pub use label::{centroid, interior_point, label_anchor, polylabel, polylabel_polygon};

// GEO-12: Planar & WGS84 ellipsoidal area / length / perimeter / distance
pub use measure::{
    ellipsoidal_area, ellipsoidal_length, ellipsoidal_perimeter, ellipsoidal_point_distance,
    planar_area, planar_length, planar_perimeter, planar_point_distance, planar_signed_area,
};

// GEO-13: Batch coordinate transformation & affine helpers
pub use transform::{
    rotate_geometry_degrees, round_coordinates, scale_geometry, swap_xy, swap_xy_in_place,
    transform_geometry, transform_geometry_batch, transform_gs_geometry,
    transform_gs_geometry_batch, translate_geometry,
};

// GEO-14: R-tree spatial index
pub use index::{LabelCollisionIndex, SpatialEntry, SpatialIndex};

// GEO-15: Curved geometry linearization
pub use curve::{
    linearize_arc, linearize_circular_string, linearize_compound_curve, linearize_curve_polygon,
    linearize_curved_geometry, parse_and_linearize_curved_wkt, parse_curved_wkt, CircularString,
    CompoundCurve, CurveComponent, CurvePolygon, CurvedGeometry, LinearizationOptions, MultiCurve,
    MultiSurface,
};

// GEO-16: Oversized geometry guardrails & chunked subdivision
pub use guard::{
    check_encoded_size, check_geometry_limits, explode_geometry, measure_geometry_stats,
    process_in_chunks, subdivide_geometry, GeometryLimits, GeometryStats,
};
