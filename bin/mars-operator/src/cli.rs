//! CLI surface: long-running operator + `print-crd` / `print-clusterrole`
//! for chart drift checks.

use std::net::SocketAddr;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum LogFormat {
    Json,
    Text,
}

impl LogFormat {
    pub(crate) fn is_json(self) -> bool {
        matches!(self, LogFormat::Json)
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "mars-operator",
    version,
    about = "Kubernetes operator for MarsService resources."
)]
pub(crate) struct Cli {
    /// Bind address for /metrics.
    #[arg(long, env = "MARS_OPERATOR_METRICS_ADDR", default_value = "0.0.0.0:9090")]
    pub(crate) metrics_addr: SocketAddr,

    /// Bind address for /healthz and /readyz.
    #[arg(long, env = "MARS_OPERATOR_HEALTH_ADDR", default_value = "0.0.0.0:8081")]
    pub(crate) health_addr: SocketAddr,

    /// Enable leader election. Required when running >1 replica.
    #[arg(
        long,
        env = "MARS_OPERATOR_LEADER_ELECT",
        default_value_t = true,
        action = clap::ArgAction::Set,
    )]
    pub(crate) leader_elect: bool,

    /// Namespace to coordinate leader-election Lease in.
    #[arg(long, env = "MARS_OPERATOR_NAMESPACE", default_value = "mars-system")]
    pub(crate) namespace: String,

    /// Scope the MarsService watch and child reconcile to a single namespace.
    /// When unset (default), the operator watches every namespace and uses a
    /// ClusterRole. When set, the operator uses `Api::namespaced` for the
    /// MarsService controller and its children, and the chart binds a Role
    /// (one operator install per tenant namespace). The cluster-scoped
    /// `MarsServiceCluster` controller is disabled in namespace mode; the
    /// cluster catalogs must be provisioned out-of-band by an operator with
    /// cluster-wide permissions, or pre-staged by an admin.
    #[arg(long, env = "MARS_OPERATOR_WATCH_NAMESPACE")]
    pub(crate) watch_namespace: Option<String>,

    /// Log level (e.g. info, debug). Accepts standard `RUST_LOG`-style filters.
    #[arg(long, env = "MARS_OPERATOR_LOG_LEVEL", default_value = "info")]
    pub(crate) log_level: String,

    /// Log format.
    #[arg(long, env = "MARS_OPERATOR_LOG_FORMAT", value_enum, default_value_t = LogFormat::Json)]
    pub(crate) log_format: LogFormat,

    /// Container repository the operator constructs runtime/compiler image
    /// references against. The tag is always the operator's own version, so
    /// operator vX.Y.Z runs mars vX.Y.Z. Override only for air-gap mirrors.
    #[arg(long, env = "MARS_RUNTIME_IMAGE_REPOSITORY", default_value = "ghcr.io/bhark/mars")]
    pub(crate) runtime_image_repository: String,

    #[command(subcommand)]
    pub(crate) command: Option<Command>,
}

#[derive(Debug, Subcommand)]
#[allow(clippy::enum_variant_names)]
pub(crate) enum Command {
    /// Print the MarsService CRD to stdout as YAML.
    PrintCrd {
        /// Replace the inlined `mars-config` JsonSchema for the catalog
        /// defaults with the `x-kubernetes-preserve-unknown-fields: true`
        /// stub. Trades structural admission for a smaller CRD payload.
        /// Used by the Helm chart escape hatch.
        #[arg(long)]
        preserve_unknown_fields: bool,
    },
    /// Print the operator ClusterRole (Helm template) to stdout as YAML.
    #[command(name = "print-clusterrole")]
    PrintClusterRole,
    /// Print the operator namespace-scoped Role (Helm template) to stdout
    /// as YAML. Used by `operator.scope: namespace` chart installs.
    #[command(name = "print-role")]
    PrintRole,
}

#[cfg(test)]
mod tests;
