//! Unified `object_store`-backed Resource File Manager (`PER-15`, `PER-16`).
//!
//! Stores style icons, fonts, GetFeatureInfo templates, and SVG assets in any
//! `object_store::ObjectStore` backend (local disk, S3/MinIO, in-memory) while enforcing
//! strict path traversal protection via [`gs_kernel::validate_safe_relative_path`].

use futures::TryStreamExt;
use gs_kernel::{validate_safe_relative_path, GsError, GsResult};
use object_store::path::Path as ObjectPath;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use std::sync::Arc;

/// Safe resource file storage facade backed by `object_store` (`PER-15`, `PER-16`).
pub struct ResourceStore {
    store: Arc<dyn ObjectStore>,
    prefix: String,
}

impl std::fmt::Debug for ResourceStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourceStore")
            .field("prefix", &self.prefix)
            .finish()
    }
}

impl ResourceStore {
    /// Wrap any [`ObjectStore`] implementation with a safe root prefix (e.g. `"resources"`).
    pub fn new(store: Arc<dyn ObjectStore>, prefix: impl Into<String>) -> GsResult<Self> {
        let p = prefix.into();
        let cleaned = if p.trim().is_empty() {
            String::new()
        } else {
            let rel = validate_safe_relative_path(&p)?;
            rel.to_string_lossy().replace('\\', "/")
        };
        Ok(Self {
            store,
            prefix: cleaned,
        })
    }

    /// Construct a [`ResourceStore`] backed by a local filesystem directory (`PER-15`).
    pub fn local_fs(root_dir: &std::path::Path) -> GsResult<Self> {
        if !root_dir.exists() {
            std::fs::create_dir_all(root_dir).map_err(|e| GsError::Store {
                message: format!(
                    "failed creating resource directory '{}': {e}",
                    root_dir.display()
                ),
            })?;
        }
        let fs = object_store::local::LocalFileSystem::new_with_prefix(root_dir).map_err(|e| {
            GsError::Store {
                message: format!("failed initializing LocalFileSystem resource store: {e}"),
            }
        })?;
        Self::new(Arc::new(fs), "")
    }

    /// Construct an in-memory [`ResourceStore`] (ideal for unit tests).
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            store: Arc::new(object_store::memory::InMemory::new()),
            prefix: String::new(),
        }
    }

    /// Validate and resolve a caller-supplied relative path into a sandboxed [`ObjectPath`] (`PER-16`).
    pub fn resolve_path(&self, raw_relative_path: &str) -> GsResult<ObjectPath> {
        let clean = validate_safe_relative_path(raw_relative_path)?;
        let rel_str = clean.to_string_lossy().replace('\\', "/");
        let full = if self.prefix.is_empty() {
            rel_str
        } else {
            format!("{}/{rel_str}", self.prefix)
        };
        ObjectPath::parse(&full).map_err(|e| GsError::Security {
            message: format!("invalid object_store path '{raw_relative_path}': {e}"),
        })
    }

    /// Store raw bytes at `relative_path`.
    pub async fn put(&self, relative_path: &str, bytes: Vec<u8>) -> GsResult<()> {
        let path = self.resolve_path(relative_path)?;
        self.store
            .put(&path, PutPayload::from(bytes))
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed writing resource '{relative_path}': {e}"),
            })?;
        Ok(())
    }

    /// Read raw bytes from `relative_path`.
    pub async fn get(&self, relative_path: &str) -> GsResult<Vec<u8>> {
        let path = self.resolve_path(relative_path)?;
        let res = self.store.get(&path).await.map_err(|e| match e {
            object_store::Error::NotFound { .. } => {
                GsError::not_found("resource_file", relative_path)
            }
            other => GsError::Store {
                message: format!("failed reading resource '{relative_path}': {other}"),
            },
        })?;
        let data = res.bytes().await.map_err(|e| GsError::Store {
            message: format!("failed streaming resource '{relative_path}': {e}"),
        })?;
        Ok(data.to_vec())
    }

    /// Delete a resource at `relative_path`.
    pub async fn delete(&self, relative_path: &str) -> GsResult<()> {
        let path = self.resolve_path(relative_path)?;
        self.store
            .delete(&path)
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed deleting resource '{relative_path}': {e}"),
            })?;
        Ok(())
    }

    /// Check whether a resource exists at `relative_path`.
    pub async fn exists(&self, relative_path: &str) -> GsResult<bool> {
        let path = self.resolve_path(relative_path)?;
        match self.store.head(&path).await {
            Ok(_) => Ok(true),
            Err(object_store::Error::NotFound { .. }) => Ok(false),
            Err(e) => Err(GsError::Store {
                message: format!("failed checking resource '{relative_path}': {e}"),
            }),
        }
    }

    /// List relative resource paths beneath an optional subdirectory prefix.
    pub async fn list(&self, sub_prefix: Option<&str>) -> GsResult<Vec<String>> {
        let obj_prefix = match sub_prefix {
            Some(sub) if !sub.trim().is_empty() => Some(self.resolve_path(sub)?),
            _ if !self.prefix.is_empty() => Some(ObjectPath::parse(&self.prefix).map_err(|e| {
                GsError::Store {
                    message: format!("invalid resource store prefix: {e}"),
                }
            })?),
            _ => None,
        };
        let metas: Vec<_> = self
            .store
            .list(obj_prefix.as_ref())
            .try_collect()
            .await
            .map_err(|e| GsError::Store {
                message: format!("failed listing resources: {e}"),
            })?;
        let strip = if self.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.prefix)
        };
        let mut out: Vec<String> = metas
            .into_iter()
            .map(|m| {
                let s = m.location.to_string();
                s.strip_prefix(&strip).unwrap_or(&s).to_owned()
            })
            .collect();
        out.sort();
        Ok(out)
    }
}
