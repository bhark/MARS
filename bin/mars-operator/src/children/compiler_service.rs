//! Compiler ClusterIP Service. Fronts the compiler pod's metrics + healthz
//! port so a ServiceMonitor (and any cluster-internal probe) can address it
//! via a stable name. Annotations pass through verbatim.

use k8s_openapi::api::core::v1::{Service, ServicePort, ServiceSpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;

use crate::children::labels::{self, COMPONENT_COMPILER, compiler_service_name};
use crate::crd::spec::MarsService;
use crate::error::Result;

pub(crate) fn build(cr: &MarsService, owner_ref: OwnerReference) -> Result<Service> {
    let svc = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| crate::error::OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr.metadata.namespace.clone();
    let labels_map = labels::labels(&svc, COMPONENT_COMPILER);

    let user_annotations = cr.spec.compiler.service.annotations.clone();
    let annotations = if user_annotations.is_empty() {
        None
    } else {
        Some(user_annotations)
    };

    Ok(Service {
        metadata: ObjectMeta {
            name: Some(compiler_service_name(&svc)),
            namespace: ns,
            labels: Some(labels_map),
            annotations,
            owner_references: Some(vec![owner_ref]),
            ..Default::default()
        },
        spec: Some(ServiceSpec {
            type_: Some(cr.spec.compiler.service.service_type.clone()),
            selector: Some(labels::selector(&svc, COMPONENT_COMPILER)),
            ports: Some(vec![ServicePort {
                name: Some("metrics".into()),
                port: cr.spec.compiler.service.port,
                target_port: Some(IntOrString::String("metrics".into())),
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
