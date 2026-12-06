//! Store capabilities, factories, JSON Schema parameter descriptors, and registry (`SAPI-05`, `SAPI-11`, `SAPI-12`).

use crate::raster::CoverageReader;
use crate::tile::TileSource;
use crate::vector::VectorStore;
use async_trait::async_trait;
use dashmap::DashMap;
use gs_kernel::{GsError, GsResult, RequestContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// High-level store family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreKind {
    Vector,
    Raster,
    Tile,
    Mosaic,
    CascadingWms,
    CascadingWmts,
    CascadingWfs,
}

/// Capability matrix advertised by each store driver (`SAPI-05`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreCapabilities {
    pub filter_pushdown: bool,
    pub spatial_filter_pushdown: bool,
    pub sort_pushdown: bool,
    pub pagination_pushdown: bool,
    pub fast_count: bool,
    pub simplify_pushdown: bool,
    pub native_mvt: bool,
    pub transactions: bool,
    pub sql_views: bool,
    pub raster_overviews: bool,
    pub dimensions: bool,
}

/// Result of testing connectivity and inspecting basic latency/version (`SAPI-12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub server_version: Option<String>,
    pub message: String,
    pub native_layer_count: Option<usize>,
}

/// Opened runtime handle produced by [`StoreFactory::open`].
#[derive(Clone)]
pub enum StoreHandle {
    Vector(Arc<dyn VectorStore>),
    Raster(Arc<dyn CoverageReader>),
    Tile(Arc<dyn TileSource>),
}

impl std::fmt::Debug for StoreHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vector(s) => f
                .debug_tuple("StoreHandle::Vector")
                .field(&s.store_type())
                .finish(),
            Self::Raster(r) => f
                .debug_tuple("StoreHandle::Raster")
                .field(&r.metadata().native_name)
                .finish(),
            Self::Tile(t) => f
                .debug_tuple("StoreHandle::Tile")
                .field(&t.metadata().name)
                .finish(),
        }
    }
}

/// Single connection parameter descriptor for building JSON Schema (`SAPI-11`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamFieldDescriptor {
    pub name: String,
    pub title: String,
    pub description: String,
    pub json_type: String,
    pub required: bool,
    pub secret: bool,
    pub default_value: Option<Value>,
    pub enum_values: Vec<Value>,
}

/// Helper to construct clean JSON Schema 2020-12 objects for UI dynamic store forms (`UI-09`, `SAPI-11`).
#[derive(Debug, Default, Clone)]
pub struct JsonSchemaParamBuilder {
    title: String,
    fields: Vec<ParamFieldDescriptor>,
}

impl JsonSchemaParamBuilder {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            fields: Vec::new(),
        }
    }

    #[must_use]
    pub fn field(mut self, desc: ParamFieldDescriptor) -> Self {
        self.fields.push(desc);
        self
    }

    /// Render a standard JSON Schema object and extract the list of secret field names.
    #[must_use]
    pub fn build(self) -> (Value, Vec<String>) {
        let mut props = serde_json::Map::new();
        let mut required = Vec::new();
        let mut secrets = Vec::new();

        for f in self.fields {
            if f.required {
                required.push(Value::String(f.name.clone()));
            }
            if f.secret {
                secrets.push(f.name.clone());
            }
            let mut prop = serde_json::Map::new();
            prop.insert("type".to_owned(), Value::String(f.json_type));
            prop.insert("title".to_owned(), Value::String(f.title));
            prop.insert("description".to_owned(), Value::String(f.description));
            if f.secret {
                prop.insert("format".to_owned(), Value::String("password".to_owned()));
                prop.insert("writeOnly".to_owned(), Value::Bool(true));
            }
            if let Some(def) = f.default_value {
                prop.insert("default".to_owned(), def);
            }
            if !f.enum_values.is_empty() {
                prop.insert("enum".to_owned(), Value::Array(f.enum_values));
            }
            props.insert(f.name, Value::Object(prop));
        }

        let schema = serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": self.title,
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false
        });
        (schema, secrets)
    }
}

/// Static descriptor exposed by every registered [`StoreFactory`] (`SAPI-11`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreFactoryDescriptor {
    pub type_id: String,
    pub display_name: String,
    pub description: String,
    pub kind: StoreKind,
    pub capabilities: StoreCapabilities,
    /// JSON Schema 2020-12 describing the store's connection parameters.
    pub param_schema: Value,
    /// Parameter keys that hold secrets and must be encrypted at rest and redacted on read.
    pub secret_fields: Vec<String>,
    /// File extensions recognized for drag-and-drop / auto-sniffing (e.g. `[".shp", ".gpkg"]`).
    #[serde(default)]
    pub file_extensions: Vec<String>,
}

