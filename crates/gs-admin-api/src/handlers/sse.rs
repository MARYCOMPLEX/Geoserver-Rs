//! Server-Sent Events (SSE) live streams for catalog changes, request waterfalls,
//! and structured logs (`API-25`, `OBS-06`).

use crate::dto::{CatalogSseEventDto, LiveRequestEventDto, LogEntryDto};
use crate::state::{catalog_event_to_sse, AdminState};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::stream::{self, Stream};
use serde::Deserialize;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// Optional query parameters for log streaming (`?level=INFO`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LogStreamQuery {
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Real-time catalog mutation SSE stream (`GET /api/v1/events/catalog`, `API-25`).
///
/// Honors `Last-Event-ID` header by replaying missed recent revisions from the bounded ring buffer.
#[utoipa::path(
    get,
    path = "/api/v1/events/catalog",
    tag = "Observability",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "SSE stream of CatalogSseEvent", content_type = "text/event-stream"))
)]
pub async fn catalog_events_sse(
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let last_rev: Option<u64> = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());

    let rx = state.events.subscribe();
    let replay: Vec<CatalogSseEventDto> = {
        let ring = state.recent_catalog_events.read();
        match last_rev {
            Some(since) => ring
                .iter()
                .filter(|e| e.revision > since)
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    };

    let replay_stream = stream::iter(replay.into_iter().map(|ev| {
        let json = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_owned());
        Ok::<Event, Infallible>(
            Event::default()
                .id(ev.revision.to_string())
                .event(ev.entity_type)
                .data(json),
        )
    }));

    let live_stream = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(envelope) => {
                    let ev = catalog_event_to_sse(&envelope);
                    let json = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_owned());
                    let sse = Event::default()
                        .id(ev.revision.to_string())
                        .event(ev.entity_type)
                        .data(json);
                    return Some((Ok::<Event, Infallible>(sse), rx));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });

    let combined = futures::StreamExt::chain(replay_stream, live_stream);
    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}

/// Real-time HTTP request waterfall SSE stream (`GET /api/v1/observability/live-stream`, `OBS-06`).
#[utoipa::path(
    get,
    path = "/api/v1/observability/live-stream",
    tag = "Observability",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "SSE stream of LiveRequestEvent", content_type = "text/event-stream"))
)]
pub async fn live_request_stream_sse(
    State(state): State<Arc<AdminState>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.live_request_tx.subscribe();
    let recent: Vec<LiveRequestEventDto> = state
        .recent_requests
        .read()
        .iter()
        .rev()
        .take(20)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    let replay_stream = stream::iter(recent.into_iter().map(|ev| {
        let id = ev.request_id.clone();
        let json = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_owned());
        Ok::<Event, Infallible>(Event::default().id(id).event("request").data(json))
    }));

    let live_stream = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let id = ev.request_id.clone();
                    let json = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_owned());
                    let sse = Event::default().id(id).event("request").data(json);
                    return Some((Ok::<Event, Infallible>(sse), rx));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });

    let combined = futures::StreamExt::chain(replay_stream, live_stream);
    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}

/// Live log stream (`GET /api/v1/observability/logs/stream` & `/api/v1/observability/logs`, `API-17`, `API-25`).
///
/// Serves `text/event-stream` by default (or JSON snapshot when `Accept: application/json` without
/// `text/event-stream` is requested on `/api/v1/observability/logs`).
#[utoipa::path(
    get,
    path = "/api/v1/observability/logs",
    tag = "Observability",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses((status = 200, description = "SSE stream or JSON array of LogEntry"))
)]
pub async fn observability_logs(
    State(state): State<Arc<AdminState>>,
    Query(q): Query<LogStreamQuery>,
    headers: HeaderMap,
) -> Response {
    let wants_json_only = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("application/json") && !a.contains("text/event-stream"));

    let min_rank = level_rank(q.level.as_deref().unwrap_or("TRACE"));

    if wants_json_only {
        let limit = q.limit.unwrap_or(200).clamp(1, 512);
        let entries: Vec<LogEntryDto> = state
            .recent_logs
            .read()
            .iter()
            .filter(|e| level_rank(&e.level) >= min_rank)
            .rev()
            .take(limit)
            .cloned()
            .collect();
        return Json(entries).into_response();
    }

    build_log_sse(state, min_rank).into_response()
}

/// Dedicated SSE endpoint matching `ui/src/api/sse.ts` (`GET /api/v1/observability/logs/stream`).
pub async fn observability_logs_stream(
    State(state): State<Arc<AdminState>>,
    Query(q): Query<LogStreamQuery>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let min_rank = level_rank(q.level.as_deref().unwrap_or("TRACE"));
    build_log_sse(state, min_rank)
}

fn build_log_sse(
    state: Arc<AdminState>,
    min_rank: u8,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.live_log_tx.subscribe();
    let recent: Vec<LogEntryDto> = state
        .recent_logs
        .read()
        .iter()
        .filter(|e| level_rank(&e.level) >= min_rank)
        .rev()
        .take(50)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    let replay_stream = stream::iter(recent.into_iter().map(|entry| {
        let json = serde_json::to_string(&entry).unwrap_or_else(|_| "{}".to_owned());
        Ok::<Event, Infallible>(Event::default().event("log").data(json))
    }));

    let live_stream = stream::unfold((rx, min_rank), |(mut rx, min_rank)| async move {
        loop {
            match rx.recv().await {
                Ok(entry) => {
                    if level_rank(&entry.level) < min_rank {
                        continue;
                    }
                    let json = serde_json::to_string(&entry).unwrap_or_else(|_| "{}".to_owned());
                    let sse = Event::default().event("log").data(json);
                    return Some((Ok::<Event, Infallible>(sse), (rx, min_rank)));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });

    let combined = futures::StreamExt::chain(replay_stream, live_stream);
    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
}

fn level_rank(level: &str) -> u8 {
    match level.trim().to_ascii_uppercase().as_str() {
        "ERROR" => 4,
        "WARN" | "WARNING" => 3,
        "INFO" => 2,
        "DEBUG" => 1,
        _ => 0,
    }
}
