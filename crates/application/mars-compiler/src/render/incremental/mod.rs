//! Per-binding dirty-set rebuild path.
//!
//! [`rebuild_pages`] is the cycle entry point: it dispatches each dirty
//! binding to either [`truncate::rebuild_binding_truncate`] (delegates to
//! pass-2 via [`super::rebuild_binding_from_plan`]) or
//! [`cycle::rebuild_binding_incremental`] (the incremental cycle: assemble
//! dirty hilbert ranges → resolve affected feature ids via the
//! page-membership sidecar → re-fetch from source → partition into dirty
//! pages → re-decimate, emit page + sidecars, refresh the per-binding
//! sidecar).
//!
//! Per-binding parallelism is bounded by `binding_parallelism`; memory and
//! disk governors admit across concurrent bindings so the budgets stay
//! enforced. Each binding writes into a local [`super::RebuildOutcome`]
//! that is only merged into the shared one on success, so isolating policy
//! can drop partial work cleanly.

use std::collections::BTreeMap;

use mars_types::{DecimationLevel, HilbertKey, PageId};

mod cycle;
mod dispatch;
mod rebuild_page_set;
mod refresh_sidecar;
mod steps;
mod truncate;

pub use dispatch::rebuild_pages;

type DirtyPage = (PageId, (HilbertKey, HilbertKey));
type DirtyPagesByLevel = BTreeMap<DecimationLevel, Vec<DirtyPage>>;
