//! Strongly-typed UUID v7 entity identifiers (`KRN-07`).
//!
//! Clean-room implementation using RFC 9562 UUIDv7 (time-ordered) identifiers so
//! database indexes maintain high locality across SQLite and PostgreSQL.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! define_typed_id {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Create a new time-ordered UUID v7 identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }

            /// Wrap an existing [`Uuid`].
            #[must_use]
            pub const fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }

            /// Return the nil UUID wrapped in this typed identifier (useful for sentinels/tests).
            #[must_use]
            pub const fn nil() -> Self {
                Self(Uuid::nil())
            }

            /// Return the underlying [`Uuid`].
            #[must_use]
            pub const fn as_uuid(&self) -> Uuid {
                self.0
            }

            /// Return a human-readable type prefix for diagnostics and logging.
            #[must_use]
            pub const fn kind_prefix() -> &'static str {
                $prefix
            }

            /// Parse from standard hyphenated or simple UUID string.
            pub fn parse_str(s: &str) -> Result<Self, uuid::Error> {
                Uuid::parse_str(s).map(Self)
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse_str(s)
            }
        }

        impl From<Uuid> for $name {
            fn from(value: Uuid) -> Self {
                Self(value)
            }
        }

        impl From<$name> for Uuid {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl AsRef<Uuid> for $name {
            fn as_ref(&self) -> &Uuid {
                &self.0
            }
        }
    };
}

define_typed_id!(
    /// Unique identifier for a catalog Workspace.
    WorkspaceId,
    "ws"
);
define_typed_id!(
    /// Unique identifier for a data Store (vector, raster, tile, cascading, mosaic).
    StoreId,
    "st"
);
define_typed_id!(
    /// Unique identifier for a catalog Resource (FeatureType, Coverage, TileResource, etc.).
    ResourceId,
    "rs"
);
define_typed_id!(
    /// Unique identifier for a published Layer.
    LayerId,
    "ly"
);
define_typed_id!(
    /// Unique identifier for a LayerGroup.
    LayerGroupId,
    "lg"
);
define_typed_id!(
    /// Unique identifier for a Style definition.
    StyleId,
    "sy"
);
define_typed_id!(
    /// Unique identifier for a security User.
    UserId,
    "us"
);
define_typed_id!(
    /// Unique identifier for a security Role.
    RoleId,
    "rl"
);
define_typed_id!(
    /// Unique identifier for a spatial/data ACL Rule.
    RuleId,
    "ac"
);
define_typed_id!(
    /// Unique identifier for a background Task or OGC API Process job.
    TaskId,
    "tk"
);
define_typed_id!(
    /// Unique identifier for an API Key credential.
    ApiKeyId,
    "ak"
);
define_typed_id!(
    /// Unique identifier for a tile GridSet / TileMatrixSet.
    GridSetId,
    "gs"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_ids_are_v7_and_roundtrip_serde() {
        let ws = WorkspaceId::new();
        assert_eq!(ws.as_uuid().get_version_num(), 7);
        let json = serde_json::to_string(&ws).unwrap();
        let back: WorkspaceId = serde_json::from_str(&json).unwrap();
        assert_eq!(ws, back);

        let parsed: WorkspaceId = ws.to_string().parse().unwrap();
        assert_eq!(ws, parsed);
    }

    #[test]
    fn all_entity_ids_construct_cleanly() {
        let _ = (
            WorkspaceId::new(),
            StoreId::new(),
            ResourceId::new(),
            LayerId::new(),
            LayerGroupId::new(),
            StyleId::new(),
            UserId::new(),
            RoleId::new(),
            RuleId::new(),
            TaskId::new(),
            ApiKeyId::new(),
            GridSetId::new(),
        );
    }
}
