#![allow(clippy::unwrap_used, clippy::expect_used)]

use mars_types::{
    Bbox, BindingId, ContentHash, DecimationLevel, DimensionDeclaration, DimensionName, DimensionTuple, DimensionValue,
    HilbertKey, LayerId, PageEntry, PageId, PageKey, ResolveMode,
};

use crate::plan::{BootstrapPlan, LayerPlan};

use super::build_dimension_metadata;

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
