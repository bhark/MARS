//! Runtime workload CR fields.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::k8s::{EnvFromSourceSpec, EnvVarSpec, ResourceRequirementsSpec, TolerationSpec};
use super::service_monitor::ServiceMonitorSpec;

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeSpec {
    #[serde(default = "default_runtime_replicas")]
    pub(crate) replicas: i32,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) resources: Option<ResourceRequirementsSpec>,

    #[serde(default)]
    pub(crate) cache: RuntimeCacheSpec,

    #[serde(default)]
    pub(crate) service: RuntimeServiceSpec,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) env: Vec<EnvVarSpec>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) env_from: Vec<EnvFromSourceSpec>,

    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) node_selector: std::collections::BTreeMap<String, String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) tolerations: Vec<TolerationSpec>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "super::schema::preserve_unknown_fields_optional")]
    pub(crate) affinity: Option<serde_json::Value>,

    /// Extra `corev1.Volume` entries appended to the runtime pod spec after
    /// the operator-managed volumes (config, cache, optional artifact-store).
    /// Opaque in the CRD schema and validated at reconcile time; the names
    /// must not collide with the reserved internals (`config`, `cache`,
    /// `artifact-store`). Primary use: mounting Secrets/ConfigMaps/PVCs of
    /// custom font files so `service.fonts.paths` can pick them up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "super::schema::preserve_unknown_fields_array")]
    pub(crate) extra_volumes: Vec<serde_json::Value>,

    /// Extra `corev1.VolumeMount` entries appended to the runtime container.
    /// Each entry must reference a volume name defined in `extraVolumes` (or
    /// a reserved internal one). Validated at reconcile time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "super::schema::preserve_unknown_fields_array")]
    pub(crate) extra_volume_mounts: Vec<serde_json::Value>,

    /// Override for the runtime PodDisruptionBudget. When omitted, the
    /// operator auto-creates a PDB with `maxUnavailable: 1` for any
    /// multi-replica runtime (`replicas > 1`) and creates none for a single
    /// replica. Setting this field replaces that default with the given
    /// spec; clearing it restores the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pod_disruption_budget: Option<PodDisruptionBudgetSpec>,

    /// Pod lifecycle / drain knobs. `preStopSleepSeconds` gives the kubelet
    /// time to depopulate Service endpoints before the container sees
    /// SIGTERM (so in-flight tile requests are not steered into a draining
    /// pod). `terminationGracePeriodSeconds` is the cap on the whole
    /// SIGTERM->SIGKILL window and must be strictly greater than the
    /// preStop sleep so the binary actually gets a chance to drain.
    #[serde(default)]
    pub(crate) lifecycle: LifecycleSpec,

    /// Startup probe gates readiness past cold-fetch. The runtime can take
    /// noticeable time on the first manifest pull + cache warm; without a
    /// startup probe the kubelet would either restart the pod (if
    /// liveness's failure budget is too small) or hold readiness flapping.
    /// Defaults give a generous (5 min) window for cold start.
    #[serde(default)]
    pub(crate) startup_probe: StartupProbeSpec,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LifecycleSpec {
    #[serde(default = "default_pre_stop_sleep_seconds")]
    pub(crate) pre_stop_sleep_seconds: i64,
    #[serde(default = "default_termination_grace_period_seconds")]
    pub(crate) termination_grace_period_seconds: i64,
}

impl Default for LifecycleSpec {
    fn default() -> Self {
        Self {
            pre_stop_sleep_seconds: default_pre_stop_sleep_seconds(),
            termination_grace_period_seconds: default_termination_grace_period_seconds(),
        }
    }
}

fn default_pre_stop_sleep_seconds() -> i64 {
    // long enough for the slowest Service-endpoints reconcile + iptables
    // sync on a busy node; short enough that rolling deploys stay snappy.
    10
}

fn default_termination_grace_period_seconds() -> i64 {
    // pre-stop sleep + a conservative drain budget for in-flight tile
    // renders (heavy raster + many features can run several seconds each).
    60
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartupProbeSpec {
    #[serde(default = "default_startup_period_seconds")]
    pub(crate) period_seconds: i32,
    #[serde(default = "default_startup_failure_threshold")]
    pub(crate) failure_threshold: i32,
}

impl Default for StartupProbeSpec {
    fn default() -> Self {
        Self {
            period_seconds: default_startup_period_seconds(),
            failure_threshold: default_startup_failure_threshold(),
        }
    }
}

fn default_startup_period_seconds() -> i32 {
    5
}

fn default_startup_failure_threshold() -> i32 {
    // 5s * 60 = 300s cold-start budget (cache warm + first manifest fetch).
    60
}

/// Schema-friendly mirror of the relevant subset of upstream
/// `PodDisruptionBudgetSpec`. `min_available` and `max_unavailable` are
/// mutually exclusive; the apiserver validates this, so we do not.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PodDisruptionBudgetSpec {
    /// Integer (`"2"`) or percentage string (`"50%"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) min_available: Option<String>,
    /// Integer (`"1"`) or percentage string (`"50%"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) max_unavailable: Option<String>,
}

fn default_runtime_replicas() -> i32 {
    2
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeCacheSpec {
    #[serde(default = "default_runtime_cache_size")]
    pub(crate) size_limit: String,
    #[serde(default)]
    pub(crate) storage_class: String,
}

impl Default for RuntimeCacheSpec {
    fn default() -> Self {
        Self {
            size_limit: default_runtime_cache_size(),
            storage_class: String::new(),
        }
    }
}

fn default_runtime_cache_size() -> String {
    "1Gi".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeServiceSpec {
    #[serde(default = "default_service_type")]
    pub(crate) service_type: String,
    #[serde(default = "default_service_port")]
    pub(crate) port: i32,
    /// Extra annotations to set on the runtime Service. Useful for ingress
    /// controllers or cloud-LB hints. Passed through verbatim.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) annotations: std::collections::BTreeMap<String, String>,
    /// Optional `monitoring.coreos.com/v1/ServiceMonitor` sibling for the
    /// runtime Service. Absent or `enabled: false` means the operator does
    /// not create one. The operator probes the cluster for the CRD before
    /// applying so this is safe to leave configured on clusters where
    /// prometheus-operator is not installed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) service_monitor: Option<ServiceMonitorSpec>,
}

impl Default for RuntimeServiceSpec {
    fn default() -> Self {
        Self {
            service_type: default_service_type(),
            port: default_service_port(),
            annotations: std::collections::BTreeMap::new(),
            service_monitor: None,
        }
    }
}

fn default_service_type() -> String {
    "ClusterIP".into()
}

fn default_service_port() -> i32 {
    8080
}
