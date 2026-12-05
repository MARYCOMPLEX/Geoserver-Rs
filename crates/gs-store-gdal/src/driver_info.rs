//! Driver metadata descriptors shared across default builds, `gdal-ext`, and IPC (`GDAL-06`).

use serde::{Deserialize, Serialize};

/// Summary descriptor of an available GDAL/OGR driver (`GDAL-06`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdalDriverInfo {
    pub short_name: String,
    pub long_name: String,
    pub supports_raster: bool,
    pub supports_vector: bool,
}

impl GdalDriverInfo {
    /// Construct a new driver summary record.
    #[must_use]
    pub fn new(
        short_name: impl Into<String>,
        long_name: impl Into<String>,
        supports_raster: bool,
        supports_vector: bool,
    ) -> Self {
        Self {
            short_name: short_name.into(),
            long_name: long_name.into(),
            supports_raster,
            supports_vector,
        }
    }
}

/// Extended driver descriptor surfaced to the management REST API & UI (`GDAL-06`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GdalDriverDetails {
    pub info: GdalDriverInfo,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub mime_types: Vec<String>,
    #[serde(default)]
    pub supports_virtual_io: bool,
    #[serde(default)]
    pub supports_subdatasets: bool,
    #[serde(default)]
    pub supports_creation: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

impl GdalDriverDetails {
    /// Convenience accessor for the driver's short name.
    #[must_use]
    pub fn short_name(&self) -> &str {
        &self.info.short_name
    }

    /// Check whether this driver advertises the given file extension (case-insensitive, with or without leading `.`).
    #[must_use]
    pub fn matches_extension(&self, ext: &str) -> bool {
        let normalized = ext.trim().trim_start_matches('.');
        if normalized.is_empty() {
            return false;
        }
        self.extensions
            .iter()
            .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(normalized))
    }
}

/// Canonical catalog of common GDAL/OGR drivers supported when linking against GDAL 3.x.
///
/// Used as a baseline descriptor reference by the `gdal-ext` adapter and UI driver discovery
/// when no native driver table override is installed.
#[must_use]
pub fn standard_driver_catalog() -> Vec<GdalDriverDetails> {
    vec![
        GdalDriverDetails {
            info: GdalDriverInfo::new("GTiff", "GeoTIFF / Cloud-Optimized GeoTIFF", true, false),
            extensions: vec!["tif".into(), "tiff".into()],
            mime_types: vec!["image/tiff".into()],
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: Some("Fallback for LERC/JPEG-YCbCr/complex TIFF variants".into()),
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("VRT", "Virtual Raster", true, false),
            extensions: vec!["vrt".into()],
            mime_types: vec!["application/xml".into()],
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("HFA", "Erdas Imagine Images (.img)", true, false),
            extensions: vec!["img".into()],
            mime_types: Vec::new(),
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("JP2OpenJPEG", "JPEG-2000 (OpenJPEG)", true, false),
            extensions: vec!["jp2".into(), "j2k".into()],
            mime_types: vec!["image/jp2".into()],
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("netCDF", "Network Common Data Format", true, true),
            extensions: vec!["nc".into(), "nc4".into()],
            mime_types: vec!["application/x-netcdf".into()],
            supports_virtual_io: true,
            supports_subdatasets: true,
            supports_creation: true,
            notes: Some("Supports multidimensional CF-convention subdatasets".into()),
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("HDF5", "Hierarchical Data Format Release 5", true, false),
            extensions: vec!["h5".into(), "he5".into(), "hdf5".into()],
            mime_types: vec!["application/x-hdf5".into()],
            supports_virtual_io: true,
            supports_subdatasets: true,
            supports_creation: false,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("ENVI", "ENVI .hdr Labelled Raster", true, false),
            extensions: vec!["hdr".into(), "bil".into(), "bip".into(), "bsq".into()],
            mime_types: Vec::new(),
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("GRIB", "WMO GRIdded Binary (.grb/.grib2)", true, false),
            extensions: vec!["grb".into(), "grib".into(), "grib2".into()],
            mime_types: Vec::new(),
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: false,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("OpenFileGDB", "ESRI FileGDB", true, true),
            extensions: vec!["gdb".into()],
            mime_types: Vec::new(),
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("MapInfo File", "MapInfo TAB and MIF/MID", false, true),
            extensions: vec!["tab".into(), "mif".into(), "mid".into()],
            mime_types: Vec::new(),
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("DXF", "AutoCAD DXF", false, true),
            extensions: vec!["dxf".into()],
            mime_types: vec!["application/dxf".into()],
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("LIBKML", "Keyhole Markup Language (KML/KMZ)", false, true),
            extensions: vec!["kml".into(), "kmz".into()],
            mime_types: vec![
                "application/vnd.google-earth.kml+xml".into(),
                "application/vnd.google-earth.kmz".into(),
            ],
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
        GdalDriverDetails {
            info: GdalDriverInfo::new("GML", "Geography Markup Language", false, true),
            extensions: vec!["gml".into()],
            mime_types: vec!["application/gml+xml".into()],
            supports_virtual_io: true,
            supports_subdatasets: false,
            supports_creation: true,
            notes: None,
        },
    ]
}
