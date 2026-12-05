//! Streaming vector feature records and batches (`SAPI-04`, `SAPI-07`).

use crate::schema::FeatureSchema;
use chrono::{DateTime, NaiveDate, Utc};
use geo_types::Geometry;
use gs_geo::geometry_bbox;
use gs_kernel::BBox2D;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use uuid::Uuid;

/// Strongly-typed feature attribute value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum PropertyValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Bytes(Vec<u8>),
    Date(NaiveDate),
    DateTime(DateTime<Utc>),
    Uuid(Uuid),
    Json(Value),
    Array(Vec<PropertyValue>),
}

impl PropertyValue {
    /// Returns true if this value is [`PropertyValue::Null`].
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Borrow as string slice if this is [`PropertyValue::String`].
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Return integer value if [`PropertyValue::Int`].
    #[must_use]
    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// Coerce numeric values (`Int` or `Float`) to `f64`.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(*f),
            Self::Int(i) => Some(*i as f64),
            _ => None,
        }
    }

    /// Return boolean value if [`PropertyValue::Bool`].
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Convert to a plain GeoJSON-friendly `serde_json::Value`.
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::Int(i) => Value::from(*i),
            Self::Float(f) => serde_json::Number::from_f64(*f)
                .map_or(Value::Null, Value::Number),
            Self::String(s) => Value::String(s.clone()),
            Self::Bytes(b) => Value::String(
                b.iter().map(|byte| format!("{byte:02x}")).collect(),
            ),
            Self::Date(d) => Value::String(d.format("%Y-%m-%d").to_string()),
            Self::DateTime(dt) => Value::String(dt.to_rfc3339()),
            Self::Uuid(u) => Value::String(u.to_string()),
            Self::Json(v) => v.clone(),
            Self::Array(items) => Value::Array(items.iter().map(Self::to_json_value).collect()),
        }
    }

    /// Convert into a `gs_cql2::Literal` for in-memory filter evaluation.
    #[must_use]
    pub fn to_cql_literal(&self) -> gs_cql2::Literal {
        match self {
            Self::Null => gs_cql2::Literal::Null,
            Self::Bool(b) => gs_cql2::Literal::Bool(*b),
            Self::Int(i) => gs_cql2::Literal::Int(*i),
            Self::Float(f) => gs_cql2::Literal::Float(*f),
            Self::String(s) => gs_cql2::Literal::String(s.clone()),
            Self::Date(d) => gs_cql2::Literal::String(d.format("%Y-%m-%d").to_string()),
            Self::DateTime(dt) => gs_cql2::Literal::Timestamp(*dt),
            Self::Uuid(u) => gs_cql2::Literal::String(u.to_string()),
            Self::Bytes(b) => gs_cql2::Literal::String(
                b.iter().map(|byte| format!("{byte:02x}")).collect(),
            ),
            Self::Json(v) => gs_cql2::Literal::String(v.to_string()),
            Self::Array(items) => {
                gs_cql2::Literal::Array(items.iter().map(Self::to_cql_literal).collect())
            }
        }
    }
}

impl From<bool> for PropertyValue {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<i32> for PropertyValue {
    fn from(v: i32) -> Self {
        Self::Int(i64::from(v))
    }
}

impl From<i64> for PropertyValue {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}

impl From<f64> for PropertyValue {
    fn from(v: f64) -> Self {
        Self::Float(v)
    }
}

impl From<String> for PropertyValue {
    fn from(v: String) -> Self {
        Self::String(v)
    }
}

impl From<&str> for PropertyValue {
    fn from(v: &str) -> Self {
        Self::String(v.to_owned())
    }
}

/// Single vector geospatial feature with stable FID, optional geometry, and ordered properties.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    pub id: String,
    pub geometry: Option<Geometry<f64>>,
    pub properties: BTreeMap<String, PropertyValue>,
}

impl Feature {
    /// Construct a feature with an ID and optional geometry.
    #[must_use]
    pub fn new(id: impl Into<String>, geometry: Option<Geometry<f64>>) -> Self {
        Self {
            id: id.into(),
            geometry,
            properties: BTreeMap::new(),
        }
    }

    /// Builder-style property insertion.
    #[must_use]
    pub fn with_property(
        mut self,
        key: impl Into<String>,
        value: impl Into<PropertyValue>,
    ) -> Self {
        self.properties.insert(key.into(), value.into());
        self
    }

    /// Look up an attribute value by name.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&PropertyValue> {
        self.properties.get(key)
    }

    /// Compute the 2D bounding box of this feature's geometry, if present.
    #[must_use]
    pub fn bbox(&self) -> Option<BBox2D> {
        self.geometry.as_ref().and_then(geometry_bbox)
    }

    /// Retain only attributes present in `allowed` (used by projection and ACL masking).
    pub fn retain_properties(&mut self, allowed: &[String]) {
        let set: BTreeSet<&str> = allowed.iter().map(String::as_str).collect();
        self.properties.retain(|k, _| set.contains(k.as_str()));
    }
}

/// Batch of features sharing a single [`FeatureSchema`] emitted by [`crate::VectorStore::query_features`].
#[derive(Debug, Clone)]
pub struct FeatureBatch {
    pub schema: Arc<FeatureSchema>,
    pub features: Vec<Feature>,
}

impl FeatureBatch {
    /// Create a new batch backed by `schema`.
    #[must_use]
    pub fn new(schema: Arc<FeatureSchema>, features: Vec<Feature>) -> Self {
        Self { schema, features }
    }

    /// Create an empty batch with the given schema.
    #[must_use]
    pub fn empty(schema: Arc<FeatureSchema>) -> Self {
        Self {
            schema,
            features: Vec::new(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.features.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Feature> {
        self.features.iter()
    }
}
