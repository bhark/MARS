use serde::{Deserialize, Serialize};

/// Observability settings.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Observability {
    /// `info`, `debug`, ...
    #[serde(default)]
    pub log_level: Option<String>,
    /// `json` or `text`.
    #[serde(default)]
    pub log_format: Option<String>,
    /// Prometheus listen address.
    #[serde(default)]
    pub metrics_listen: Option<String>,
    /// OTLP tracing config.
    #[serde(default)]
    pub tracing: Option<TracingConfig>,
    /// Debug profiling listen address (e.g. `127.0.0.1:9095`). When `Some` and
    /// the binary is built with the `pprof` cargo feature, the runtime binds
    /// a second listener exposing `/debug/pprof/profile` and
    /// `/debug/pprof/flamegraph`. Validation refuses non-loopback addresses
    /// unless `debug_pprof_allow_non_loopback` is set; pprof reveals stack
    /// traces and memory layouts, so the default keeps it cluster-internal.
    #[serde(default)]
    pub debug_pprof_listen: Option<String>,
    /// Opt-in escape hatch: allow `debug_pprof_listen` to bind a non-loopback
    /// address. Off by default; setting `true` emits a WARN log at startup
    /// naming the explicit policy override. Use only when an external network
    /// policy or auth layer in front of MARS gates access to the pprof port.
    #[serde(default)]
    pub debug_pprof_allow_non_loopback: bool,
    /// Register `mars_layer_render_seconds{layer}`. Off by default: layer is
    /// an unbounded label and dense catalogs balloon the time-series count.
    /// Enable for a diagnosis window, not as a steady-state setting.
    #[serde(default)]
    pub per_layer_render_histogram: bool,
}

/// OTLP tracing configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TracingConfig {
    /// Tracing kind (`otlp`).
    #[serde(rename = "type")]
    pub kind: String,
    /// OTLP collector endpoint.
    pub endpoint: String,
    /// Sample rate.
    #[serde(default)]
    pub sample_rate: Option<f64>,
}
