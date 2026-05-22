#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use bytes::Bytes;
use kube::core::ObjectMeta;
use mars_definition_source::DefinitionSourceError;
use mars_test_support::definition_source::FakeDefinitionSource;
use serde_json::json;

use super::*;
use crate::crd::cluster::{ClusterDefaults, MarsServiceCluster, MarsServiceClusterSpec};
use crate::crd::definition::{ClusterRef, DefinitionSpec};
use crate::crd::spec::{MarsService, MarsServiceSpec};

// cue-eval-driven tests require the `cue` binary on PATH. mirrors the
// guard used in bin/mars/tests/smoke.rs.
fn cue_available() -> bool {
    std::process::Command::new("cue").arg("version").output().is_ok()
}

fn cluster() -> MarsServiceCluster {
    MarsServiceCluster {
        metadata: ObjectMeta {
            name: Some("prod-eu".into()),
            ..ObjectMeta::default()
        },
        spec: MarsServiceClusterSpec {
            sources_catalog: vec![json!({
                "id": "kf_postgis",
                "native_crs": "EPSG:25832",
                "type": "postgis",
                "dsn": "postgresql://catalog/db"
            })],
            artifact_store: json!({
                "store": { "type": "fs", "path": "/var/lib/mars/artifacts" },
                "cache": { "path": "/var/cache/mars/artifacts", "max_size": "1GiB" }
            }),
            reprojection: None,
            observability: None,
            defaults: ClusterDefaults::default(),
        },
        status: None,
    }
}

fn svc() -> MarsService {
    MarsService {
        metadata: ObjectMeta {
            name: Some("dagi".into()),
            namespace: Some("gis".into()),
            ..ObjectMeta::default()
        },
        spec: MarsServiceSpec {
            cluster_ref: ClusterRef { name: "prod-eu".into() },
            definition: DefinitionSpec {
                // cue payload is shipped via FakeDefinitionSource; the field
                // only has to be non-empty to satisfy variant counting.
                inline: Some(std::collections::BTreeMap::from([(
                    "service.cue".into(),
                    "ignored: used via FakeDefinitionSource".into(),
                )])),
                ..DefinitionSpec::default()
            },
            sources: vec!["kf_postgis".into()],
            ..MarsServiceSpec::default()
        },
        status: None,
    }
}

// minimal valid #RenderDefinition shape, expressed without importing the
// mars-schema package so the tests stay self-contained (the staged module
// has no replaces wired up to the real schema cue.mod).
const DEFINITION_CUE: &str = r#"package service

render: {
    service: { name: "dagi" }
    scales: {
        bands: [
            { name: "hi", max_denom_exclusive: 25000 },
        ]
    }
    layers: [
        {
            name: "admin"
            type: "polygon"
            sources: [
                {
                    source: "kf_postgis"
                    kind: "postgis_table"
                    from: "public.admin"
                    geometry_column: "geom"
                    band: "hi"
                },
            ]
        },
    ]
}
"#;

#[tokio::test]
async fn happy_path_composes_round_trippable_config() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cr = svc();
    let cluster = cluster();
    let spec = cr.spec.definition.clone();
    let fake = FakeDefinitionSource::new(Bytes::from(DEFINITION_CUE), "rev-1");

    let out = compose_from_source(&cr, &cluster, &spec, &fake)
        .await
        .expect("compose ok");

    assert_eq!(out.definition.adapter, "inline");
    assert_eq!(out.definition.revision, "rev-1");
    let json = crate::config_json::canonicalize_json(&out.config).expect("canonicalise");
    let _: mars_config::Config = serde_json::from_str(&json).expect("re-parse composed config");
}

#[tokio::test]
async fn configmap_dry_run_matches_composed_config_byte_for_byte() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    use crate::children::{configmap, test_support};

    let mut cr = svc();
    cr.metadata.name = Some("demo".into());
    cr.metadata.namespace = Some("gis".into());
    let cluster = cluster();
    let spec = cr.spec.definition.clone();
    let fake = FakeDefinitionSource::new(Bytes::from(DEFINITION_CUE), "rev-1");

    let out = compose_from_source(&cr, &cluster, &spec, &fake)
        .await
        .expect("compose ok");
    let expected_json = crate::config_json::canonicalize_json(&out.config).expect("canonicalise");

    let (cm, _) = configmap::build(&cr, &out.config, test_support::owner_ref()).expect("build cm");
    let data = cm.data.expect("cm has data");
    let actual_json = data.get("mars.json").expect("mars.json key present");
    assert_eq!(actual_json, &expected_json);

    let _: mars_config::Config = serde_json::from_str(actual_json).expect("configmap payload parses as Config");
}

#[tokio::test]
async fn fetch_error_surfaces_as_typed_error() {
    let cr = svc();
    let cluster = cluster();
    let spec = cr.spec.definition.clone();
    let fake = FakeDefinitionSource::new(Bytes::from(DEFINITION_CUE), "rev-1");
    fake.fail_next_fetch(DefinitionSourceError::NotFound { what: "missing".into() });

    let err = compose_from_source(&cr, &cluster, &spec, &fake)
        .await
        .expect_err("must fail");
    assert!(matches!(err, OperatorError::DefinitionFetch(_)), "{err:?}");
}

#[tokio::test]
async fn non_utf8_payload_surfaces_decode_error() {
    let cr = svc();
    let cluster = cluster();
    let spec = cr.spec.definition.clone();
    let fake = FakeDefinitionSource::new(Bytes::from_static(&[0xff, 0xfe, 0xfd]), "rev-1");

    let err = compose_from_source(&cr, &cluster, &spec, &fake)
        .await
        .expect_err("must fail");
    assert!(matches!(err, OperatorError::DefinitionDecode(_)), "{err:?}");
}

#[tokio::test]
async fn malformed_cue_surfaces_eval_error() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cr = svc();
    let cluster = cluster();
    let spec = cr.spec.definition.clone();
    let fake = FakeDefinitionSource::new(Bytes::from_static(b"@@@ not cue"), "rev-1");

    let err = compose_from_source(&cr, &cluster, &spec, &fake)
        .await
        .expect_err("must fail");
    assert!(
        matches!(
            err,
            OperatorError::DefinitionEval { .. } | OperatorError::DefinitionDecode(_)
        ),
        "{err:?}"
    );
}

#[tokio::test]
async fn unknown_source_id_surfaces_compose_error() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cr = svc();
    cr.spec.sources = vec!["does_not_exist".into()];
    let cluster = cluster();
    let spec = cr.spec.definition.clone();
    let fake = FakeDefinitionSource::new(Bytes::from(DEFINITION_CUE), "rev-1");

    let err = compose_from_source(&cr, &cluster, &spec, &fake)
        .await
        .expect_err("must fail");
    assert!(matches!(err, OperatorError::Compose(_)), "{err:?}");
}
