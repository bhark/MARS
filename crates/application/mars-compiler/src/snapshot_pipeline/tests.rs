#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::SystemTime;

use mars_types::{
    Bbox, BindingId, BindingMetadata, ContentHash, CrsCode, DecimationLevel, DimensionDeclaration, DimensionName,
    DimensionTuple, DimensionValue, FeatureIdKind, HilbertKey, LayerId, LayerSidecarEntry, LayerSidecarKind, PageEntry,
    PageId, PageKey, ResolveMode,
};

use crate::plan::{BootstrapPlan, LayerPlan};
use crate::render::BindingOutput;

use super::{assemble_manifest, build_dimension_metadata};

fn page(binding: &BindingId, dim: DimensionTuple) -> PageEntry {
    PageEntry {
        key: PageKey {
            binding_id: binding.clone(),
            level: DecimationLevel::new(0),
            dim_tuple: dim,
            page_id: PageId::new(0),
        },
        content_hash: ContentHash::zero(),
        spatial_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        hilbert_range: (HilbertKey::min(), HilbertKey::max()),
        feature_count: 1,
        size_bytes: 1,
    }
}

fn layer_plan(layer: &str, binding: &BindingId, dims: Vec<DimensionDeclaration>) -> LayerPlan {
    LayerPlan {
        layer_id: LayerId::new(layer),
        binding_id: binding.clone(),
        kind: "geom".into(),
        classes: Vec::new(),
        label: None,
        label_survival: mars_style::LabelSurvival::Independent,
        dimensions: dims,
    }
}

#[test]
fn dimension_free_layers_yield_empty_metadata() {
    let binding = BindingId::try_new("b").unwrap();
    let bootstrap = BootstrapPlan {
        bindings: Vec::new(),
        layers: vec![layer_plan("plain", &binding, Vec::new())],
        raster_layers: Vec::new(),
    };
    let pages = vec![page(&binding, DimensionTuple::empty())];
    let meta = build_dimension_metadata(&bootstrap, &pages);
    assert!(meta.is_empty(), "dimension-free layers must produce no metadata entry");
}

#[test]
fn observed_buckets_land_under_each_declared_dimension() {
    let binding = BindingId::try_new("obs").unwrap();
    let decl = DimensionDeclaration {
        name: DimensionName::Time,
        unit: "ISO8601".into(),
        default: DimensionValue::Instant(0),
        resolve: ResolveMode::Floor,
    };
    let bootstrap = BootstrapPlan {
        bindings: Vec::new(),
        layers: vec![layer_plan("obs", &binding, vec![decl.clone()])],
        raster_layers: Vec::new(),
    };
    let dt = |ms: i64| DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(ms))]).unwrap();
    let pages = vec![
        page(&binding, dt(1_700_000_000_000)),
        page(&binding, dt(1_700_003_600_000)),
        // a stray page for an unrelated binding must not contribute buckets.
        page(&BindingId::try_new("other").unwrap(), dt(1_700_999_999_000)),
    ];
    let meta = build_dimension_metadata(&bootstrap, &pages);
    let entry = meta.get(&LayerId::new("obs")).expect("layer metadata present");
    assert_eq!(entry.dimensions, vec![decl]);
    let times = entry.available_buckets.get(&DimensionName::Time).unwrap();
    assert_eq!(times.len(), 2);
    assert!(times.contains(&DimensionValue::Instant(1_700_000_000_000)));
    assert!(times.contains(&DimensionValue::Instant(1_700_003_600_000)));
}

fn page_with(binding: &BindingId, page_id: u64, lo: u64, hi: u64) -> PageEntry {
    PageEntry {
        key: PageKey {
            binding_id: binding.clone(),
            level: DecimationLevel::new(0),
            dim_tuple: DimensionTuple::empty(),
            page_id: PageId::new(page_id),
        },
        content_hash: ContentHash::zero(),
        spatial_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        hilbert_range: (HilbertKey::new(lo), HilbertKey::new(hi)),
        feature_count: 1,
        size_bytes: 1,
    }
}

