//! Mirrors of foreign CRDs the operator reads or writes but does not own
//! (e.g. `monitoring.coreos.com/v1/ServiceMonitor`). Lives here for the same
//! reason as `crd/k8s.rs`: keep upstream wire types out of consumer crates'
//! schemars derive paths. The CRD derive's `schema = "disabled"` mode is set
//! on each type since we never publish these CRDs - the upstream operator
//! provides the schema.

pub(crate) mod service_monitor;
