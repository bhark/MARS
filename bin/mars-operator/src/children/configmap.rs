//! ConfigMap builder. The rendered `mars.json` carries `${VAR}` placeholders
//! verbatim so the pod's loader substitutes against the real environment at
//! startup.

use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::ConfigMap;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use serde_json::Value as JsonValue;

use crate::children::labels::{self, config_map_name};
use crate::crd::spec::MarsService;
use crate::error::Result;

/// Build the ConfigMap for a MarsService. Returns the configmap and the
/// content checksum (the operator surfaces this on pod-template annotations
/// so config edits roll the deployments). `config` is the operator-composed
/// `mars_config::Config` serialised to a `Value`.
pub(crate) fn build(cr: &MarsService, config: &JsonValue, owner_ref: OwnerReference) -> Result<(ConfigMap, String)> {
    let svc = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| crate::error::OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr.metadata.namespace.clone();

    let json = crate::config_json::canonicalize_json(config)?;
    let checksum = blake3::hash(json.as_bytes()).to_hex().to_string();

    let mut data: BTreeMap<String, String> = BTreeMap::new();
    data.insert("mars.json".into(), json);

    let cm = ConfigMap {
        metadata: ObjectMeta {
            name: Some(config_map_name(&svc)),
            namespace: ns,
            labels: Some(labels::labels(&svc, "config")),
            owner_references: Some(vec![owner_ref]),
            ..Default::default()
        },
        data: Some(data),
        ..Default::default()
    };

    Ok((cm, checksum))
}

#[cfg(test)]
mod tests;
