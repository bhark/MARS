use crate::SourceId;
use crate::model::{
    ArtifactStore, BindingKind, Compiler, Compression, Render, SimplifierKind, SourceBinding, StoreCompatibility,
};
use crate::model::{DEFAULT_PAGE_SIZE_TARGET_BYTES, DEFAULT_RECONCILE_EVERY_CYCLES, DEFAULT_SIDECAR_SIZE_WARN_BYTES};

fn minimal_binding() -> SourceBinding {
    SourceBinding {
        source: SourceId::new("default"),
        kind: BindingKind::PostgisTable {
            from: "x".into(),
            geometry_column: "geom".into(),
            dsn: None,
        },
        scale: None,
        band: None,
        max_denom: None,
        filter: None,
        id_column: Some("id".into()),
        attributes: vec![],
        levels: None,
        page_size_target_bytes: None,
        reconcile_every_cycles: None,
        sidecar_size_warn_bytes: None,
        simplifier: None,
        on_missing_page: None,
    }
}

#[test]
fn render_compression_yaml_roundtrip() {
    // unset → default (Fast)
    let yaml = "jpeg_quality: 85\npixel_budget: 256MiB\n";
    let r: Render = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(r.compression, Compression::Fast);

    // each variant deserialises from its lowercase wire form
    for (s, expected) in [
        ("fast", Compression::Fast),
        ("balanced", Compression::Balanced),
        ("compact", Compression::Compact),
    ] {
        let yaml = format!("jpeg_quality: 85\npixel_budget: 256MiB\ncompression: {s}\n");
        let r: Render = serde_yaml_ng::from_str(&yaml).unwrap();
        assert_eq!(r.compression, expected, "variant {s}");
    }

    // unknown variant must be rejected
    let yaml = "jpeg_quality: 85\npixel_budget: 256MiB\ncompression: crunchy\n";
    assert!(serde_yaml_ng::from_str::<Render>(yaml).is_err());

    // old field name no longer recognised
    let yaml = "jpeg_quality: 85\npixel_budget: 256MiB\npng_compression: balanced\n";
    let r: Render = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(
        r.compression,
        Compression::Fast,
        "renamed field must not be silently accepted"
    );
}

#[test]
fn render_pixel_budget_optional() {
    // unset → None, deferring to runtime cgroup auto-sizing
    let r: Render = serde_yaml_ng::from_str("jpeg_quality: 85\n").unwrap();
    assert_eq!(r.pixel_budget, None);
    assert_eq!(r.pixel_budget_permits().unwrap(), None);

    // explicit → Some, resolved to a permit count (bytes / 4)
    let r: Render = serde_yaml_ng::from_str("jpeg_quality: 85\npixel_budget: 256MiB\n").unwrap();
    assert_eq!(r.pixel_budget_permits().unwrap(), Some((256 * 1024 * 1024) / 4));
}

#[test]
fn page_size_target_resolves_to_default() {
    let b = minimal_binding();
    assert_eq!(b.resolved_page_size_target(), DEFAULT_PAGE_SIZE_TARGET_BYTES);
    let mut b2 = minimal_binding();
    b2.page_size_target_bytes = Some(1234);
    assert_eq!(b2.resolved_page_size_target(), 1234);
}

#[test]
fn reconcile_every_cycles_resolves_to_default() {
    let b = minimal_binding();
    assert_eq!(b.resolved_reconcile_every_cycles(), DEFAULT_RECONCILE_EVERY_CYCLES);
    let mut b2 = minimal_binding();
    b2.reconcile_every_cycles = Some(7);
    assert_eq!(b2.resolved_reconcile_every_cycles(), 7);
}

#[test]
fn sidecar_size_warn_bytes_resolves_to_default() {
    let b = minimal_binding();
    assert_eq!(
        b.resolved_sidecar_size_warn_bytes().unwrap(),
        DEFAULT_SIDECAR_SIZE_WARN_BYTES
    );
    let mut b2 = minimal_binding();
    b2.sidecar_size_warn_bytes = Some("12GiB".into());
    assert_eq!(b2.resolved_sidecar_size_warn_bytes().unwrap(), 12 * 1024 * 1024 * 1024);
}

