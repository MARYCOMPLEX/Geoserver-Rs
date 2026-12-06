//! Clean-room parser for legacy GeoServer styles (`MIG-03`, `LIC-17`).
//!
//! Public format basis (`LIC-17`, Decision `D-11`, `Apache-2.0 OR MIT`):
//! - Documented GeoServer `styles/<name>.xml` and `workspaces/<ws>/styles/<name>.xml` descriptors
//!   (`<style>` with `<id>`, `<name>`, `<format>`, `<languageVersion>`, `<filename>`, `<legend>`).
//! - Companion style bodies:
//!   - OGC SLD 1.0 (`02-070`) & SE/SLD 1.1 (`05-077r4` / `05-078r4`) `.sld` XML files.
//!   - MapLibre / MBStyle v8 `.json` files.
//!   - Best-effort detection and conversion diagnostics for GeoServer CSS (`.css`) and YSLD
//!     (`.ysld` / `.yaml`) files, always emitting structured warnings in the migration report (`MIG-03`).

use crate::xml_util::{
    parse_xml_file, parse_xml_str, read_bounded_utf8, relative_display, safe_join_within, XmlNode,
};
use crate::{MigrationFinding, MigrationSeverity};
use gs_catalog::StyleInfo;
use gs_kernel::WorkspaceId;
use gs_style::{StyleCompiler, StyleFormat, UnifiedStyleCompiler};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Detected legacy style source kind before conversion to GeoServer-RS [`StyleInfo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyStyleFormat {
    Sld10,
    Sld11,
    MaplibreJson,
    Css,
    Ysld,
    Unknown,
}

/// Companion external graphic asset (e.g. `.svg`, `.png`) discovered under a legacy `styles/` tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigratedStyleAsset {
    pub source_path: PathBuf,
    /// Relative path inside the source `styles/` directory (POSIX `/` separators).
    pub relative_path: String,
    pub workspace_name: Option<String>,
}

/// Discover companion style graphic assets (`.svg`, `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`)
/// inside `styles_dir` so they can be copied into the target `data_dir/styles/` directory.
#[must_use]
pub fn discover_style_assets(
    styles_dir: &Path,
    workspace_name: Option<&str>,
) -> Vec<MigratedStyleAsset> {
    if !styles_dir.is_dir() {
        return Vec::new();
    }
    let mut assets = Vec::new();
    collect_style_assets_rec(styles_dir, styles_dir, workspace_name, &mut assets);
    assets.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    assets
}

fn collect_style_assets_rec(
    root: &Path,
    current: &Path,
    workspace_name: Option<&str>,
    out: &mut Vec<MigratedStyleAsset>,
) {
    let Ok(entries) = std::fs::read_dir(current) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_style_assets_rec(root, &p, workspace_name, out);
        } else if p.is_file() {
            let is_graphic = p
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .is_some_and(|ext| {
                    matches!(
                        ext.as_str(),
                        "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp"
                    )
                });
            if is_graphic {
                if let Ok(rel) = p.strip_prefix(root) {
                    let rel_posix = rel.to_string_lossy().replace('\\', "/");
                    out.push(MigratedStyleAsset {
                        source_path: p,
                        relative_path: rel_posix,
                        workspace_name: workspace_name.map(str::to_owned),
                    });
                }
            }
        }
    }
}

/// Intermediate record coupling a migrated [`StyleInfo`] with its legacy XML ID for layer binding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MigratedStyle {
    pub legacy_id: Option<String>,
    pub legacy_format: LegacyStyleFormat,
    pub source_filename: Option<String>,
    pub vendor_options_detected: Vec<String>,
    pub has_rendering_transformation: bool,
    pub style: StyleInfo,
}

/// Scan and parse all `*.xml` style descriptors in `styles_dir` (global or workspace-scoped).
pub fn parse_styles_in_dir(
    data_dir: &Path,
    styles_dir: &Path,
    workspace_id: Option<WorkspaceId>,
    workspace_name: Option<&str>,
    findings: &mut Vec<MigrationFinding>,
) -> Vec<MigratedStyle> {
    if !styles_dir.is_dir() {
        return Vec::new();
    }

    let mut xml_files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(styles_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
            {
                xml_files.push(p);
            }
        }
    }
    xml_files.sort();

    let mut styles = Vec::new();
    for xml_path in xml_files {
        if let Some(migrated) = parse_single_style(
            data_dir,
            styles_dir,
            &xml_path,
            workspace_id,
            workspace_name,
            findings,
        ) {
            styles.push(migrated);
        }
    }
    styles
}

fn parse_single_style(
    data_dir: &Path,
    styles_dir: &Path,
    xml_path: &Path,
    workspace_id: Option<WorkspaceId>,
    workspace_name: Option<&str>,
    findings: &mut Vec<MigrationFinding>,
) -> Option<MigratedStyle> {
    let rel_xml = relative_display(data_dir, xml_path);
    let root = match parse_xml_file(xml_path) {
        Ok(n) => n,
        Err(err) => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Error,
                source_path: rel_xml,
                entity: "style".to_owned(),
                message: format!("failed to parse style descriptor XML: {err}"),
            });
            return None;
        }
    };
    if root.name != "style" {
        return None;
    }

    let legacy_id = root.child_text("id");
    let stem = xml_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unnamed_style")
        .to_owned();
    let name = root.child_text("name").unwrap_or(stem);
    let entity = match workspace_name {
        Some(ws) => format!("style:{ws}/{name}"),
        None => format!("style:{name}"),
    };

    let declared_format = root
        .child_text("format")
        .unwrap_or_else(|| "sld".to_owned())
        .to_ascii_lowercase();
    let language_version = root
        .child("languageVersion")
        .and_then(|lv| lv.child_text("version"));
    let filename = root.child_text("filename");

    // Resolve companion style body file safely inside `styles_dir`.
    let (body_path, raw_content) = match filename.as_deref() {
        Some(fname) => match safe_join_within(styles_dir, fname) {
            Ok(resolved) => match read_bounded_utf8(&resolved) {
                Ok(text) => (Some(resolved), text),
                Err(err) => {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: rel_xml.clone(),
                        entity: entity.clone(),
                        message: format!(
                            "companion style file '{fname}' could not be read: {err}"
                        ),
                    });
                    (None, String::new())
                }
            },
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Error,
                    source_path: rel_xml.clone(),
                    entity: entity.clone(),
                    message: format!("unsafe companion style path '{fname}': {err}"),
                });
                return None;
            }
        },
        None => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel_xml.clone(),
                entity: entity.clone(),
                message: "style XML has no <filename> reference".to_owned(),
            });
            (None, String::new())
        }
    };

    let body_rel = body_path
        .as_deref()
        .map(|p| relative_display(data_dir, p))
        .unwrap_or_else(|| rel_xml.clone());

    let ext = filename
        .as_deref()
        .and_then(|f| Path::new(f).extension().and_then(|e| e.to_str()))
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let legacy_format = detect_legacy_style_format(
        &declared_format,
        language_version.as_deref(),
        &ext,
        &raw_content,
    );

    let mut vendor_options = Vec::new();
    let mut has_transform = false;

    let (target_format, final_raw) = match legacy_format {
        LegacyStyleFormat::Sld10 | LegacyStyleFormat::Sld11 => {
            if !raw_content.trim().is_empty() {
                match parse_xml_str(&raw_content, &body_rel) {
                    Ok(sld_root) => {
                        collect_sld_diagnostics(&sld_root, &mut vendor_options, &mut has_transform);
                        vendor_options.sort();
                        vendor_options.dedup();
                        if !vendor_options.is_empty() {
                            findings.push(MigrationFinding {
                                severity: MigrationSeverity::Info,
                                source_path: body_rel.clone(),
                                entity: entity.clone(),
                                message: format!(
                                    "SLD contains GeoServer vendor options ({}); review style ConversionReport for parity (R7, B5)",
                                    vendor_options.join(", ")
                                ),
                            });
                        }
                        if has_transform {
                            findings.push(MigrationFinding {
                                severity: MigrationSeverity::Warning,
                                source_path: body_rel.clone(),
                                entity: entity.clone(),
                                message: "SLD declares a <Transformation> (rendering transformation); verify equivalent GeoServer-RS RTX operator mapping".to_owned(),
                            });
                        }
                    }
                    Err(err) => {
                        findings.push(MigrationFinding {
                            severity: MigrationSeverity::Warning,
                            source_path: body_rel.clone(),
                            entity: entity.clone(),
                            message: format!("SLD XML validation warning: {err}"),
                        });
                    }
                }
            }
            let fmt = if legacy_format == LegacyStyleFormat::Sld11 {
                StyleFormat::Sld11
            } else {
                StyleFormat::Sld10
            };
            (fmt, raw_content)
        }
        LegacyStyleFormat::MaplibreJson => {
            if !raw_content.trim().is_empty() {
                if let Err(err) = serde_json::from_str::<serde_json::Value>(&raw_content) {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: body_rel.clone(),
                        entity: entity.clone(),
                        message: format!("MBStyle/MapLibre JSON parse warning: {err}"),
                    });
                }
            }
            (StyleFormat::MaplibreJson, raw_content)
        }
        LegacyStyleFormat::Css => {
            let summary = summarize_css_style(&raw_content);
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: body_rel.clone(),
                entity: entity.clone(),
                message: format!(
                    "GeoServer CSS style detected ({summary}); best-effort SLD 1.0 skeleton generated — manual review required (MIG-03)"
                ),
            });
            let converted_sld = best_effort_css_to_sld(&name, &raw_content);
            (StyleFormat::Sld10, converted_sld)
        }
        LegacyStyleFormat::Ysld => {
            let yaml_status = match serde_yaml::from_str::<serde_yaml::Value>(&raw_content) {
                Ok(_) => "valid YAML",
                Err(err) => {
                    findings.push(MigrationFinding {
                        severity: MigrationSeverity::Warning,
                        source_path: body_rel.clone(),
                        entity: entity.clone(),
                        message: format!("YSLD YAML syntax warning: {err}"),
                    });
                    "invalid YAML"
                }
            };
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: body_rel.clone(),
                entity: entity.clone(),
                message: format!(
                    "YSLD style detected ({yaml_status}); best-effort SLD 1.0 placeholder emitted — review or convert to SLD/MapLibre JSON (MIG-03)"
                ),
            });
            let converted_sld = best_effort_ysld_to_sld(&name, &raw_content);
            (StyleFormat::Sld10, converted_sld)
        }
        LegacyStyleFormat::Unknown => {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Unsupported,
                source_path: body_rel.clone(),
                entity: entity.clone(),
                message: format!(
                    "unsupported legacy style format '{declared_format}' (extension '.{ext}')"
                ),
            });
            return None;
        }
    };

    let legend_config = root.child("legend").map(|leg| {
        serde_json::json!({
            "width": leg.child_u64("width"),
            "height": leg.child_u64("height"),
            "format": leg.child_text("format"),
            "online_resource": leg.child_text("onlineResource"),
        })
    });

    let mut style = StyleInfo::new(workspace_id, name, target_format, final_raw);
    style.legend_config = legend_config;

    // Pre-compile migrated style to StyleIR so GetLegendGraphic / WMTS / OGC API / TileCache
    // all have immediate access to the parsed StyleIR without falling back to empty/default rules.
    if !style.raw_content.trim().is_empty() {
        let compiler = UnifiedStyleCompiler::new();
        match compiler.parse(style.format, &style.raw_content) {
            Ok((ir, _report)) => {
                style.compiled_ir = Some(ir);
            }
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: body_rel,
                    entity,
                    message: format!(
                        "style imported but could not be pre-compiled to StyleIR: {err}"
                    ),
                });
            }
        }
    }

    Some(MigratedStyle {
        legacy_id,
        legacy_format,
        source_filename: filename,
        vendor_options_detected: vendor_options,
        has_rendering_transformation: has_transform,
        style,
    })
}

fn detect_legacy_style_format(
    declared_format: &str,
    language_version: Option<&str>,
    ext: &str,
    raw_content: &str,
) -> LegacyStyleFormat {
    if declared_format == "mbstyle" || ext == "json" {
        return LegacyStyleFormat::MaplibreJson;
    }
    if declared_format == "css" || ext == "css" {
        return LegacyStyleFormat::Css;
    }
    if declared_format == "ysld" || ext == "ysld" || ext == "yaml" || ext == "yml" {
        return LegacyStyleFormat::Ysld;
    }
    if declared_format == "sld" || ext == "sld" || declared_format.is_empty() {
        let is_11 = language_version.is_some_and(|v| v.starts_with("1.1"))
            || raw_content.contains("http://www.opengis.net/se")
            || raw_content.contains("version=\"1.1.0\"");
        return if is_11 {
            LegacyStyleFormat::Sld11
        } else {
            LegacyStyleFormat::Sld10
        };
    }
    LegacyStyleFormat::Unknown
}

fn collect_sld_diagnostics(node: &XmlNode, vendor_options: &mut Vec<String>, has_transform: &mut bool) {
    if node.name == "VendorOption" {
        if let Some(opt_name) = node.attr("name") {
            vendor_options.push(opt_name.to_owned());
        }
    } else if node.name == "Transformation" {
        *has_transform = true;
    }
    for child in &node.children {
        collect_sld_diagnostics(child, vendor_options, has_transform);
    }
}

/// Extract simple key/value styling hints (`fill`, `stroke`, `stroke-width`, `mark`, `label`)
/// from a GeoServer CSS stylesheet for diagnostic reporting and best-effort SLD generation.
fn extract_css_properties(css: &str) -> BTreeMap<String, String> {
    let mut props = BTreeMap::new();
    for line in css.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
            || trimmed.starts_with('@')
        {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_end_matches(';').trim().to_owned();
            if matches!(
                key.as_str(),
                "fill"
                    | "fill-opacity"
                    | "stroke"
                    | "stroke-width"
                    | "stroke-opacity"
                    | "mark"
                    | "label"
            ) && !val.is_empty()
            {
                props.entry(key).or_insert(val);
            }
        }
    }
    props
}

fn summarize_css_style(css: &str) -> String {
    let props = extract_css_properties(css);
    if props.is_empty() {
        "no simple fill/stroke properties extracted".to_owned()
    } else {
        let keys: Vec<&str> = props.keys().map(String::as_str).collect();
        format!("detected properties: {}", keys.join(", "))
    }
}

fn best_effort_css_to_sld(name: &str, css: &str) -> String {
    let props = extract_css_properties(css);
    let safe_name = gs_kernel::xml_escape(name);
    let fill = props
        .get("fill")
        .filter(|c| c.starts_with('#'))
        .map(String::as_str)
        .unwrap_or("#888888");
    let stroke = props
        .get("stroke")
        .filter(|c| c.starts_with('#'))
        .map(String::as_str)
        .unwrap_or("#333333");
    let stroke_width = props
        .get("stroke-width")
        .and_then(|w| w.trim_end_matches("px").parse::<f64>().ok())
        .unwrap_or(1.0);

    let symbolizer = if props.contains_key("fill") {
        format!(
            "<PolygonSymbolizer>\
               <Fill><CssParameter name=\"fill\">{}</CssParameter></Fill>\
               <Stroke><CssParameter name=\"stroke\">{}</CssParameter><CssParameter name=\"stroke-width\">{stroke_width}</CssParameter></Stroke>\
             </PolygonSymbolizer>",
            gs_kernel::xml_escape(fill),
            gs_kernel::xml_escape(stroke)
        )
    } else {
        format!(
            "<LineSymbolizer>\
               <Stroke><CssParameter name=\"stroke\">{}</CssParameter><CssParameter name=\"stroke-width\">{stroke_width}</CssParameter></Stroke>\
             </LineSymbolizer>",
            gs_kernel::xml_escape(stroke)
        )
    };

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- Best-effort migration skeleton from legacy GeoServer CSS style '{safe_name}' -->\n\
         <StyledLayerDescriptor version=\"1.0.0\" xmlns=\"http://www.opengis.net/sld\">\n  \
           <NamedLayer>\n    \
             <Name>{safe_name}</Name>\n    \
             <UserStyle>\n      \
               <Name>{safe_name}</Name>\n      \
               <FeatureTypeStyle>\n        \
                 <Rule>\n          \
                   <Name>migrated_css_rule</Name>\n          \
                   {symbolizer}\n        \
                 </Rule>\n      \
               </FeatureTypeStyle>\n    \
             </UserStyle>\n  \
           </NamedLayer>\n\
         </StyledLayerDescriptor>\n"
    )
}

fn best_effort_ysld_to_sld(name: &str, ysld: &str) -> String {
    let safe_name = gs_kernel::xml_escape(name);
    // Extract a basic hex color if present in YAML under fill-color or stroke-color.
    let mut fill_color = None;
    let mut stroke_color = None;
    if let Ok(doc) = serde_yaml::from_str::<serde_yaml::Value>(ysld) {
        find_yaml_colors(&doc, &mut fill_color, &mut stroke_color);
    }
    let fill = fill_color.as_deref().unwrap_or("#6699cc");
    let stroke = stroke_color.as_deref().unwrap_or("#224466");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!-- Best-effort migration skeleton from legacy YSLD style '{safe_name}' -->\n\
         <StyledLayerDescriptor version=\"1.0.0\" xmlns=\"http://www.opengis.net/sld\">\n  \
           <NamedLayer>\n    \
             <Name>{safe_name}</Name>\n    \
             <UserStyle>\n      \
               <Name>{safe_name}</Name>\n      \
               <FeatureTypeStyle>\n        \
                 <Rule>\n          \
                   <Name>migrated_ysld_rule</Name>\n          \
                   <PolygonSymbolizer>\n            \
                     <Fill><CssParameter name=\"fill\">{}</CssParameter></Fill>\n            \
                     <Stroke><CssParameter name=\"stroke\">{}</CssParameter></Stroke>\n          \
                   </PolygonSymbolizer>\n        \
                 </Rule>\n      \
               </FeatureTypeStyle>\n    \
             </UserStyle>\n  \
           </NamedLayer>\n\
         </StyledLayerDescriptor>\n",
        gs_kernel::xml_escape(fill),
        gs_kernel::xml_escape(stroke)
    )
}

fn find_yaml_colors(
    val: &serde_yaml::Value,
    fill_color: &mut Option<String>,
    stroke_color: &mut Option<String>,
) {
    match val {
        serde_yaml::Value::Mapping(map) => {
            for (k, v) in map {
                if let Some(key) = k.as_str() {
                    if key == "fill-color" && fill_color.is_none() {
                        if let Some(s) = v.as_str() {
                            *fill_color = Some(s.to_owned());
                        }
                    } else if key == "stroke-color" && stroke_color.is_none() {
                        if let Some(s) = v.as_str() {
                            *stroke_color = Some(s.to_owned());
                        }
                    }
                }
                find_yaml_colors(v, fill_color, stroke_color);
            }
        }
        serde_yaml::Value::Sequence(seq) => {
            for item in seq {
                find_yaml_colors(item, fill_color, stroke_color);
            }
        }
        _ => {}
    }
}
