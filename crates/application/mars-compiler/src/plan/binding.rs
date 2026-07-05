//! per-binding plan helpers. covers binding-id derivation, source-locator
//! shaping (postgis from:/sql: vs vectorfile uri:), and the default-level
//! collapse used when a binding declares no `levels:` block.

use mars_config::{BindingKind, DecimationLevelConfig, Layer as CfgLayer, Source, SourceBinding};
use mars_expr::parse;
use mars_types::{BindingId, DecimationLevel, DimensionSpec};

use super::error::PlanError;
use super::types::{BindingPlan, LevelPlan};

/// Stable level plan list. an absent `levels:` config collapses to a single
/// level-0 entry with zero decimation -- preserves the canonical raw set.
pub(super) fn level_plans(cfg_levels: Option<&[DecimationLevelConfig]>) -> Vec<LevelPlan> {
    match cfg_levels {
        Some(list) if !list.is_empty() => list
            .iter()
            .map(|l| LevelPlan {
                level: DecimationLevel::new(l.level),
                vertex_tolerance_m: l.vertex_tolerance_m,
                geometry_min_size_m: l.geometry_min_size_m,
                label_min_priority: l.label_min_priority,
            })
            .collect(),
        _ => vec![LevelPlan {
            level: DecimationLevel::new(0),
            vertex_tolerance_m: 0.0,
            geometry_min_size_m: 0.0,
            label_min_priority: 0,
        }],
    }
}

/// Resolve a config binding to its `(locator, id)` pair via the shared
/// [`mars_config::SourceBinding::resolve_source`] derivation, mapping the
/// id-validation failure into a plan-level error. The runtime resolves layer
/// sources through the same derivation, so a binding's id is identical on
/// both sides of the compile/serve boundary.
pub(super) fn resolve_binding_source(binding: &SourceBinding) -> Result<(String, BindingId), PlanError> {
    binding.resolve_source().map_err(|source| PlanError::InvalidBindingId {
        from: binding.source_descriptor(),
        source,
    })
}

/// Lift one `(source, binding)` pair into a fully-resolved [`BindingPlan`].
/// Parses the binding's `filter:` expression and `sidecar_size_warn_bytes`
/// literal once at plan-build time so the snapshot/rebuild paths never
/// reparse per page. `layer.dimensions` are lowered to `DimensionSpec`s
/// attached to the binding plan so the source adapter projects bucketed
/// columns into every streamed row.
pub(super) fn build_binding_plan(
    source: &Source,
    binding: &SourceBinding,
    layer: &CfgLayer,
) -> Result<BindingPlan, PlanError> {
    let (source_table, binding_id) = resolve_binding_source(binding)?;
    let sidecar_size_warn_bytes =
        binding
            .resolved_sidecar_size_warn_bytes()
            .map_err(|source| PlanError::BindingSidecarWarnParse {
                id: binding_id.clone(),
                source,
            })?;
    let filter = match &binding.filter {
        Some(s) => Some(parse(s).map_err(|source| PlanError::BindingFilterParse {
            id: binding_id.clone(),
            source,
        })?),
        None => None,
    };
    let (geometry_field, dsn) = match &binding.kind {
        BindingKind::PostgisTable {
            geometry_column, dsn, ..
        }
        | BindingKind::PostgisSql {
            geometry_column, dsn, ..
        } => (geometry_column.clone(), dsn.clone()),
        BindingKind::Vectorfile { .. } => (String::new(), None),
    };
    let dimensions: Vec<DimensionSpec> = layer
        .dimensions
        .iter()
        .map(|d| {
            d.to_spec().map_err(|source| PlanError::InvalidLayerDimension {
                layer: layer.name.clone(),
                id: binding_id.clone(),
                source,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(BindingPlan {
        binding_id,
        source_id: binding.source.clone(),
        source_table,
        geometry_field,
        id_field: binding.id_column.clone(),
        attributes: binding.attributes.clone(),
        filter,
        native_crs: source.native_crs.clone(),
        levels: level_plans(binding.levels.as_deref()),
        page_size_target_bytes: binding.resolved_page_size_target(),
        sidecar_size_warn_bytes,
        reconcile_every_cycles: binding.resolved_reconcile_every_cycles(),
        simplifier: binding.resolved_simplifier(),
        missing_page_policy: binding.resolved_missing_page_policy(),
        dsn,
        dimensions,
        // commit 9 will resolve the real id kind from the source adapter; for
        // now every config-derived binding defaults to the legacy i64 path.
        feature_id_kind: mars_types::FeatureIdKind::I64,
        // sql: and filtered table bindings are derived views: no physical row
        // identity for the change feed, no publication membership for the
        // health probe. mark them snapshot-only so the reconcile cadence skips
        // them (they refresh on full recompile + periodic reconcile).
        snapshot_only: binding.is_snapshot_only(),
    })
}
