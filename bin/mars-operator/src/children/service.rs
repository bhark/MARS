//! Runtime Services. The user-facing ClusterIP Service load-balances client
//! traffic; the headless governing Service backs the runtime StatefulSet's
//! `serviceName` (per-pod DNS identity).

use k8s_openapi::api::core::v1::{Service, ServicePort, ServiceSpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;

use crate::children::labels::{self, COMPONENT_RUNTIME, runtime_governing_service_name, runtime_service_name};
use crate::crd::spec::MarsService;
use crate::error::Result;

pub(crate) fn build(cr: &MarsService, owner_ref: OwnerReference) -> Result<Service> {
    let svc = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| crate::error::OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr.metadata.namespace.clone();
    let labels_map = labels::labels(&svc, COMPONENT_RUNTIME);

    let user_annotations = cr.spec.runtime.service.annotations.clone();
    let annotations = if user_annotations.is_empty() {
        None
    } else {
        Some(user_annotations)
    };

    Ok(Service {
        metadata: ObjectMeta {
            name: Some(runtime_service_name(&svc)),
            namespace: ns,
            labels: Some(labels_map),
            annotations,
            owner_references: Some(vec![owner_ref]),
            ..Default::default()
        },
        spec: Some(ServiceSpec {
            type_: Some(cr.spec.runtime.service.service_type.clone()),
            selector: Some(labels::selector(&svc, COMPONENT_RUNTIME)),
            ports: Some(vec![ServicePort {
                name: Some("http".into()),
                port: cr.spec.runtime.service.port,
                target_port: Some(IntOrString::String("http".into())),
                protocol: Some("TCP".into()),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    })
}

/// Headless governing Service for the runtime StatefulSet. `clusterIP: None`
/// means kube-proxy does not allocate a VIP; DNS resolves directly to pod
/// IPs. `publish_not_ready_addresses: true` keeps DNS records visible while
/// pods are still warming so peers (and StatefulSet bookkeeping) can locate
/// them before readiness flips.
pub(crate) fn build_governing(cr: &MarsService, owner_ref: OwnerReference) -> Result<Service> {
    let svc = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| crate::error::OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr.metadata.namespace.clone();
    let labels_map = labels::labels(&svc, COMPONENT_RUNTIME);

    Ok(Service {
        metadata: ObjectMeta {
            name: Some(runtime_governing_service_name(&svc)),
            namespace: ns,
            labels: Some(labels_map),
            owner_references: Some(vec![owner_ref]),
            ..Default::default()
        },
        spec: Some(ServiceSpec {
            cluster_ip: Some("None".into()),
            selector: Some(labels::selector(&svc, COMPONENT_RUNTIME)),
            publish_not_ready_addresses: Some(true),
            ports: Some(vec![ServicePort {
                name: Some("http".into()),
                port: cr.spec.runtime.service.port,
                target_port: Some(IntOrString::String("http".into())),
                protocol: Some("TCP".into()),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests;
