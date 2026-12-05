//! Structured security & administrative audit logging (`AUD-01`..`AUD-05`).
//!
//! Automatically redacts secrets from before/after JSON diffs, detail strings, and metadata
//! via [`LogRedactor`] before writing to pluggable [`AuditSink`] backends.

use crate::hardening::LogRedactor;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use gs_kernel::{AuthMethod, GsResult, RequestContext, SecurityPrincipal, UserId};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use uuid::Uuid;

/// High-level audit event category (`AUD-01`..`AUD-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditCategory {
    Authentication,
    Authorization,
    CatalogMutation,
    SecurityConfig,
    DataAccess,
    System,
}

/// Outcome of an audited action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    Success,
    Failure,
    Denied,
}

/// Immutable structured audit record (`AUD-01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditRecord {
    pub id: Uuid,
    pub timestamp: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<Uuid>,
    pub category: AuditCategory,
    pub action: String,
    pub outcome: AuditOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<UserId>,
    pub actor_username: String,
    pub auth_method: AuthMethod,
    pub client_ip: IpAddr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_state: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_state: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, Value>,
}

impl AuditRecord {
    /// Create a scrubbed copy of this record with all secret tokens/passwords redacted (`SEC-11`).
    #[must_use]
    pub fn redacted(&self, redactor: &LogRedactor) -> Self {
        let mut clone = self.clone();
        clone.before_state = clone.before_state.as_ref().map(|v| redactor.redact_json(v));
        clone.after_state = clone.after_state.as_ref().map(|v| redactor.redact_json(v));
        clone.detail = clone.detail.as_deref().map(|s| redactor.redact_text(s));
        clone.metadata = clone
            .metadata
            .into_iter()
            .map(|(k, v)| (k, redactor.redact_json(&v)))
            .collect();
        clone
    }
}

/// Filter criteria for querying and exporting audit logs (`AUD-04`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditQueryFilter {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub actor_username: Option<String>,
    pub category: Option<AuditCategory>,
    pub action_prefix: Option<String>,
    pub outcome: Option<AuditOutcome>,
    pub resource_type: Option<String>,
    pub offset: usize,
    pub limit: Option<usize>,
}

impl AuditQueryFilter {
    #[must_use]
    pub fn matches(&self, rec: &AuditRecord) -> bool {
        if self.from.is_some_and(|from| rec.timestamp < from) {
            return false;
        }
        if self.to.is_some_and(|to| rec.timestamp > to) {
            return false;
        }
        if self
            .actor_username
            .as_deref()
            .is_some_and(|actor| !rec.actor_username.eq_ignore_ascii_case(actor))
        {
            return false;
        }
        if self.category.is_some_and(|cat| rec.category != cat) {
            return false;
        }
        if self
            .action_prefix
            .as_deref()
            .is_some_and(|prefix| !rec.action.starts_with(prefix))
        {
            return false;
        }
        if self.outcome.is_some_and(|out| rec.outcome != out) {
            return false;
        }
        if self
            .resource_type
            .as_deref()
            .is_some_and(|rtype| rec.resource_type.as_deref() != Some(rtype))
        {
            return false;
        }
        true
    }
}

/// Audit log retention and ACL denial sampling configuration (`AUD-03`, `AUD-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditRetentionPolicy {
    /// Minimum retention window in days before records may be purged (`AUD-05`).
    pub retention_days: u32,
    /// Sampling rate in `0.0..=1.0` for high-volume ACL denial events (`AUD-03`).
    pub acl_denial_sample_rate: f64,
}

impl Default for AuditRetentionPolicy {
    fn default() -> Self {
        Self {
            retention_days: 90,
            acl_denial_sample_rate: 1.0,
        }
    }
}

/// Pluggable destination for structured [`AuditRecord`] persistence or streaming (`AUD-01`).
#[async_trait]
pub trait AuditSink: Send + Sync + std::fmt::Debug {
    async fn write(&self, record: &AuditRecord) -> GsResult<()>;
}

/// Thread-safe in-memory [`AuditSink`] supporting query, NDJSON export, and retention purging (`AUD-04`, `AUD-05`).
#[derive(Debug)]
pub struct InMemoryAuditSink {
    max_entries: usize,
    records: RwLock<Vec<AuditRecord>>,
}

