//! Complete raster, vector tile, document, and feature output encoders (`ENC-01`..`ENC-20`).
//!
//! Includes:
//! - Raster images: PNG (RGBA & 8-bit quantized PNG8), JPEG, adaptive `image/vnd.jpeg-png`,
//!   lossless WebP, GIF, GeoTIFF with GeoKeys
//! - Vector tiles: Mapbox Vector Tiles (MVT) v2.1 Protobuf via `prost` with tile clipping & zigzag delta encoding
//! - Graphics & documents: SVG, minimal PDF 1.4, UTFGrid 1.3 JSON
//! - Vector data exports: streaming GeoJSON, streaming GML 2/3.1/3.2, CSV, Shapefile ZIP, FlatGeobuf
//! - Content compression helper (`gzip`)

pub mod image_enc;
pub mod mvt;
pub mod svg_pdf;
pub mod utfgrid;
pub mod vector_enc;

pub use image_enc::{
    compress_gzip, encode_geotiff, encode_gif, encode_jpeg, encode_jpeg_png_adaptive,
    encode_pixmap_for_format, encode_png8_palette, encode_png_rgba, encode_webp_lossless,
    is_pixmap_empty, is_pixmap_fully_opaque, unpremultiply_pixmap,
};
pub use mvt::{
    decode_mvt, encode_mvt_layers, MvtFeature, MvtGeomType, MvtLayer, MvtLayerInput, MvtOptions,
    MvtTile, MvtValue,
};
pub use svg_pdf::{
    encode_pdf_from_pixmap, encode_svg_from_pixmap, encode_svg_vector_layers, SvgLayerInput,
};
pub use utfgrid::{encode_utfgrid, UtfGridDocument, UtfGridOptions};
pub use vector_enc::{
    encode_csv, encode_flatgeobuf, encode_geojson, encode_gml, encode_shapefile_zip,
    write_geojson_stream, write_gml_stream, GmlVersion, VectorExportFormat,
};
