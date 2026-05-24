//! PodDisruptionBudget siblings.
//!
//! * Runtime: multi-replica runtime gets `maxUnavailable: 1` by default;
//!   an explicit `runtime.podDisruptionBudget` overrides that. Single-replica
//!   runtime gets no PDB (one would block every drain).
//! * Compiler: singleton (`replicas: 1`, `strategy: Recreate`). An
//!   interrupted compile costs more than waiting for drain, so the
//!   operator defaults to `maxUnavailable: 0`. The user can override the
//!   policy or disable the PDB outright via
//!   `compiler.podDisruptionBudget.{minAvailable,maxUnavailable,enabled}`.
//!
//! Both PDBs pin to the (instance, component) selector so they can never
//! drift from the Deployment they protect.

use k8s_openapi::api::policy::v1::{PodDisruptionBudget, PodDisruptionBudgetSpec as PdbSpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;

use crate::children::labels::{self, COMPONENT_COMPILER, COMPONENT_RUNTIME, compiler_pdb_name, runtime_pdb_name};
use crate::crd::spec::MarsService;
use crate::error::Result;

pub(crate) fn build(cr: &MarsService, owner_ref: OwnerReference) -> Result<Option<PodDisruptionBudget>> {
    let (min_available, max_unavailable) = match cr.spec.runtime.pod_disruption_budget.as_ref() {
        // explicit override: honour the user's spec verbatim.
        Some(spec) => (
            spec.min_available.as_deref().map(parse_int_or_string),
            spec.max_unavailable.as_deref().map(parse_int_or_string),
        ),
        // no override + multi-replica: auto-default to maxUnavailable=1.
        None if cr.spec.runtime.replicas > 1 => (None, Some(IntOrString::Int(1))),
        // no override + single replica: a PDB would block every drain.
        None => return Ok(None),
    };
    Ok(Some(pdb_object(
        cr,
        owner_ref,
        COMPONENT_RUNTIME,
        runtime_pdb_name,
        min_available,
        max_unavailable,
    )?))
}

pub(crate) fn build_compiler(cr: &MarsService, owner_ref: OwnerReference) -> Result<Option<PodDisruptionBudget>> {
    let (min_available, max_unavailable) = match cr.spec.compiler.pod_disruption_budget.as_ref() {
        // explicit override.
        Some(spec) if spec.enabled => (
            spec.policy.min_available.as_deref().map(parse_int_or_string),
            spec.policy.max_unavailable.as_deref().map(parse_int_or_string),
        ),
        // explicit opt-out: no PDB.
        Some(_) => return Ok(None),
        // default: maxUnavailable=0 protects the singleton compiler from
        // voluntary disruption mid-compile.
        None => (None, Some(IntOrString::Int(0))),
    };
    Ok(Some(pdb_object(
        cr,
        owner_ref,
        COMPONENT_COMPILER,
        compiler_pdb_name,
        min_available,
        max_unavailable,
    )?))
}

fn pdb_object(
    cr: &MarsService,
    owner_ref: OwnerReference,
    component: &str,
    name_fn: fn(&str) -> String,
    min_available: Option<IntOrString>,
    max_unavailable: Option<IntOrString>,
) -> Result<PodDisruptionBudget> {
    let svc = cr
        .metadata
        .name
        .clone()
        .ok_or_else(|| crate::error::OperatorError::MissingField("metadata.name".into()))?;
    let ns = cr.metadata.namespace.clone();

    Ok(PodDisruptionBudget {
        metadata: ObjectMeta {
            name: Some(name_fn(&svc)),
            namespace: ns,
            labels: Some(labels::labels(&svc, component)),
            owner_references: Some(vec![owner_ref]),
            ..Default::default()
        },
        spec: Some(PdbSpec {
            min_available,
            max_unavailable,
            selector: Some(LabelSelector {
                match_labels: Some(labels::selector(&svc, component)),
                ..Default::default()
            }),
            ..Default::default()
        }),
        status: None,
    })
}

/// Parse a string as a kube `IntOrString`: pure-digit input becomes `Int`,
/// anything else passes through as `String` (the kube apiserver validates
/// percentage syntax like `"50%"`).
fn parse_int_or_string(s: &str) -> IntOrString {
    match s.parse::<i32>() {
        Ok(n) => IntOrString::Int(n),
        Err(_) => IntOrString::String(s.to_string()),
    }
}

#[cfg(test)]
mod tests;
