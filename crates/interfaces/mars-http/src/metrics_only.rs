//! Slim HTTP listener exposing `/metrics`, `/healthz`, and `/readyz`.
//!
//! Used by sidecar-style binaries (the compiler) that have no manifest
//! semantics but still publish a Prometheus registry. The full router lives
//! in `lib.rs` and stays attached to a `Runtime`; this listener only needs
//! a `Metrics` handle and a `ReadyGate`, so it can run wherever those two
//! values are available.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::serve::ListenerExt;
use mars_observability::Metrics;
use tokio_util::sync::CancellationToken;

use crate::HttpError;
use crate::config::ServerConfig;
use crate::handlers::encode_metrics_response;

/// Lock-free flag the embedder flips once the sidecar's "ready" condition
/// is met (e.g. the compiler has published at least one manifest). The HTTP
/// `/readyz` handler reads it on every probe.
#[derive(Clone, Default)]
pub struct ReadyGate(Arc<AtomicBool>);

impl ReadyGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_ready(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_ready(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone)]
struct AppState {
    metrics: Metrics,
    ready: ReadyGate,
}

pub(crate) fn router(metrics: Metrics, ready: ReadyGate) -> Router {
    Router::new()
        .route("/metrics", get(handle_metrics))
        .route("/healthz", get(|| async { (StatusCode::OK, "ok") }))
        .route("/readyz", get(handle_ready))
        .with_state(AppState { metrics, ready })
}

async fn handle_metrics(State(state): State<AppState>) -> Response {
    encode_metrics_response(&state.metrics)
}

async fn handle_ready(State(state): State<AppState>) -> (StatusCode, &'static str) {
    if state.ready.is_ready() {
        (StatusCode::OK, "ok")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not ready")
    }
}

/// Bind the slim metrics router and serve until `shutdown` fires.
pub async fn serve_metrics_only(
    cfg: ServerConfig,
    metrics: Metrics,
    ready: ReadyGate,
    shutdown: CancellationToken,
) -> Result<(), HttpError> {
    let app = router(metrics, ready);
    // see lib.rs::serve for why TCP_NODELAY matters here.
    let listener = tokio::net::TcpListener::bind(cfg.listen)
        .await
        .map_err(|e| HttpError::Listen(format!("bind {}: {e}", cfg.listen)))?
        .tap_io(|s| {
            if let Err(err) = s.set_nodelay(true) {
                tracing::warn!(error = %err, "http: set_nodelay failed on accepted connection");
            }
        });
    tracing::info!(addr = %cfg.listen, "http: metrics-only listener up");
    axum::serve(listener, app.into_make_service())
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
            tracing::info!("http: metrics-only shutdown requested");
        })
        .await
        .map_err(|e| HttpError::Listen(e.to_string()))
}

#[cfg(test)]
mod tests;
