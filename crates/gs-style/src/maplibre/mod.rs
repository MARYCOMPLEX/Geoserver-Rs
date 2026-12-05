//! Clean-room MapLibre Style Specification v8 JSON compiler, expression engine,
//! and local offline URL rewriter (`MBS-01`..`MBS-08`).

pub mod expr;
pub mod parser;
pub mod rewrite;
pub mod writer;

pub use expr::{
    emit_maplibre_expr, emit_maplibre_filter, parse_maplibre_expr, parse_maplibre_filter,
};
pub use parser::{parse_maplibre, parse_maplibre_with_scale_config, MAX_MAPLIBRE_STYLE_BYTES};
pub use rewrite::{rewrite_maplibre_urls, MapLibreRewriteConfig, TileUrlProtocol};
pub use writer::{emit_maplibre, emit_maplibre_with_options, MapLibreEmitOptions};
