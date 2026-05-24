//! Cluster-scoped catalog CR shape: `MarsServiceClusterSpec` (carries the
//! `CustomResource` derive that generates `MarsServiceCluster`). One CR per
//! logical deployment cluster; per-namespace `MarsService` CRs reference it
//! via `spec.clusterRef` to compose their runtime `Config`.
//!
//! Most catalog-default fields are typed directly against `mars_config`'s
//! `JsonSchema`-deriving model, so the CRD admits structurally invalid
//! payloads at admission instead of at reconcile. The `sources_catalog`
//! entries remain opaque because each entry carries operator-only
//! `bootstrap` extras (admin credential refs, teardown policy) that sit
//! alongside `mars_config::Source` fields on the wire.

use kube::CustomResource;
use mars_config::{Artifacts, Compiler, Interfaces, Observability, Render, Reprojection};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::spec::Condition;

/// MarsServiceCluster - one cluster-scoped CR per logical deployment cluster.
#[derive(CustomResource, Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[kube(
    group = "mars.forn.dk",
    version = "v1alpha1",
    kind = "MarsServiceCluster",
    plural = "marsserviceclusters",
    shortname = "msvcc",
    status = "MarsServiceClusterStatus",
    printcolumn = r#"{"name":"Phase","type":"string","jsonPath":".status.phase"}"#,
    printcolumn = r#"{"name":"BootstrapReady","type":"string","jsonPath":".status.conditions[?(@.type==\"BootstrapReady\")].status"}"#,
    printcolumn = r#"{"name":"Age","type":"date","jsonPath":".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarsServiceClusterSpec {
    /// Logical source catalog. Each entry carries a stable `id`; per-service
    /// `MarsService.spec.sources` references those ids. Parsed at reconcile
    /// into `Vec<mars_config::Source>`. Held opaque because each entry's
    /// `bootstrap` block carries operator-only fields (admin credential
    /// refs, teardown policy) alongside the `mars_config::Source` shape.
    #[serde(default)]
    #[schemars(schema_with = "super::schema::preserve_unknown_fields_array")]
    pub(crate) sources_catalog: Vec<serde_json::Value>,

    /// Artifact store + cache.
    pub(crate) artifact_store: Artifacts,

    /// Cluster-default reprojection allowlist. Narrowed by
    /// `MarsService.spec.reprojection` at compose time via intersection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reprojection: Option<Reprojection>,

    /// Cluster-wide observability defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observability: Option<Observability>,

    /// Cluster-wide compiler/render tuning defaults consumed at compose time.
    #[serde(default)]
    pub(crate) defaults: ClusterDefaults,
}

/// Cluster-wide compiler/render tuning defaults consumed at compose time.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClusterDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) compiler: Option<Compiler>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) render: Option<Render>,

    /// `mars_config::Interfaces` overlay applied to every service that
    /// composes against this cluster. Per-service
    /// `MarsService.spec.interfaces` overrides it (whole-value overwrite).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) interfaces: Option<Interfaces>,
}

// secret-ref + teardown-policy types consumed by
// `MarsServiceCluster.spec.sourcesCatalog[].bootstrap`. kept here because the
// cluster catalog is their only consumer.

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SecretKeyRef {
    pub(crate) name: String,
    pub(crate) key: String,
}

/// Component-style admin credentials reference. Defaults match the
/// `*-superuser` Secret CNPG emits, which is the most common shape in
/// K8s-native Postgres deployments.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdminCredentialsRef {
    /// Name of the Secret holding the component-style admin credentials.
    pub(crate) secret_name: String,

    #[serde(default = "default_username_key")]
    pub(crate) username_key: String,

    #[serde(default = "default_password_key")]
    pub(crate) password_key: String,

    /// Override key for the host. Falls back to host parsed from the source DSN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) host_key: Option<String>,

    /// Override key for the port. Falls back to port parsed from the source DSN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) port_key: Option<String>,

    /// Override key for the database name. Falls back to dbname parsed from the source DSN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) database_key: Option<String>,
}

fn default_username_key() -> String {
    "username".into()
}

fn default_password_key() -> String {
    "password".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeardownPolicy {
    #[serde(default = "super::defaults::default_true")]
    pub(crate) slot: bool,
    #[serde(default = "super::defaults::default_true")]
    pub(crate) publication: bool,
    #[serde(default)]
    pub(crate) role: bool,
}

impl Default for TeardownPolicy {
    fn default() -> Self {
        Self {
            slot: true,
            publication: true,
            role: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarsServiceClusterStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observed_generation: Option<i64>,
    /// Conditions on the cluster CR. Currently emits a single `BootstrapReady`
    /// aggregate over every `sourcesCatalog[].bootstrap.enabled=true` entry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) conditions: Vec<Condition>,
    /// Per-source readiness detail. One entry per `bootstrap.enabled=true`
    /// catalog entry; consumers use this to project the aggregate condition
    /// onto the subset of sources a `MarsService` actually references.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sources: Vec<SourceStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceStatus {
    pub(crate) id: String,
    /// The runtime-password Secret the bootstrap Job + downstream MarsService
    /// pods consume has been observed. For managed sources this is the
    /// operator-generated Secret; for BYO sources it is the user-provided
    /// ref. Both must exist before pods can mount it.
    pub(crate) secret_ready: bool,
    /// Whether the current-plan-hash bootstrap Job has `status.succeeded >= 1`.
    /// The Job provisions the postgres role / slot / publication regardless
    /// of BYO vs managed credentials, so this is the gating signal for
    /// "MarsService runtime can actually connect".
    pub(crate) job_succeeded: bool,
    /// Name of the current-plan-hash bootstrap Job. `None` only when
    /// `apply_one` errored before creating it (e.g. admin DSN resolve
    /// failed). Catalog edits rotate the hash, so this field tracks the
    /// *current* plan's job, not historical Jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) job_name: Option<String>,
    pub(crate) last_transition_time: String,
}

#[cfg(test)]
impl MarsServiceClusterSpec {
    // test-only baseline with a structurally valid artifact_store. lets the
    // tests use `..MarsServiceClusterSpec::baseline_for_tests()` after the
    // wire shape moved to a typed Artifacts field.
    pub(crate) fn baseline_for_tests() -> Self {
        Self {
            sources_catalog: Vec::new(),
            artifact_store: mars_config::Artifacts {
                store: mars_config::ArtifactStore {
                    kind: "fs".into(),
                    path: Some("/tmp/mars-test".into()),
                    ..mars_config::ArtifactStore::default()
                },
                cache: mars_config::ArtifactCache {
                    path: "/tmp/mars-test-cache".into(),
                    max_size: "1GiB".into(),
                    trust_path_hash: true,
                },
            },
            reprojection: None,
            observability: None,
            defaults: ClusterDefaults::default(),
        }
    }
}

#[cfg(test)]
mod tests;
