//! Vector feature schema, field definitions, and dataset statistics (`SAPI-03`, `SAPI-13`, `SAPI-14`).

use gs_crs::CrsRef;
use gs_geo::GeometryType;
use gs_kernel::BBox2D;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// Logical column/property type in a [`FeatureSchema`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldType {
    Boolean,
    Int32,
    Int64,
    Float32,
    Float64,
    Decimal,
    String,
    Binary,
    Date,
    DateTime,
    Uuid,
    Json,
    Geometry { geometry_type: GeometryType },
    Array { element_type: Box<FieldType> },
}

impl FieldType {
    /// Returns true if this field carries spatial geometry.
    #[must_use]
    pub const fn is_geometry(&self) -> bool {
        matches!(self, Self::Geometry { .. })
    }

    /// Returns true if this field is numeric.
    #[must_use]
    pub const fn is_numeric(&self) -> bool {
        matches!(
            self,
            Self::Int32 | Self::Int64 | Self::Float32 | Self::Float64 | Self::Decimal
        )
    }
}

/// Single attribute or geometry column definition inside a [`FeatureSchema`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDef {
    pub name: String,
    pub field_type: FieldType,
    pub nullable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub srid: Option<i32>,
}

impl FieldDef {
    /// Create a nullable non-geometry field descriptor.
    #[must_use]
    pub fn new(name: impl Into<String>, field_type: FieldType) -> Self {
        Self {
            name: name.into(),
            field_type,
            nullable: true,
            description: None,
            max_length: None,
            srid: None,
        }
    }

    /// Create a geometry column descriptor.
    #[must_use]
    pub fn geometry(
        name: impl Into<String>,
        geometry_type: GeometryType,
        srid: Option<i32>,
    ) -> Self {
        Self {
            name: name.into(),
            field_type: FieldType::Geometry { geometry_type },
            nullable: true,
            description: None,
            max_length: None,
            srid,
        }
    }

    #[must_use]
    pub fn not_null(mut self) -> Self {
        self.nullable = false;
        self
    }
}

/// Schema description for a vector layer / feature type (`SAPI-03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureSchema {
    pub native_name: String,
    pub primary_key: Option<String>,
    pub geometry_column: Option<String>,
    pub geometry_type: Option<GeometryType>,
    pub native_crs: Option<CrsRef>,
    pub fields: Vec<FieldDef>,
}

impl FeatureSchema {
    /// Construct a new schema.
    #[must_use]
    pub fn new(native_name: impl Into<String>, fields: Vec<FieldDef>) -> Self {
        let geom_field = fields.iter().find(|f| f.field_type.is_geometry());
        let geometry_column = geom_field.map(|f| f.name.clone());
        let geometry_type = geom_field.and_then(|f| match f.field_type {
            FieldType::Geometry { geometry_type } => Some(geometry_type),
            _ => None,
        });
        let native_crs = geom_field
            .and_then(|f| f.srid)
            .and_then(|srid| u32::try_from(srid).ok())
            .map(CrsRef::epsg);

        Self {
            native_name: native_name.into(),
            primary_key: None,
            geometry_column,
            geometry_type,
            native_crs,
            fields,
        }
    }

    /// Look up a field definition by name.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// Return the primary geometry column definition, if any.
    #[must_use]
    pub fn geometry_field(&self) -> Option<&FieldDef> {
        self.geometry_column
            .as_deref()
            .and_then(|name| self.field(name))
            .or_else(|| self.fields.iter().find(|f| f.field_type.is_geometry()))
    }

    /// Produce a projected schema retaining only the whitelisted fields (plus optional geometry).
    /// Used by column projection and ACL attribute masking (`ACL-08`).
    #[must_use]
    pub fn project(&self, allowed_fields: &[String], keep_geometry: bool) -> Self {
        let allowed: BTreeSet<&str> = allowed_fields.iter().map(String::as_str).collect();
        let geom_col = self.geometry_column.as_deref();
        let fields = self
            .fields
            .iter()
            .filter(|f| {
                allowed.contains(f.name.as_str())
                    || (keep_geometry && geom_col == Some(f.name.as_str()))
            })
            .cloned()
            .collect();
        Self {
            native_name: self.native_name.clone(),
            primary_key: self
                .primary_key
                .clone()
                .filter(|pk| allowed.contains(pk.as_str())),
            geometry_column: if keep_geometry {
                self.geometry_column.clone()
            } else {
                None
            },
            geometry_type: if keep_geometry {
                self.geometry_type
            } else {
                None
            },
            native_crs: self.native_crs.clone(),
            fields,
        }
    }
}

/// Summary metadata for a discoverable native table / file / band layer (`SAPI-13`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeLayerMeta {
    pub native_name: String,
    pub title: Option<String>,
    pub geometry_type: Option<GeometryType>,
    pub native_crs: Option<CrsRef>,
    pub native_bbox: Option<BBox2D>,
    pub estimated_feature_count: Option<u64>,
    pub is_view: bool,
}

/// Summary statistics for a single attribute field (for choropleth classification `SAPI-14`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldStats {
    pub field_name: String,
    pub count: u64,
    pub null_count: u64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
    pub stddev: Option<f64>,
    pub distinct_values: Vec<Value>,
}
