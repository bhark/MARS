//! debug-only CPU profiling endpoint.
//!
//! gated by `cargo build --features pprof`. when off, this module is empty
//! and the runtime never references it. when on, a separate axum server is
//! bound on `observability.debug_pprof_listen` exposing:
//!
//!   GET /debug/pprof/profile?seconds=N&frequency=N
//!       -> pprof protobuf, suitable for `go tool pprof`
//!   GET /debug/pprof/flamegraph?seconds=N&frequency=N
//!       -> svg flamegraph
//!
//! the address is meant for cluster-internal access. the operator decides
//! whether to expose it via Service / Ingress. defaults: seconds=30,
//! frequency=199Hz; both clamped (seconds 1..=120, frequency 1..=999).
//!
//! a tokio Mutex coalesces concurrent profile requests so we never run two
//! ProfilerGuards at once - their handlers would fight over the same per-
//! thread state and produce empty profiles.

#![cfg(feature = "pprof")]

use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use serde::Deserialize;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

const DEFAULT_SECONDS: u64 = 30;
const MAX_SECONDS: u64 = 120;
const DEFAULT_FREQUENCY: i32 = 199;
const MAX_FREQUENCY: i32 = 999;

#[derive(Clone)]
struct PprofState {
    profile_lock: Arc<Mutex<()>>,
}

#[derive(Debug, Deserialize)]
struct ProfileParams {
    #[serde(default)]
    seconds: Option<u64>,
    #[serde(default)]
    frequency: Option<i32>,
}

/// bind the pprof listener and serve until shutdown. returns `Ok(())` if
/// the listener is not configured (no-op) or if it shuts down cleanly.
/// `allow_non_loopback` mirrors the config opt-in; when set on a non-loopback
/// bind we emit a loud one-time WARN naming the explicit policy override so
/// the operator's choice is auditable in the logs.
pub(crate) async fn serve(listen: Option<&str>, allow_non_loopback: bool, shutdown: CancellationToken) -> Result<()> {
    let Some(raw) = listen else { return Ok(()) };
    let addr = SocketAddr::from_str(raw).map_err(|e| anyhow!("parse debug_pprof_listen {raw:?}: {e}"))?;
    if !addr.ip().is_loopback() && allow_non_loopback {
        tracing::warn!(
            addr = %addr,
            "pprof: binding non-loopback address via observability.debug_pprof_allow_non_loopback opt-in; \
             ensure external network policy or auth gates the port"
        );
    }

    let state = PprofState {
        profile_lock: Arc::new(Mutex::new(())),
    };
    let app = Router::new()
        .route("/debug/pprof/profile", get(profile))
        .route("/debug/pprof/flamegraph", get(flamegraph))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| anyhow!("bind debug listener {addr}: {e}"))?
        .tap_io(|s| {
            if let Err(err) = s.set_nodelay(true) {
                tracing::warn!(error = %err, "pprof: set_nodelay failed on accepted connection");
            }
        });
    tracing::warn!(addr = %addr, "pprof debug listener active; do not expose to untrusted networks");
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
            tracing::info!("pprof: shutdown requested");
        })
        .await
        .map_err(|e| anyhow!("pprof serve: {e}"))?;
    Ok(())
}

async fn profile(State(state): State<PprofState>, Query(p): Query<ProfileParams>) -> Response {
    let (seconds, frequency) = resolve(p);
    let _guard = state.profile_lock.lock().await;
    let report = match collect(seconds, frequency).await {
        Ok(r) => r,
        Err(e) => return err_response(format!("profile: {e}")),
    };
    use pprof::protos::Message;
    let pb = match report.pprof() {
        Ok(pb) => pb,
        Err(e) => return err_response(format!("pprof encode: {e}")),
    };
    let mut buf = Vec::new();
    if let Err(e) = pb.write_to_vec(&mut buf) {
        return err_response(format!("protobuf encode: {e}"));
    }
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=mars.pb"),
    );
    (StatusCode::OK, h, buf).into_response()
}

async fn flamegraph(State(state): State<PprofState>, Query(p): Query<ProfileParams>) -> Response {
    let (seconds, frequency) = resolve(p);
    let _guard = state.profile_lock.lock().await;
    let report = match collect(seconds, frequency).await {
        Ok(r) => r,
        Err(e) => return err_response(format!("flamegraph: {e}")),
    };
    let mut svg = Vec::new();
    if let Err(e) = report.flamegraph(&mut svg) {
        return err_response(format!("flamegraph render: {e}"));
    }
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/svg+xml"));
    (StatusCode::OK, h, svg).into_response()
}

fn resolve(p: ProfileParams) -> (u64, i32) {
    let seconds = p.seconds.unwrap_or(DEFAULT_SECONDS).clamp(1, MAX_SECONDS);
    let frequency = p.frequency.unwrap_or(DEFAULT_FREQUENCY).clamp(1, MAX_FREQUENCY);
    (seconds, frequency)
}

async fn collect(seconds: u64, frequency: i32) -> Result<pprof::Report> {
    let guard = pprof::ProfilerGuardBuilder::default()
        .frequency(frequency)
        // libc/libgcc/vdso symbols are noise in a flamegraph and prevent us
        // from getting useful stack roots; skip the standard set pprof ships.
        .blocklist(&["libc", "libgcc", "pthread", "vdso"])
        .build()
        .map_err(|e| anyhow!("ProfilerGuardBuilder::build: {e}"))?;
    tokio::time::sleep(Duration::from_secs(seconds)).await;
    guard.report().build().map_err(|e| anyhow!("guard.report.build: {e}"))
}

fn err_response(msg: String) -> Response {
    tracing::warn!(error = %msg, "pprof endpoint error");
    (StatusCode::INTERNAL_SERVER_ERROR, msg).into_response()
}
