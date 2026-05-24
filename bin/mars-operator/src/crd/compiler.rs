//! Compiler workload CR fields.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::k8s::{EnvFromSourceSpec, EnvVarSpec, ResourceRequirementsSpec, TolerationSpec};
use super::runtime::PodDisruptionBudgetSpec;
use super::service_monitor::ServiceMonitorSpec;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompilerSpec {
    /// Resource requests/limits. Mirrors k8s ResourceRequirements but kept
    /// schema-friendly here so we never tie the CRD to a specific k8s-openapi
    /// minor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resources: Option<ResourceRequirementsSpec>,

    #[serde(default)]
    pub(crate) storage: CompilerStorageSpec,

    /// Metrics-only Service exposed in front of the compiler pod. Decoupled
    /// from the runtime Service so the operator can wire an opt-in
    /// ServiceMonitor for Prometheus scrape discovery against the compiler's
    /// own /metrics endpoint.
    #[serde(default)]
    pub(crate) service: CompilerServiceSpec,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) env: Vec<EnvVarSpec>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) env_from: Vec<EnvFromSourceSpec>,

    /// Optional ConfigMap (in the same namespace) carrying bitmap files
    /// referenced from styles via `FillPaint::Image { name }`. When set,
    /// the operator mounts it read-only at `/var/lib/mars/images`; the
    /// MARS config must point `compiler.images_dir` at the same path so
    /// the compiler resolves the names during pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) images_config_map: Option<String>,

    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) node_selector: std::collections::BTreeMap<String, String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) tolerations: Vec<TolerationSpec>,

    /// Opaque k8s Affinity. Mirrors the upstream `corev1.Affinity` shape;
    /// kube validates the structure server-side. Deserialised at build
    /// time so a malformed CR fails reconcile rather than the apiserver
    /// admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "super::schema::preserve_unknown_fields_optional")]
    pub(crate) affinity: Option<serde_json::Value>,

    /// Override for the compiler PodDisruptionBudget. The compiler is a
    /// singleton (`replicas: 1`, `strategy: Recreate`) and an in-flight
    /// compile interrupted by a voluntary disruption costs more than
    /// waiting for drain, so the operator defaults to a PDB with
    /// `maxUnavailable: 0`. Set this field to override (e.g.
    /// `maxUnavailable: "1"` for clusters that need drain-friendly
    /// behaviour); set `enabled: false` to skip the PDB entirely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pod_disruption_budget: Option<CompilerPodDisruptionBudgetSpec>,
}

/// Extends the runtime [`PodDisruptionBudgetSpec`] with an explicit `enabled`
/// flag. The compiler PDB defaults to enabled; a user that needs no PDB at
/// all (e.g. a single-node cluster that should always drain freely) sets
/// `enabled: false`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompilerPodDisruptionBudgetSpec {
    /// Disable the PDB entirely. `min_available` / `max_unavailable` are
    /// ignored when false.
    #[serde(default = "default_compiler_pdb_enabled")]
    pub(crate) enabled: bool,
    #[serde(flatten)]
    pub(crate) policy: PodDisruptionBudgetSpec,
}

fn default_compiler_pdb_enabled() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompilerServiceSpec {
    #[serde(default = "default_compiler_service_type")]
    pub(crate) service_type: String,
    #[serde(default = "default_compiler_service_port")]
    pub(crate) port: i32,
    /// Extra annotations to set on the compiler Service. Passed through
    /// verbatim.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) annotations: std::collections::BTreeMap<String, String>,
    /// Optional `monitoring.coreos.com/v1/ServiceMonitor` sibling for the
    /// compiler Service. Absent or `enabled: false` means the operator does
    /// not create one. The operator probes the cluster for the CRD before
    /// applying so this is safe to leave configured on clusters where
    /// prometheus-operator is not installed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) service_monitor: Option<ServiceMonitorSpec>,
}

impl Default for CompilerServiceSpec {
    fn default() -> Self {
        Self {
            service_type: default_compiler_service_type(),
            port: default_compiler_service_port(),
            annotations: std::collections::BTreeMap::new(),
            service_monitor: None,
        }
    }
}

fn default_compiler_service_type() -> String {
    "ClusterIP".into()
}

fn default_compiler_service_port() -> i32 {
    9090
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompilerStorageSpec {
    #[serde(default = "default_cache_size")]
    pub(crate) cache_size: String,
    #[serde(default = "default_work_size")]
    pub(crate) work_size: String,
    #[serde(default)]
    pub(crate) storage_class: String,
}

impl Default for CompilerStorageSpec {
    fn default() -> Self {
        Self {
            cache_size: default_cache_size(),
            work_size: default_work_size(),
            storage_class: String::new(),
        }
    }
}

fn default_cache_size() -> String {
    "1Gi".into()
}

fn default_work_size() -> String {
    "2Gi".into()
}
