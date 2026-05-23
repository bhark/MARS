//! Minimal mirror of `monitoring.coreos.com/v1/ServiceMonitor`. Used purely
//! as a wire type for SSA patches against the prometheus-operator CRD; the
//! operator does not publish this CRD itself, so `schema = "disabled"` keeps
//! the `JsonSchema` derive off and avoids the CRD-generation branch of
//! `kube::CustomResource`. Field set is intentionally minimal - extend only
//! when the runtime needs to set something new on the wire.

use k8s_openapi::apimachinery::pkg::apis::meta::v1::LabelSelector;
use kube::CustomResource;
use serde::{Deserialize, Serialize};

#[derive(CustomResource, Clone, Debug, Serialize, Deserialize)]
#[kube(
    group = "monitoring.coreos.com",
    version = "v1",
    kind = "ServiceMonitor",
    plural = "servicemonitors",
    namespaced,
    schema = "disabled"
)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServiceMonitorSpec {
    pub(crate) selector: LabelSelector,
    #[serde(default, skip_serializing_if = "NamespaceSelector::is_default")]
    pub(crate) namespace_selector: NamespaceSelector,
    pub(crate) endpoints: Vec<Endpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) job_label: Option<String>,
}

/// Empty by default - prometheus-operator interprets that as "scrape targets
/// in the ServiceMonitor's own namespace only", which is the behaviour we want.
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NamespaceSelector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) any: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) match_names: Vec<String>,
}

impl NamespaceSelector {
    fn is_default(&self) -> bool {
        self.any.is_none() && self.match_names.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Endpoint {
    /// Service port NAME (not number). Must match a `ports[].name` on the
    /// target Service.
    pub(crate) port: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) interval: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scrape_timeout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scheme: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) honor_labels: bool,
}
