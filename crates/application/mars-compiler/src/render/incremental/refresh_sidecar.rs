//! Phase 5: refresh the page-membership sidecar (multimap on FeatureId) with
//! bag semantics. drop every observed id from the prior sidecar, then
//! re-add one entry per row the source actually returned. inserts, updates,
//! deletes all fold uniformly: an id whose source count drops to zero
//! leaves the sidecar; one whose count grows accumulates new entries;
//! rebalanced (geometry moved without a row count change) cases land back
//! at parity. returns the new sidecar entry; the caller is responsible for
//! patching the refreshed BindingMetadata.

use std::collections::{BTreeMap, BTreeSet};

use bytes::Bytes;
use mars_artifact::compute_content_hash;
use mars_types::{ArtifactEntry, FeatureId, HilbertKey};

use crate::plan::BindingPlan;
use crate::sidecar::{SidecarReader, encode_sidecar};
use crate::{CompilerError, Deps};

use super::super::{KeyedRow, membership_sidecar_object_key};

pub(super) async fn refresh_membership_sidecar(
    deps: &Deps,
    binding_plan: &BindingPlan,
    sidecar: Option<&SidecarReader<'_>>,
    observed: &BTreeSet<FeatureId>,
    rows: &[KeyedRow],
    returned_counts: &BTreeMap<FeatureId, u32>,
    sidecar_warn_bytes: u64,
) -> Result<ArtifactEntry, CompilerError> {
    let mut new_entries: Vec<(FeatureId, HilbertKey)> = Vec::new();
    if let Some(sc) = sidecar {
        for (id, key) in sc.iter() {
            if !observed.contains(&id) {
                new_entries.push((id, key));
            }
        }
    }
    for r in rows {
        if observed.contains(&r.feature_id) && returned_counts.get(&r.feature_id).copied().unwrap_or(0) > 0 {
            new_entries.push((r.feature_id.clone(), r.key));
        }
    }
    let sidecar_bytes: Bytes = encode_sidecar(&mut new_entries, binding_plan.feature_id_kind)?;
    let sidecar_size = sidecar_bytes.len() as u64;
    if sidecar_size > sidecar_warn_bytes {
        tracing::warn!(
            binding = binding_plan.binding_id.as_str(),
            size_bytes = sidecar_size,
            threshold_bytes = sidecar_warn_bytes,
            "page-membership sidecar exceeds warning threshold; consider REPLICA IDENTITY FULL for this binding"
        );
        deps.metrics
            .inc_compiler_sidecar_threshold_warning(binding_plan.binding_id.as_str());
    }
    let sidecar_hash = compute_content_hash(&sidecar_bytes);
    let sidecar_key = membership_sidecar_object_key(binding_plan.binding_id.as_str(), &sidecar_hash)?;
    deps.store.put(&sidecar_key, sidecar_bytes).await?;
    Ok(ArtifactEntry {
        key: sidecar_key,
        hash: sidecar_hash,
        size_bytes: sidecar_size,
    })
}
