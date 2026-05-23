//! Per-CR child object builders. Each module yields a fully-populated wire
//! type ready for server-side apply.

pub(crate) mod compiler;
pub(crate) mod compiler_service;
pub(crate) mod configmap;
pub(crate) mod labels;
pub(crate) mod pdb;
pub(crate) mod pod;
pub(crate) mod pvc;
pub(crate) mod runtime;
pub(crate) mod runtime_credentials;
pub(crate) mod service;
pub(crate) mod service_monitor;

#[cfg(test)]
pub(crate) mod test_support;
