//! Compiler mode: subscribe to the source change feed, build artifacts,
//! publish manifests. Also wires the all-in-one mode that runs compiler +
//! runtime in one process.

use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use mars_bin_shared::{build_pg_source, build_sources, build_store_and_publisher};
use mars_compiler::{Compiler, Deps as CompilerDeps};
use mars_config::Config;
use mars_http::ReadyGate;
use mars_store::ManifestStore;
use tokio_util::sync::CancellationToken;

use crate::boot::runtime;
use crate::composition;

/// Default compiler metrics listen address. Decoupled from the runtime's
/// :8080 so a single all-in-one process can host both without colliding.
const DEFAULT_METRICS_LISTEN: &str = "0.0.0.0:9090";

pub(crate) async fn run(cfg: Arc<Config>, shutdown: CancellationToken, metrics_http: bool) -> Result<()> {
    composition::validate_change_feed_config(&cfg)?;
    let topology = composition::build_replication_topology(&cfg)?;
    let pg_source = build_pg_source(&cfg, Some(topology)).await?;
    let registry = build_sources(&cfg, Some(pg_source.clone())).await?;
    let metrics = mars_observability::Metrics::new().context("init metrics")?;
    let (store, publisher) = build_store_and_publisher(&cfg, &metrics)?;

    let ready_gate = ReadyGate::new();
    let metrics_task = if metrics_http {
        let listen = resolve_metrics_listen(&cfg)?;
        let metrics = metrics.clone();
        let ready = ready_gate.clone();
        let shutdown = shutdown.clone();
        Some(tokio::spawn(async move {
            mars_http::serve_metrics_only(mars_http::ServerConfig { listen }, metrics, ready, shutdown).await
        }))
    } else {
        None
    };

    // flip /readyz to 200 once a manifest exists in the store; the gate is
    // sticky (compiler is a singleton so it never re-becomes unready).
    let readiness_task = tokio::spawn(watch_first_publish(publisher.clone(), ready_gate, shutdown.clone()));

    // Compiler::new takes Config by value; clone out of the Arc once at handoff.
    let compiler = Compiler::new(
        CompilerDeps {
            sources: Arc::new(registry),
            change_feed: pg_source.clone(),
            leader_lock: pg_source,
            store,
            manifest: publisher,
            metrics,
        },
        (*cfg).clone(),
    );
    let compiler_result = match compiler.run(shutdown.clone()).await {
        Ok(()) => Ok(()),
        Err(mars_compiler::CompilerError::NotLeader) => {
            tracing::info!("compiler: another instance is leader; exiting cleanly");
            Ok(())
        }
        Err(e) => Err(anyhow!(e)),
    };

    // signal the metrics listener to drain alongside the compiler. cancelling
    // here is idempotent with whatever caller triggered the original shutdown.
    shutdown.cancel();
    if let Some(handle) = metrics_task {
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "compiler metrics listener stopped with error"),
            Err(e) => tracing::warn!(error = %e, "compiler metrics listener panicked"),
        }
    }
    if let Err(e) = readiness_task.await {
        tracing::warn!(error = %e, "compiler readiness watcher panicked");
    }
    compiler_result
}

/// Poll the manifest store until it reports a published manifest, then flip
/// the gate to 200 on /readyz. Transient store errors are logged and
/// retried on the same cadence; readiness simply stays 503 in the meantime.
/// Exits early on shutdown.
async fn watch_first_publish(publisher: Arc<dyn ManifestStore>, ready: ReadyGate, shutdown: CancellationToken) {
    const POLL: Duration = Duration::from_secs(2);
    loop {
        match publisher.current().await {
            Ok(Some(_)) => {
                ready.set_ready();
                return;
            }
            Ok(None) => {}
            Err(e) => tracing::debug!(error = %e, "compiler readiness: store poll failed"),
        }
        tokio::select! {
            _ = shutdown.cancelled() => return,
            _ = tokio::time::sleep(POLL) => {}
        }
    }
}

pub(crate) async fn run_all_in_one(cfg: Arc<Config>, shutdown: CancellationToken) -> Result<()> {
    // spawn both halves so we can observe the first to finish and cancel the
    // shared shutdown *before* awaiting the survivor's drain. try_join! would
    // drop the survivor's future mid-await on a sibling failure, so its HTTP
    // graceful drain never runs. we want the survivor to see the cancellation
    // and shut down cleanly.
    // all-in-one skips the compiler's own /metrics listener: the runtime's
    // :8080 already exposes the shared registry.
    let mut compiler_handle = tokio::spawn(run(cfg.clone(), shutdown.clone(), false));
    let mut runtime_handle = tokio::spawn(runtime::run(cfg, shutdown.clone()));

    let first = tokio::select! {
        res = &mut compiler_handle => ("compiler", res),
        res = &mut runtime_handle => ("runtime", res),
    };
    shutdown.cancel();

    let (first_name, first_res) = first;
    let (compiler_res, runtime_res) = if first_name == "compiler" {
        (first_res, runtime_handle.await)
    } else {
        (compiler_handle.await, first_res)
    };

    flatten_join(compiler_res, "compiler")?;
    flatten_join(runtime_res, "runtime")?;
    Ok(())
}

fn flatten_join(res: Result<Result<()>, tokio::task::JoinError>, what: &str) -> Result<()> {
    match res {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.context(format!("{what} task"))),
        Err(e) => Err(anyhow!(e).context(format!("{what} task panicked"))),
    }
}

fn resolve_metrics_listen(cfg: &Config) -> Result<SocketAddr> {
    let raw = cfg
        .observability
        .metrics_listen
        .clone()
        .unwrap_or_else(|| DEFAULT_METRICS_LISTEN.to_owned());
    SocketAddr::from_str(&raw).with_context(|| format!("parse observability.metrics_listen {raw:?}"))
}