#[test]
fn compiler_defaults_round_trip() {
    let yaml = "window: 5min\ncompile_page_working_set_bytes: 512MiB\nrebalance:\n  enabled: false\n  window: 1d\n";
    let parsed: Compiler = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(parsed.window_dur().unwrap().as_secs(), 300);
    assert_eq!(parsed.compile_page_working_set().unwrap(), 512 * 1024 * 1024);
    // unset plan_budget falls back to default 8GiB.
    assert_eq!(parsed.compile_plan_budget().unwrap(), 8u64 * 1024 * 1024 * 1024);
    assert!(!parsed.rebalance.enabled);
    assert_eq!(parsed.rebalance.window_dur().unwrap().as_secs(), 24 * 3600);
}

#[test]
fn simplifier_defaults_to_naive() {
    let b = minimal_binding();
    assert_eq!(b.resolved_simplifier(), SimplifierKind::Naive);
}

#[test]
fn simplifier_naive_yaml_roundtrip() {
    let yaml = "naive";
    let parsed: SimplifierKind = serde_yaml_ng::from_str(yaml).unwrap();
    assert_eq!(parsed, SimplifierKind::Naive);
    let yaml = "guesswork";
    assert!(serde_yaml_ng::from_str::<SimplifierKind>(yaml).is_err());
}

#[test]
fn artifact_store_compatibility_garage_sets_required_flags() {
    let yaml = "type: s3\nbucket: b\ncompatibility: garage\n";
    let mut s: ArtifactStore = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(!s.allow_http);
    assert!(!s.allow_non_atomic_publish);
    assert!(s.conditional_put.is_none());
    s.apply_compatibility_profile();
    assert!(s.allow_http);
    assert!(s.allow_non_atomic_publish);
    assert_eq!(s.conditional_put.as_deref(), Some("disabled"));
    assert_eq!(s.compatibility, Some(StoreCompatibility::Garage));
}

#[test]
fn artifact_store_compatibility_garage_overrides_explicit_flags() {
    // profile is authoritative: deserialised individual flags lose to the
    // profile so the live store config matches the profile's contract.
    let yaml = "type: s3\nbucket: b\nallow_http: false\nconditional_put: etag\nallow_non_atomic_publish: false\ncompatibility: garage\n";
    let mut s: ArtifactStore = serde_yaml_ng::from_str(yaml).unwrap();
    s.apply_compatibility_profile();
    assert!(s.allow_http);
    assert_eq!(s.conditional_put.as_deref(), Some("disabled"));
    assert!(s.allow_non_atomic_publish);
}

#[test]
fn artifact_store_no_compatibility_leaves_flags_untouched() {
    let yaml = "type: s3\nbucket: b\nallow_http: true\n";
    let mut s: ArtifactStore = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(s.allow_http);
    assert!(!s.allow_non_atomic_publish);
    assert!(s.conditional_put.is_none());
    s.apply_compatibility_profile();
    assert!(s.allow_http);
    assert!(!s.allow_non_atomic_publish);
    assert!(s.conditional_put.is_none());
    assert!(s.compatibility.is_none());
}

#[test]
fn artifact_store_compatibility_unknown_profile_errors() {
    let yaml = "type: s3\nbucket: b\ncompatibility: minio\n";
    assert!(serde_yaml_ng::from_str::<ArtifactStore>(yaml).is_err());
}

#[test]
fn render_cog_client_defaults_to_secure_https_only() {
    let r: Render = serde_yaml_ng::from_str("{}").unwrap();
    assert!(!r.cog_client.allow_http, "cog_client must default to https-only");
}

#[test]
fn render_cog_client_allow_http_opt_in() {
    let yaml = "cog_client:\n  allow_http: true\n";
    let r: Render = serde_yaml_ng::from_str(yaml).unwrap();
    assert!(r.cog_client.allow_http);
}
