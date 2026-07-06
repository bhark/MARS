#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::SystemTime;

use mars_types::{
    Bbox, ContentHash, DimensionTuple, DimensionTupleHash, HilbertKey, LayerId, MANIFEST_FORMAT_VERSION, PageId,
};

use super::*;

// dim-free fixtures collapse to the empty-tuple hash, which is the identity
// every pre-A3 page_slice lookup implicitly used.
fn empty_hash() -> DimensionTupleHash {
    DimensionTuple::empty().hash()
}

fn page(binding: &str, level: u8, hilbert_lo: u64, page_id: u64) -> PageEntry {
    PageEntry {
        key: PageKey {
            binding_id: BindingId::try_new(binding).unwrap(),
            level: DecimationLevel::new(level),
            dim_tuple: DimensionTuple::empty(),
            page_id: PageId::new(page_id),
        },
        content_hash: ContentHash::zero(),
        spatial_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
        hilbert_range: (HilbertKey::new(hilbert_lo), HilbertKey::new(hilbert_lo + 1)),
        feature_count: 0,
        size_bytes: 0,
    }
}

fn sidecar(layer: &str, page_key: PageKey, kind: LayerSidecarKind) -> LayerSidecarEntry {
    LayerSidecarEntry {
        layer_id: LayerId::new(layer),
        page_key,
        content_hash: ContentHash::zero(),
        size_bytes: 0,
        kind,
    }
}

fn manifest_with(pages: Vec<PageEntry>, bindings: Vec<BindingMetadata>) -> Manifest {
    Manifest {
        format_version: MANIFEST_FORMAT_VERSION,
        version: 1,
        service: "test".into(),
        created_at: SystemTime::UNIX_EPOCH,
        bindings,
        pages,
        class_sidecars: vec![],
        label_sidecars: vec![],
        computed_sidecars: vec![],
        style_artifact: None,
        image_artifact: None,
        raster_layers: Vec::new(),
        source_version: None,
        epoch: 0,
        dimension_metadata: std::collections::BTreeMap::new(),
    }
}

#[test]
fn slices_are_contiguous_per_binding_level() {
    let pages = vec![
        page("a", 0, 0, 1),
        page("a", 0, 10, 2),
        page("a", 1, 0, 3),
        page("b", 0, 0, 4),
    ];
    let m = manifest_with(pages, vec![]);
    let idx = PageIndex::build(&m).unwrap();
    assert_eq!(idx.total_pages(), 4);
    assert_eq!(
        idx.page_slice(
            &m,
            &BindingId::try_new("a").unwrap(),
            DecimationLevel::new(0),
            empty_hash(),
        )
        .len(),
        2
    );
    assert_eq!(
        idx.page_slice(
            &m,
            &BindingId::try_new("a").unwrap(),
            DecimationLevel::new(1),
            empty_hash(),
        )
        .len(),
        1
    );
    assert_eq!(
        idx.page_slice(
            &m,
            &BindingId::try_new("b").unwrap(),
            DecimationLevel::new(0),
            empty_hash(),
        )
        .len(),
        1
    );
}

fn assert_unsorted_at(pages: Vec<PageEntry>, expected: usize) {
    let m = manifest_with(pages, vec![]);
    match PageIndex::build(&m) {
        Err(IndexError::PagesUnsorted { index }) => assert_eq!(index, expected),
        other => panic!("expected PagesUnsorted at {expected}, got {other:?}"),
    }
}

#[test]
fn rejects_unsorted_pages() {
    assert_unsorted_at(vec![page("b", 0, 0, 1), page("a", 0, 0, 2)], 1);
}

#[test]
fn rejects_unsorted_levels_within_binding() {
    assert_unsorted_at(vec![page("a", 1, 0, 1), page("a", 0, 0, 2)], 1);
}

#[test]
fn rejects_unsorted_hilbert_within_level() {
    assert_unsorted_at(vec![page("a", 0, 10, 1), page("a", 0, 0, 2)], 1);
}

#[test]
fn missing_binding_level_returns_empty_slice() {
    let pages = vec![page("a", 0, 0, 1)];
    let m = manifest_with(pages, vec![]);
    let idx = PageIndex::build(&m).unwrap();
    assert!(
        idx.page_slice(
            &m,
            &BindingId::try_new("a").unwrap(),
            DecimationLevel::new(7),
            empty_hash(),
        )
        .is_empty()
    );
    assert!(
        idx.page_slice(
            &m,
            &BindingId::try_new("missing").unwrap(),
            DecimationLevel::new(0),
            empty_hash(),
        )
        .is_empty()
    );
}

