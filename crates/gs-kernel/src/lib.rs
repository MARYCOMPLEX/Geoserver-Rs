//! GeoServer-RS Micro-Kernel (`gs-kernel`).
//!
//! Clean-room runtime foundation built from OGC Web Services Common, RFC 7807/9457,
//! RFC 9562 (UUIDv7), and ISO 8601 specifications. Zero internal crate dependencies.

pub mod context;
pub mod crypto;
pub mod error;
pub mod events;
pub mod ids;
pub mod isolation;
pub mod memory;
pub mod module;
pub mod secret;
pub mod tasks;
pub mod temporal;
pub mod validation;

pub use context::{
    AuthMethod, RequestCancelPair, RequestContext, RuntimeMode, SecurityPrincipal,
    VirtualServiceScope,
};
pub use crypto::{KeyRing, MasterKey, MasterKeySource, ENC_V1_PREFIX, ENC_V2_PREFIX};
pub use error::{xml_escape, ErrorCode, GsError, GsResult, OgcExceptionCode, ProblemDetails};
pub use events::{BBox2D, CatalogEvent, ChangeOp, EventBus, EventEnvelope};
pub use ids::{
    ApiKeyId, GridSetId, LayerGroupId, LayerId, ResourceId, RoleId, RuleId, StoreId, StyleId,
    TaskId, UserId, WorkspaceId,
};
pub use isolation::{extract_panic_message, run_isolated, run_on_compute_pool};
pub use memory::{MemoryBudget, MemoryReservation};
pub use module::{
    ComponentHealth, HealthRegistry, HealthReport, HealthStatus, InFlightGuard, ModuleCategory,
    ModuleRegistry, ModuleStatus, ShutdownCoordinator,
};
pub use secret::{Secret, SecretBytes, SecretString, REDACTED_MARKER};
pub use tasks::{
    BackgroundTaskRegistry, TaskInfo, TaskKind, TaskLogEntry, TaskReporter, TaskStatus,
};
pub use temporal::{parse_iso8601_instant, Iso8601Temporal, IsoDuration};
pub use tokio_util::sync::{CancellationToken, DropGuard};
pub use validation::{
    validate_identifier, validate_layer_group_name, validate_layer_name,
    validate_safe_relative_path, validate_store_name, validate_style_name,
    validate_workspace_name, MAX_ENTITY_NAME_LEN, RESERVED_WORKSPACE_NAMES,
};
