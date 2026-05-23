//! Optional `monitoring.coreos.com/v1/ServiceMonitor` siblings targeting the
//! per-workload Services so kube-prometheus-stack and similar discover scrape
//! targets without legacy `prometheus.io/*` annotations. Returns `None`
//! whenever the user has not opted in; the apply lane then garbage-collects
//! any sibling left behind by a previous `enabled: true` generation.

use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};

use crate::children::labels::{
    self, COMPONENT_COMPILER, COMPONENT_RUNTIME, compiler_service_name, runtime_service_name,
};
use crate::crd::external::service_monitor::ServiceMonitorSpec as ServiceMonitorWireSpec;
use crate::crd::external::service_monitor::{Endpoint, NamespaceSelector, ServiceMonitor};
use crate::crd::service_monitor::ServiceMonitorSpec;
use crate::crd::spec::MarsService;
use crate::error::{OperatorError, Result};

pub(crate) fn build_runtime(cr: &MarsService, owner_ref: OwnerReference) -> Result<Option<ServiceMonitor>> {
    let svc = cr_name(cr)?;
    let Some(sm_spec) = cr.spec.runtime.service.service_monitor.as_ref().filter(|s| s.enabled) else {
        return Ok(None);
    };
    Ok(Some(build_sibling(
        cr,
        &svc,
        COMPONENT_RUNTIME,
        &runtime_service_name(&svc),
        "http",
        sm_spec,
        owner_ref,
    )))
}

pub(crate) fn build_compiler(cr: &MarsService, owner_ref: OwnerReference) -> Result<Option<ServiceMonitor>> {
    let svc = cr_name(cr)?;
    let Some(sm_spec) = cr.spec.compiler.service.service_monitor.as_ref().filter(|s| s.enabled) else {
        return Ok(None);
    };
    Ok(Some(build_sibling(
        cr,
        &svc,
        COMPONENT_COMPILER,
        &compiler_service_name(&svc),
        "metrics",
        sm_spec,
        owner_ref,
    )))
}

fn build_sibling(
    cr: &MarsService,
    svc: &str,
    component: &str,
    service_name: &str,
    port_name: &str,
    sm_spec: &ServiceMonitorSpec,
    owner_ref: OwnerReference,
) -> ServiceMonitor {
    let ns = cr.metadata.namespace.clone();

    // operator labels first; user labels win on collision (lets users add the
    // selector label their Prometheus instance requires, e.g. `release`).
    let mut labels_map = labels::labels(svc, component);
    labels_map.extend(sm_spec.labels.iter().map(|(k, v)| (k.clone(), v.clone())));

    let spec = ServiceMonitorWireSpec {
        selector: LabelSelector {
            match_labels: Some(labels::selector(svc, component)),
            ..Default::default()
        },
        // empty selector = scrape only the SM's own namespace, which matches
        // the workload Service's namespace by construction.
        namespace_selector: NamespaceSelector::default(),
        endpoints: vec![Endpoint {
            port: port_name.into(),
            path: Some("/metrics".into()),
            interval: sm_spec.interval.clone(),
            scrape_timeout: sm_spec.scrape_timeout.clone(),
            scheme: None,
            honor_labels: false,
        }],
        job_label: sm_spec.job_label.clone(),
    };

    ServiceMonitor {
        metadata: ObjectMeta {
            name: Some(service_name.to_owned()),
            namespace: ns,
            labels: Some(labels_map),
            owner_references: Some(vec![owner_ref]),
            ..Default::default()
        },
        spec,
    }
}

fn cr_name(cr: &MarsService) -> Result<String> {
    cr.metadata
        .name
        .clone()
        .ok_or_else(|| OperatorError::MissingField("metadata.name".into()))
}

#[cfg(test)]
mod tests;