#[test]
fn orphan_class_sidecar_rejected() {
    let pages = vec![page("a", 0, 0, 1)];
    let mut m = manifest_with(pages, vec![]);
    let orphan_key = PageKey {
        binding_id: BindingId::try_new("ghost").unwrap(),
        level: DecimationLevel::new(0),
        dim_tuple: DimensionTuple::empty(),
        page_id: PageId::new(99),
    };
    m.class_sidecars
        .push(sidecar("layer-a", orphan_key, LayerSidecarKind::Class));
    match PageIndex::build(&m) {
        Err(IndexError::OrphanSidecar { kind, .. }) => assert_eq!(kind, LayerSidecarKind::Class),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn orphan_sidecar_with_valid_binding_level_but_unknown_page_id_rejected() {
    // (binding, level) bucket exists but the specific page_id does not -
    // a coarse bucket-only check would let this stale sidecar survive.
    let pages = vec![page("a", 0, 0, 1)];
    let mut m = manifest_with(pages.clone(), vec![]);
    let stale = PageKey {
        binding_id: pages[0].key.binding_id.clone(),
        level: pages[0].key.level,
        dim_tuple: DimensionTuple::empty(),
        page_id: PageId::new(pages[0].key.page_id.get() + 999),
    };
    m.class_sidecars
        .push(sidecar("layer-a", stale, LayerSidecarKind::Class));
    match PageIndex::build(&m) {
        Err(IndexError::OrphanSidecar { kind, .. }) => assert_eq!(kind, LayerSidecarKind::Class),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn duplicate_sidecar_rejected() {
    let pages = vec![page("a", 0, 0, 1)];
    let mut m = manifest_with(pages.clone(), vec![]);
    let key = pages[0].key.clone();
    m.label_sidecars
        .push(sidecar("layer-a", key.clone(), LayerSidecarKind::Label));
    m.label_sidecars.push(sidecar("layer-a", key, LayerSidecarKind::Label));
    match PageIndex::build(&m) {
        Err(IndexError::DuplicateSidecar { kind, .. }) => assert_eq!(kind, LayerSidecarKind::Label),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn empty_manifest_yields_empty_index() {
    let m = Manifest::empty(1, "svc");
    let idx = PageIndex::build(&m).unwrap();
    assert_eq!(idx.total_pages(), 0);
    assert_eq!(idx.binding_count(), 0);
}

#[test]
fn slices_partition_by_dim_tuple() {
    use mars_types::{DimensionName, DimensionValue};

    let bid = BindingId::try_new("a").unwrap();
    let level = DecimationLevel::new(0);
    let t_a = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(1_000))]).unwrap();
    let t_b = DimensionTuple::from_pairs([(DimensionName::Time, DimensionValue::Instant(2_000))]).unwrap();

    let pages = vec![
        // (binding,level,dim) groups must be contiguous in the sort order;
        // DimensionTuple is sorted by (name, value) → t_a < t_b.
        PageEntry {
            key: PageKey {
                binding_id: bid.clone(),
                level,
                dim_tuple: t_a.clone(),
                page_id: PageId::new(1),
            },
            content_hash: ContentHash::zero(),
            spatial_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
            hilbert_range: (HilbertKey::new(0), HilbertKey::new(1)),
            feature_count: 0,
            size_bytes: 0,
        },
        PageEntry {
            key: PageKey {
                binding_id: bid.clone(),
                level,
                dim_tuple: t_a.clone(),
                page_id: PageId::new(2),
            },
            content_hash: ContentHash::zero(),
            spatial_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
            hilbert_range: (HilbertKey::new(10), HilbertKey::new(11)),
            feature_count: 0,
            size_bytes: 0,
        },
        PageEntry {
            key: PageKey {
                binding_id: bid.clone(),
                level,
                dim_tuple: t_b.clone(),
                page_id: PageId::new(3),
            },
            content_hash: ContentHash::zero(),
            spatial_bbox: Bbox::new(0.0, 0.0, 1.0, 1.0),
            hilbert_range: (HilbertKey::new(0), HilbertKey::new(1)),
            feature_count: 0,
            size_bytes: 0,
        },
    ];
    let m = manifest_with(pages, vec![]);
    let idx = PageIndex::build(&m).unwrap();
    assert_eq!(idx.page_slice(&m, &bid, level, t_a.hash()).len(), 2);
    assert_eq!(idx.page_slice(&m, &bid, level, t_b.hash()).len(), 1);
    assert!(idx.page_slice(&m, &bid, level, empty_hash()).is_empty());
}

// capabilities-only layer: mapserver STATUS-OFF group parent / inline-FEATURE canvas
fn config_with_zero_source_layer() -> Config {
    let yaml = r##"
service: { name: t, title: T, abstract: A, contact_email: "" }
artifacts:
  store: { type: fs, path: /tmp }
  cache: { path: /tmp/c, max_size: 1GiB }
scales:
  bands: [{ name: hi, max_denom_exclusive: 25000 }]
interfaces: {}
layers:
  - name: group_parent
    title: "Group Parent"
    type: polygon
"##;
    serde_yaml_ng::from_str(yaml).unwrap()
}

#[test]
fn zero_source_layer_validates_and_survives_into_config() {
    let cfg = config_with_zero_source_layer();
    let state = RuntimeState::from_config_and_manifest(&cfg, Stylesheet::default(), Manifest::empty(1, "svc")).unwrap();
    // capabilities enumeration reads config.layers, so the tolerated layer must survive validation.
    let layers = &state.config_or_err().unwrap().layers;
    assert!(
        layers
            .iter()
            .any(|l| l.name.as_str() == "group_parent" && l.sources.is_empty())
    );
}