impl Default for InMemoryAuditSink {
    fn default() -> Self {
        Self::new(10_000)
    }
}

impl InMemoryAuditSink {
    #[must_use]
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            records: RwLock::new(Vec::new()),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.records.read().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.read().is_empty()
    }

    /// Query matching records ordered newest-first (`AUD-04`).
    #[must_use]
    pub fn query(&self, filter: &AuditQueryFilter) -> Vec<AuditRecord> {
        let guard = self.records.read();
        let iter = guard
            .iter()
            .rev()
            .filter(|r| filter.matches(r))
            .skip(filter.offset);
        match filter.limit {
            Some(lim) => iter.take(lim).cloned().collect(),
            None => iter.cloned().collect(),
        }
    }

    /// Export matching audit records as newline-delimited JSON (NDJSON) (`AUD-04`).
    #[must_use]
    pub fn export_ndjson(&self, filter: &AuditQueryFilter) -> String {
        let items = self.query(filter);
        let mut lines = Vec::with_capacity(items.len());
        for item in &items {
            if let Ok(line) = serde_json::to_string(item) {
                lines.push(line);
            }
        }
        lines.join("\n")
    }

    /// Purge records older than `policy.retention_days` relative to `now`, returning purged count (`AUD-05`).
    pub fn purge_expired(&self, policy: &AuditRetentionPolicy, now: DateTime<Utc>) -> usize {
        let cutoff = now - Duration::days(i64::from(policy.retention_days));
        let mut guard = self.records.write();
        let before = guard.len();
        guard.retain(|r| r.timestamp >= cutoff);
        before.saturating_sub(guard.len())
    }
}

#[async_trait]
impl AuditSink for InMemoryAuditSink {
    async fn write(&self, record: &AuditRecord) -> GsResult<()> {
        let mut guard = self.records.write();
        if guard.len() >= self.max_entries {
            let overflow = guard.len() - self.max_entries + 1;
            guard.drain(0..overflow);
        }
        guard.push(record.clone());
        Ok(())
    }
}

/// [`AuditSink`] emitting structured JSON events through `tracing` (`target = "gs_audit"`).
#[derive(Debug, Default, Clone, Copy)]
pub struct TracingAuditSink;

#[async_trait]
impl AuditSink for TracingAuditSink {
    async fn write(&self, record: &AuditRecord) -> GsResult<()> {
        let payload = serde_json::to_string(record).unwrap_or_else(|_| "{}".to_owned());
        tracing::info!(
            target: "gs_audit",
            audit_id = %record.id,
            category = ?record.category,
            action = %record.action,
            outcome = ?record.outcome,
            actor = %record.actor_username,
            client_ip = %record.client_ip,
            record_json = %payload,
            "security audit event"
        );
        Ok(())
    }
}

/// Structured audit logger handling secret redaction, ACL denial sampling, and multi-sink fan-out (`AUD-01`..`AUD-05`).
#[derive(Debug)]
pub struct AuditLogger {
    sinks: Vec<Arc<dyn AuditSink>>,
    retention: AuditRetentionPolicy,
    redactor: LogRedactor,
    acl_denial_counter: AtomicU64,
}