/// Factory trait for instantiating and validating store drivers (`SAPI-11`, `SAPI-12`).
#[async_trait]
pub trait StoreFactory: Send + Sync + 'static {
    fn descriptor(&self) -> StoreFactoryDescriptor;

    /// Validate connection parameters before persistence or opening.
    fn validate_params(&self, params: &Value) -> GsResult<()>;

    /// Open a live [`StoreHandle`] for the provided decrypted connection parameters.
    async fn open(&self, ctx: &RequestContext, params: &Value) -> GsResult<StoreHandle>;

    /// Test connectivity with the provided parameters.
    async fn test_connection(
        &self,
        ctx: &RequestContext,
        params: &Value,
    ) -> GsResult<ConnectionTestResult>;
}

/// Global registry of available [`StoreFactory`] implementations (`EXT-01`, `SAPI-11`).
#[derive(Default)]
pub struct StoreFactoryRegistry {
    factories: DashMap<String, Arc<dyn StoreFactory>>,
}

impl std::fmt::Debug for StoreFactoryRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut keys: Vec<String> = self.factories.iter().map(|e| e.key().clone()).collect();
        keys.sort();
        f.debug_struct("StoreFactoryRegistry")
            .field("types", &keys)
            .finish()
    }
}

impl StoreFactoryRegistry {
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Register a store driver factory keyed by `descriptor().type_id`.
    pub fn register(&self, factory: Arc<dyn StoreFactory>) {
        let id = factory.descriptor().type_id;
        self.factories.insert(id, factory);
    }

    /// Look up a factory by its `type_id` (case-insensitive normalized to lowercase).
    #[must_use]
    pub fn get(&self, type_id: &str) -> Option<Arc<dyn StoreFactory>> {
        self.factories
            .get(&type_id.to_ascii_lowercase())
            .or_else(|| self.factories.get(type_id))
            .map(|e| Arc::clone(e.value()))
    }

    /// List all registered store factory descriptors sorted by `type_id`.
    #[must_use]
    pub fn list_descriptors(&self) -> Vec<StoreFactoryDescriptor> {
        let mut out: Vec<StoreFactoryDescriptor> = self
            .factories
            .iter()
            .map(|e| e.value().descriptor())
            .collect();
        out.sort_by(|a, b| a.type_id.cmp(&b.type_id));
        out
    }

    /// Find matching store factory `type_id`s by file extension (e.g. `".gpkg"`).
    #[must_use]
    pub fn match_extension(&self, ext: &str) -> Vec<String> {
        let norm = if ext.starts_with('.') {
            ext.to_ascii_lowercase()
        } else {
            format!(".{}", ext.to_ascii_lowercase())
        };
        let mut matches = Vec::new();
        for entry in &self.factories {
            let desc = entry.value().descriptor();
            if desc
                .file_extensions
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&norm))
            {
                matches.push(desc.type_id);
            }
        }
        matches.sort();
        matches
    }

    /// Validate parameters for `type_id`.
    pub fn validate_params(&self, type_id: &str, params: &Value) -> GsResult<()> {
        let factory = self
            .get(type_id)
            .ok_or_else(|| GsError::not_found("store_factory", type_id))?;
        factory.validate_params(params)
    }

    /// Open a store instance via the registered factory.
    pub async fn open(
        &self,
        ctx: &RequestContext,
        type_id: &str,
        params: &Value,
    ) -> GsResult<StoreHandle> {
        let factory = self
            .get(type_id)
            .ok_or_else(|| GsError::not_found("store_factory", type_id))?;
        factory.validate_params(params)?;
        factory.open(ctx, params).await
    }

    /// Redact secret fields in a parameter JSON object before returning via REST API (`SEC-12`).
    #[must_use]
    pub fn redact_params(&self, type_id: &str, params: &Value) -> Value {
        let Some(factory) = self.get(type_id) else {
            return params.clone();
        };
        let secrets: BTreeMap<String, ()> = factory
            .descriptor()
            .secret_fields
            .into_iter()
            .map(|k| (k, ()))
            .collect();
        match params {
            Value::Object(map) => {
                let mut redacted = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    if secrets.contains_key(k) {
                        redacted.insert(
                            k.clone(),
                            Value::String(gs_kernel::REDACTED_MARKER.to_owned()),
                        );
                    } else {
                        redacted.insert(k.clone(), v.clone());
                    }
                }
                Value::Object(redacted)
            }
            other => other.clone(),
        }
    }
}
