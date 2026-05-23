//! Slim HTTP listener exposing only `/metrics` and `/healthz`.
//!
//! Used by sidecar-style binaries (the compiler) that have no manifest
//! semantics but still publish a Prometheus registry. The full router lives
//! in `lib.rs` and stays attached to a `Runtime`; this listener takes only a
//! `Metrics` handle, so it can run wherever a `mars_observability::Metrics`
//! is available.

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use mars_observability::Metrics;
use tokio_util::sync::CancellationToken;

use crate::HttpError;
use crate::config::ServerConfig;
use crate::handlers::encode_metrics_response;

pub(crate) fn router(metrics: Metrics) -> Router {
    Router::new()
        .route("/metrics", get(handle_metrics))
        .route("/healthz", get(|| async { (StatusCode::OK, "ok") }))
        .with_state(metrics)
}

async fn handle_metrics(State(metrics): State<Metrics>) -> Response {
    encode_metrics_response(&metrics)
}

/// Bind the slim metrics router and serve until `shutdown` fires.
pub async fn serve_metrics_only(
    cfg: ServerConfig,
    metrics: Metrics,
    shutdown: CancellationToken,
) -> Result<(), HttpError> {
    let app = router(metrics);
    let listener = tokio::net::TcpListener::bind(cfg.listen)
        .await
        .map_err(|e| HttpError::Listen(format!("bind {}: {e}", cfg.listen)))?;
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