impl AuditLogger {
    #[must_use]
    pub fn new(sinks: Vec<Arc<dyn AuditSink>>, retention: AuditRetentionPolicy) -> Self {
        Self {
            sinks,
            retention,
            redactor: LogRedactor::new(),
            acl_denial_counter: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn with_sink(sink: Arc<dyn AuditSink>) -> Self {
        Self::new(vec![sink], AuditRetentionPolicy::default())
    }

    #[must_use]
    pub fn retention_policy(&self) -> &AuditRetentionPolicy {
        &self.retention
    }

    /// Redact secrets and dispatch `record` to every registered sink.
    pub async fn record(&self, record: AuditRecord) -> GsResult<()> {
        let clean = record.redacted(&self.redactor);
        for sink in &self.sinks {
            sink.write(&clean).await?;
        }
        Ok(())
    }

    /// Record a successful authentication event (`AUD-02`).
    pub async fn log_login_success(
        &self,
        principal: &SecurityPrincipal,
        client_ip: IpAddr,
        request_id: Option<Uuid>,
    ) -> GsResult<()> {
        self.record(AuditRecord {
            id: Uuid::now_v7(),
            timestamp: Utc::now(),
            request_id,
            category: AuditCategory::Authentication,
            action: "auth.login".to_owned(),
            outcome: AuditOutcome::Success,
            actor_id: principal.user_id,
            actor_username: principal.username.clone(),
            auth_method: principal.auth_method,
            client_ip,
            resource_type: Some("session".to_owned()),
            resource_id: None,
            before_state: None,
            after_state: None,
            detail: None,
            metadata: BTreeMap::new(),
        })
        .await
    }

    /// Record a failed authentication attempt (`AUD-02`).
    pub async fn log_login_failure(
        &self,
        username: impl Into<String>,
        auth_method: AuthMethod,
        client_ip: IpAddr,
        reason: impl Into<String>,
        request_id: Option<Uuid>,
    ) -> GsResult<()> {
        self.record(AuditRecord {
            id: Uuid::now_v7(),
            timestamp: Utc::now(),
            request_id,
            category: AuditCategory::Authentication,
            action: "auth.login".to_owned(),
            outcome: AuditOutcome::Failure,
            actor_id: None,
            actor_username: username.into(),
            auth_method,
            client_ip,
            resource_type: Some("session".to_owned()),
            resource_id: None,
            before_state: None,
            after_state: None,
            detail: Some(reason.into()),
            metadata: BTreeMap::new(),
        })
        .await
    }

    /// Record a sampled ACL denial event (`AUD-03`).
    ///
    /// Returns `Ok(true)` if the event was emitted, or `Ok(false)` if skipped by sampling.
    pub async fn log_acl_denial(
        &self,
        ctx: &RequestContext,
        resource_type: impl Into<String>,
        resource_id: impl Into<String>,
        action: impl Into<String>,
        reason: impl Into<String>,
    ) -> GsResult<bool> {
        let rate = self.retention.acl_denial_sample_rate.clamp(0.0, 1.0);
        if rate <= 0.0 {
            return Ok(false);
        }
        if rate < 1.0 {
            let seq = self.acl_denial_counter.fetch_add(1, Ordering::Relaxed);
            let stride = (1.0 / rate).round().max(1.0) as u64;
            if seq % stride != 0 {
                return Ok(false);
            }
        }
        self.record(AuditRecord {
            id: Uuid::now_v7(),
            timestamp: Utc::now(),
            request_id: Some(ctx.request_id),
            category: AuditCategory::Authorization,
            action: action.into(),
            outcome: AuditOutcome::Denied,
            actor_id: ctx.principal.user_id,
            actor_username: ctx.principal.username.clone(),
            auth_method: ctx.principal.auth_method,
            client_ip: ctx.client_ip,
            resource_type: Some(resource_type.into()),
            resource_id: Some(resource_id.into()),
            before_state: None,
            after_state: None,
            detail: Some(reason.into()),
            metadata: BTreeMap::new(),
        })
        .await?;
        Ok(true)
    }

    /// Record a catalog or security configuration mutation with scrubbed before/after state (`AUD-01`).
    #[allow(clippy::too_many_arguments)]
    pub async fn log_mutation(
        &self,
        ctx: &RequestContext,
        category: AuditCategory,
        action: impl Into<String>,
        resource_type: impl Into<String>,
        resource_id: impl Into<String>,
        before_state: Option<Value>,
        after_state: Option<Value>,
    ) -> GsResult<()> {
        self.record(AuditRecord {
            id: Uuid::now_v7(),
            timestamp: Utc::now(),
            request_id: Some(ctx.request_id),
            category,
            action: action.into(),
            outcome: AuditOutcome::Success,
            actor_id: ctx.principal.user_id,
            actor_username: ctx.principal.username.clone(),
            auth_method: ctx.principal.auth_method,
            client_ip: ctx.client_ip,
            resource_type: Some(resource_type.into()),
            resource_id: Some(resource_id.into()),
            before_state,
            after_state,
            detail: None,
            metadata: BTreeMap::new(),
        })
        .await
    }
}
