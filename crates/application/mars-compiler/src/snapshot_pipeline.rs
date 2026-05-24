//! Snapshot orchestrator built on the unified compile pipeline:
//! per binding, open a `CompileSession`, run [`crate::page_plan::compute_page_plan`]
//! for pass 1, hand the resulting `PagePlan` to
//! [`crate::render::rebuild_binding_from_plan`] for pass 2, fold the
//! emitted artifacts into a fresh `Manifest`. Bindings compile concurrently
//! up to `binding_parallelism` (each holds one pooled connection in
//! `REPEATABLE READ`); the operator must size `source.pool.max_size`
//! accordingly. Returns the manifest for the caller to publish.
//!
//! Re-exported at the crate root as `mars_compiler::run_snapshot_from_plan`
//! because external tests and benches pin that path.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Instant, SystemTime};

use futures_util::StreamExt;
use mars_source::{SourceBinding as PortBinding, SourceCollectionId};
use mars_types::{
    BindingMetadata, DimensionName, DimensionValue, LayerDimensionMetadata, LayerId, LayerSidecarEntry,
    MANIFEST_FORMAT_VERSION, Manifest, PageEntry,
};

use crate::disk_governor::DiskGovernor;
use crate::memory_governor::MemoryGovernor;
use crate::plan::{BindingPlan, BootstrapPlan};
use crate::render::{self, BindingOutput};
use crate::{CompilerError, Deps, page_plan};

#[allow(clippy::too_many_arguments)]
pub async fn run_snapshot_from_plan(
    deps: &Deps,
    bootstrap: &BootstrapPlan,
    service_name: String,
    manifest_version: u64,
    working_set_bytes: u64,
    plan_budget_bytes: u64,
    in_flight_budget_bytes: u64,
    binding_parallelism: usize,
    spill_dir: &Path,
    spill_open_file_limit: usize,
    governor: &MemoryGovernor,
    disk_governor: &DiskGovernor,
) -> Result<Manifest, CompilerError> {
    let parallelism = binding_parallelism.max(1);

    let mut pending = futures_util::stream::FuturesUnordered::new();
    let mut iter = bootstrap.bindings.iter();
    let mut outputs: Vec<BindingOutput> = Vec::with_capacity(bootstrap.bindings.len());
    loop {
        while pending.len() < parallelism
            && let Some(binding_plan) = iter.next()
        {
            pending.push(compile_one(
                deps,
                bootstrap,
                binding_plan,
                working_set_bytes,
                plan_budget_bytes,
                in_flight_budget_bytes,
                spill_dir,
                spill_open_file_limit,
                governor,
                disk_governor,
            ));
        }
        match pending.next().await {
            Some(Ok(out)) => outputs.push(out),
            Some(Err(err)) => return Err(err),
            None => break,
        }
    }

    Ok(assemble_manifest(outputs, bootstrap, service_name, manifest_version))
}

#[allow(clippy::too_many_arguments)]
async fn compile_one(
    deps: &Deps,
    bootstrap: &BootstrapPlan,
    binding_plan: &BindingPlan,
    working_set_bytes: u64,
    plan_budget_bytes: u64,
    in_flight_budget_bytes: u64,
    spill_dir: &Path,
    spill_open_file_limit: usize,
    governor: &MemoryGovernor,
    disk_governor: &DiskGovernor,
) -> Result<BindingOutput, CompilerError> {
    let port_binding_seed = PortBinding::new(
        SourceCollectionId::new(binding_plan.binding_id.as_str()),
        binding_plan.source_table.clone(),
        binding_plan.geometry_field.clone(),
        binding_plan.id_field.as_deref().unwrap_or("id"),
        binding_plan.attributes.clone(),
        binding_plan.native_crs.clone(),
    )?
    .with_filter(binding_plan.filter.clone())
    .with_dsn(binding_plan.dsn.clone())
    .with_dimensions(binding_plan.dimensions.clone());
    let started = Instant::now();
    tracing::info!(
        target: "mars_compiler::compile",
        binding = %binding_plan.binding_id,
        "compile.binding.start",
    );
    let source = deps.source_for(binding_plan)?;
    // introspect once per compile session; adapters with real type info
    // populate typed hints, the default impl falls back to the binding's
    // own (typically Unknown) schemas. the id-kind probe runs first so the
    // session's id-array binding gets the right pg type from the start.
    let feature_id_kind = source.introspect_feature_id_kind(&port_binding_seed).await?;
    let port_binding = port_binding_seed.with_feature_id_kind(feature_id_kind);
    let attribute_schemas = source.introspect_attribute_schemas(&port_binding).await?;
    let mut session = source.open_compile_session(&port_binding).await?;
    let resolved_plan = BindingPlan {
        feature_id_kind,
        ..binding_plan.clone()
    };
    let work = async {
        let page_plan =
            page_plan::compute_page_plan(session.as_mut(), &resolved_plan, plan_budget_bytes, spill_dir).await?;
        render::rebuild_binding_from_plan(
            deps,
            bootstrap,
            &resolved_plan,
            &page_plan,
            session.as_mut(),
            attribute_schemas,
            working_set_bytes,
            in_flight_budget_bytes,
            spill_dir,
            spill_open_file_limit,
            governor,
            disk_governor,
        )
        .await
    }
    .await;
    match work {
        Ok(out) => {
            session.commit().await?;
            tracing::info!(
                target: "mars_compiler::compile",
                binding = %binding_plan.binding_id,
                elapsed_ms = started.elapsed().as_millis() as u64,
                pages = out.pages.len(),
                levels = out.meta.levels.len(),
                feature_count_total = out.meta.feature_count_total,
                "compile.binding.end",
            );
            Ok(out)
        }
        Err(err) => {
            if let Err(rb) = session.rollback().await {
                tracing::warn!(error = %rb, "compile session rollback failed");
            }
            tracing::info!(
                target: "mars_compiler::compile",
                binding = %binding_plan.binding_id,
                elapsed_ms = started.elapsed().as_millis() as u64,
                error = %err,
                "compile.binding.end",
            );
            Err(err)
        }
    }
}

