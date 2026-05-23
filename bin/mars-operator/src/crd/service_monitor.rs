//! Shared opt-in ServiceMonitor config surfaced on per-workload Service specs.
//! Mirrors the prometheus-operator knobs we expose without coupling either
//! workload (runtime / compiler) to the other.
//!
//! Wire-level CR struct (`crd::external::service_monitor::ServiceMonitorSpec`)
//! is a different type: it serialises the spec sent to the apiserver. This
//! type is purely a CR config DTO.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServiceMonitorSpec {
    #[serde(default)]
    pub(crate) enabled: bool,
    /// Scrape interval (e.g. `"30s"`, `"1m"`). Falls back to the Prometheus
    /// instance's global default when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) interval: Option<String>,
    /// Per-scrape timeout (must be <= interval). Falls back to the Prometheus
    /// instance's global default when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scrape_timeout: Option<String>,
    /// Extra labels stamped on the ServiceMonitor metadata. Prometheus
    /// instances pick ServiceMonitors up via `serviceMonitorSelector`, so
    /// this is usually where you set things like `release: kube-prometheus-stack`.
    /// Merged on top of operator-managed labels (user wins on collision).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) labels: std::collections::BTreeMap<String, String>,
    /// Name of a Service label to use as the scraped metrics' `job` label.
    /// When unset, prometheus-operator synthesises one from the namespace and
    /// service name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) job_label: Option<String>,
}