fn class_sidecar(layer: &str, page_key: PageKey) -> LayerSidecarEntry {
    LayerSidecarEntry {
        layer_id: LayerId::new(layer),
        page_key,
        content_hash: ContentHash::zero(),
        size_bytes: 1,
        kind: LayerSidecarKind::Class,
    }
}

fn empty_binding_meta(binding: &BindingId) -> BindingMetadata {
    BindingMetadata {
        binding_id: binding.clone(),
        source_table: "t".into(),
        native_crs: CrsCode::new("EPSG:3857"),
        feature_count_total: 0,
        combined_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        levels: Vec::new(),
        page_membership_sidecar: None,
        cycles_since_reconcile: 0,
        last_reconcile_at: None,
        attribute_schemas: Vec::new(),
        feature_id_kind: FeatureIdKind::default(),
    }
}

fn binding_output(binding: &BindingId, pages: Vec<PageEntry>, class_sidecars: Vec<LayerSidecarEntry>) -> BindingOutput {
    BindingOutput {
        meta: empty_binding_meta(binding),
        pages,
        class_sidecars,
        label_sidecars: Vec::new(),
        computed_sidecars: Vec::new(),
    }
}

// pin created_at so manifests can be compared for byte/structural equality
// across runs (assemble_manifest stamps SystemTime::now()).
fn freeze_created_at(m: &mut mars_types::Manifest) {
    m.created_at = SystemTime::UNIX_EPOCH;
}

#[test]
fn assemble_manifest_is_deterministic_across_input_orders() {
    let a = BindingId::try_new("alpha").unwrap();
    let b = BindingId::try_new("bravo").unwrap();

    // pages within (b, level=0, dim=empty) tie on hilbert_range.0 = 10. with
    // sort_by stable + lo-only key, the input order leaks into the final
    // page list. the page_id tie-break in assemble_manifest must eliminate
    // that.
    let p1 = page_with(&b, 7, 10, 19);
    let p2 = page_with(&b, 3, 10, 25);
    let p3 = page_with(&b, 11, 30, 99);
    let p4 = page_with(&a, 1, 0, 5);

    let sc_a = class_sidecar("layer-a", p4.key.clone());
    let sc_b1 = class_sidecar("layer-b", p1.key.clone());
    let sc_b2 = class_sidecar("layer-b", p2.key.clone());

    let bootstrap = BootstrapPlan {
        bindings: Vec::new(),
        layers: Vec::new(),
        raster_layers: Vec::new(),
    };

    // order 1: bravo before alpha, ties presented as [p1, p2]
    let outputs1 = vec![
        binding_output(
            &b,
            vec![p1.clone(), p2.clone(), p3.clone()],
            vec![sc_b1.clone(), sc_b2.clone()],
        ),
        binding_output(&a, vec![p4.clone()], vec![sc_a.clone()]),
    ];
    // order 2: alpha before bravo, ties presented as [p2, p1]
    let outputs2 = vec![
        binding_output(&a, vec![p4.clone()], vec![sc_a.clone()]),
        binding_output(
            &b,
            vec![p2.clone(), p1.clone(), p3.clone()],
            vec![sc_b2.clone(), sc_b1.clone()],
        ),
    ];

    let mut m1 = assemble_manifest(outputs1, &bootstrap, "svc".into(), 1);
    let mut m2 = assemble_manifest(outputs2, &bootstrap, "svc".into(), 1);
    freeze_created_at(&mut m1);
    freeze_created_at(&mut m2);

    assert_eq!(m1, m2, "assemble_manifest must be invariant under input permutation");
    // tied pages must land in page_id order, not input order.
    let tied: Vec<u64> = m1
        .pages
        .iter()
        .filter(|p| p.key.binding_id == b && p.hilbert_range.0 == HilbertKey::new(10))
        .map(|p| p.key.page_id.get())
        .collect();
    assert_eq!(tied, vec![3, 7], "tied pages must sort by page_id");
}
