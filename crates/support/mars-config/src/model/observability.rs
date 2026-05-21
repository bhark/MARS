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
    /// `/debug/pprof/flamegraph`. Intended for cluster-internal access only;
    /// the operator is responsible for not exposing this address via Ingress.
    #[serde(default)]
    pub debug_pprof_listen: Option<String>,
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