/// Fold per-binding outputs into one manifest with stable ordering. Sort
/// keys mirror manifest read paths so two compiles of the same source
/// produce byte-identical manifests under any binding-completion order.
fn assemble_manifest(
    outputs: Vec<BindingOutput>,
    bootstrap: &BootstrapPlan,
    service_name: String,
    version: u64,
) -> Manifest {
    let mut bindings_meta: Vec<BindingMetadata> = Vec::with_capacity(outputs.len());
    let mut pages_meta: Vec<PageEntry> = Vec::new();
    let mut class_sidecars: Vec<LayerSidecarEntry> = Vec::new();
    let mut label_sidecars: Vec<LayerSidecarEntry> = Vec::new();
    let mut computed_sidecars: Vec<LayerSidecarEntry> = Vec::new();

    for mut out in outputs {
        bindings_meta.push(out.meta);
        pages_meta.append(&mut out.pages);
        class_sidecars.append(&mut out.class_sidecars);
        label_sidecars.append(&mut out.label_sidecars);
        computed_sidecars.append(&mut out.computed_sidecars);
    }

    bindings_meta.sort_by(|a, b| a.binding_id.as_str().cmp(b.binding_id.as_str()));
    // total order: (binding, level, dim_tuple, hilbert_range.0, page_id). lo
    // alone can tie when two pages share the same lower hilbert key (e.g. a
    // single-feature page where lo == hi, or pages within the same bucket
    // emitted from non-deterministic completion order); page_id is the
    // unique disambiguator within (binding, level, dim_tuple).
    pages_meta.sort_by(|a, b| {
        a.key
            .binding_id
            .as_str()
            .cmp(b.key.binding_id.as_str())
            .then_with(|| a.key.level.cmp(&b.key.level))
            .then_with(|| a.key.dim_tuple.cmp(&b.key.dim_tuple))
            .then_with(|| a.hilbert_range.0.cmp(&b.hilbert_range.0))
            .then_with(|| a.key.page_id.cmp(&b.key.page_id))
    });
    let sidecar_cmp = |a: &LayerSidecarEntry, b: &LayerSidecarEntry| {
        a.layer_id
            .as_str()
            .cmp(b.layer_id.as_str())
            .then_with(|| a.page_key.binding_id.as_str().cmp(b.page_key.binding_id.as_str()))
            .then_with(|| a.page_key.level.cmp(&b.page_key.level))
            .then_with(|| a.page_key.dim_tuple.cmp(&b.page_key.dim_tuple))
            .then_with(|| a.page_key.page_id.cmp(&b.page_key.page_id))
    };
    class_sidecars.sort_by(sidecar_cmp);
    label_sidecars.sort_by(sidecar_cmp);
    computed_sidecars.sort_by(sidecar_cmp);

    let dimension_metadata = build_dimension_metadata(bootstrap, &pages_meta);

    Manifest {
        format_version: MANIFEST_FORMAT_VERSION,
        version,
        service: service_name,
        created_at: SystemTime::now(),
        bindings: bindings_meta,
        pages: pages_meta,
        class_sidecars,
        label_sidecars,
        computed_sidecars,
        style_artifact: None,
        image_artifact: None,
        raster_layers: bootstrap.raster_layers.clone(),
        source_version: None,
        epoch: version,
        dimension_metadata,
    }
}

#[cfg(test)]
mod tests;

/// Build `Manifest.dimension_metadata`: union the declared dimensions
/// (from each layer plan) with the set of bucket values actually observed
/// across the snapshot's pages. Layers with empty `dimensions` are skipped
/// so dimension-free configs keep an empty map (and the field is elided
/// from the wire form by serde).
pub(crate) fn build_dimension_metadata(
    bootstrap: &BootstrapPlan,
    pages: &[PageEntry],
) -> BTreeMap<LayerId, LayerDimensionMetadata> {
    let mut out: BTreeMap<LayerId, LayerDimensionMetadata> = BTreeMap::new();
    // map binding_id -> set of layer plans that source from it. multiple layers
    // can share a binding (dedup enforces dimensions agree), so each layer
    // accumulates buckets independently.
    for layer in &bootstrap.layers {
        if layer.dimensions.is_empty() {
            continue;
        }
        let mut buckets: BTreeMap<DimensionName, BTreeSet<DimensionValue>> = BTreeMap::new();
        for d in &layer.dimensions {
            buckets.entry(d.name.clone()).or_default();
        }
        for page in pages.iter().filter(|p| p.key.binding_id == layer.binding_id) {
            for (name, value) in page.key.dim_tuple.entries() {
                buckets.entry(name.clone()).or_default().insert(value.clone());
            }
        }
        // multiple bindings can feed one layer; merge into any existing entry.
        out.entry(layer.layer_id.clone())
            .and_modify(|e| {
                for (name, set) in &buckets {
                    e.available_buckets
                        .entry(name.clone())
                        .or_default()
                        .extend(set.iter().cloned());
                }
            })
            .or_insert_with(|| LayerDimensionMetadata {
                dimensions: layer.dimensions.clone(),
                available_buckets: buckets,
            });
    }
    out
}
