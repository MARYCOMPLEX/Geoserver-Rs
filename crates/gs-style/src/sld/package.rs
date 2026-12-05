//! SLD ZIP package bundler & importer (`SLD-10`, `STY-12`).
//!
//! Bundles an SLD 1.0 / SE 1.1 XML file together with referenced local SVG/PNG icon
//! assets into a self-contained ZIP archive, with strict path-traversal and zip-bomb
//! decompression limits.

use crate::sld::{parse_sld_with_limits, SldSecurityLimits};
use crate::{ConversionReport, StyleFormat, StyleIR};
use gs_kernel::{validate_safe_relative_path, GsError, GsResult};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Security limits for unpacking SLD ZIP bundles (`SLD-10`, `SLD-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SldZipLimits {
    /// Maximum number of archive entries allowed (default: 256).
    pub max_entries: usize,
    /// Maximum total uncompressed bytes across all entries (default: 16 MiB).
    pub max_total_uncompressed_bytes: u64,
    /// XML security limits applied to the bundled `.sld` file.
    pub sld_limits: SldSecurityLimits,
}

impl Default for SldZipLimits {
    fn default() -> Self {
        Self {
            max_entries: 256,
            max_total_uncompressed_bytes: 16 * 1024 * 1024,
            sld_limits: SldSecurityLimits::default(),
        }
    }
}

/// Self-contained SLD package combining one SLD XML file and referenced icon/image assets (`SLD-10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SldPackage {
    /// Relative path of the SLD file inside the archive (e.g. `style.sld`).
    pub sld_filename: String,
    /// SLD dialect (`StyleFormat::Sld10` or `StyleFormat::Sld11`).
    pub format: StyleFormat,
    /// Raw SLD XML text.
    pub sld_xml: String,
    /// Bundled icon / external graphic assets keyed by safe relative path (e.g. `icons/city.svg`).
    pub assets: BTreeMap<String, Vec<u8>>,
}

/// Pack an [`SldPackage`] into a compressed ZIP archive byte vector (`SLD-10`).
pub fn pack_sld_zip(pkg: &SldPackage) -> GsResult<Vec<u8>> {
    validate_safe_relative_path(&pkg.sld_filename)?;
    for asset_path in pkg.assets.keys() {
        validate_safe_relative_path(asset_path)?;
    }

    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    writer
        .start_file(&pkg.sld_filename, opts)
        .map_err(|e| GsError::Style {
            message: format!("failed to add '{}' to SLD ZIP: {e}", pkg.sld_filename),
        })?;
    writer
        .write_all(pkg.sld_xml.as_bytes())
        .map_err(|e| GsError::Style {
            message: format!("failed to write SLD XML to ZIP: {e}"),
        })?;

    for (path, bytes) in &pkg.assets {
        writer.start_file(path, opts).map_err(|e| GsError::Style {
            message: format!("failed to add asset '{path}' to SLD ZIP: {e}"),
        })?;
        writer.write_all(bytes).map_err(|e| GsError::Style {
            message: format!("failed to write asset '{path}' to SLD ZIP: {e}"),
        })?;
    }

    let finished = writer.finish().map_err(|e| GsError::Style {
        message: format!("failed to finalize SLD ZIP archive: {e}"),
    })?;
    Ok(finished.into_inner())
}

/// Unpack and parse an SLD ZIP archive with strict zip-bomb, path-traversal, and XXE checks (`SLD-10`, `SLD-11`).
pub fn unpack_sld_zip(
    zip_bytes: &[u8],
    limits: &SldZipLimits,
) -> GsResult<(SldPackage, StyleIR, ConversionReport)> {
    let cursor = Cursor::new(zip_bytes);
    let mut archive = ZipArchive::new(cursor).map_err(|e| GsError::Style {
        message: format!("invalid SLD ZIP archive: {e}"),
    })?;

    if archive.len() > limits.max_entries {
        return Err(GsError::Style {
            message: format!(
                "SLD ZIP archive has {} entries, exceeding limit {}",
                archive.len(),
                limits.max_entries
            ),
        });
    }

    let mut total_read: u64 = 0;
    let mut sld_entry: Option<(String, String)> = None;
    let mut assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for idx in 0..archive.len() {
        let mut file = archive.by_index(idx).map_err(|e| GsError::Style {
            message: format!("failed to read ZIP entry #{idx}: {e}"),
        })?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().replace('\\', "/");
        validate_safe_relative_path(&name)?;

        let remaining = limits
            .max_total_uncompressed_bytes
            .saturating_sub(total_read);
        let mut buf = Vec::new();
        let bytes_read = (&mut file)
            .take(remaining.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| GsError::Style {
                message: format!("failed to decompress ZIP entry '{name}': {e}"),
            })? as u64;
        total_read = total_read.saturating_add(bytes_read);
        if total_read > limits.max_total_uncompressed_bytes {
            return Err(GsError::PayloadTooLarge {
                limit_bytes: limits.max_total_uncompressed_bytes,
            });
        }

        let lower = name.to_ascii_lowercase();
        if sld_entry.is_none() && (lower.ends_with(".sld") || lower.ends_with(".xml")) {
            let xml = String::from_utf8(buf).map_err(|e| GsError::Style {
                message: format!("SLD entry '{name}' is not valid UTF-8: {e}"),
            })?;
            sld_entry = Some((name, xml));
        } else {
            assets.insert(name, buf);
        }
    }

    let (sld_filename, sld_xml) = sld_entry.ok_or_else(|| GsError::Style {
        message: "SLD ZIP package does not contain an .sld or .xml style file".into(),
    })?;

    let (style_ir, report) = parse_sld_with_limits(&sld_xml, None, &limits.sld_limits)?;
    let format = report.source_format.unwrap_or(StyleFormat::Sld10);

    let pkg = SldPackage {
        sld_filename,
        format,
        sld_xml,
        assets,
    };
    Ok((pkg, style_ir, report))
}
