#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use futures_util::StreamExt;
use mars_source::{CompileSession, FeatureId, SourceBinding, SourceCollectionId, SourceRowKey};

use super::*;
use crate::decoder::Registry;

fn key(index: u64) -> SourceRowKey {
    let mut k = [0u8; 16];
    k[..8].copy_from_slice(&index.to_be_bytes());
    SourceRowKey::from_bytes(k)
}

fn session(bytes: &[u8]) -> Box<VectorFileCompileSession> {
    // identity transform keeps the geojson coords verbatim so bbox is exact.
    let crs = CrsCode::new("EPSG:25832");
    let binding = SourceBinding::new(
        SourceCollectionId::new("roads"),
        "file:///roads.geojson",
        "",
        "id",
        vec!["name".to_string()],
        crs.clone(),
    )
    .unwrap();
    let plan = BindingPlan {
        uri: "file:///roads.geojson".to_string(),
        format: mars_config::VectorFileFormat::GeoJson,
        source_crs: crs.clone(),
    };
    Box::new(VectorFileCompileSession::new(
        Arc::new(Registry::with_builtin()),
        Bytes::copy_from_slice(bytes),
        binding,
        plan,
        crs,
    ))
}

const FIXTURE: &str = r#"{
    "type": "FeatureCollection",
    "features": [
        {"type":"Feature","id":10,"geometry":{"type":"Point","coordinates":[500000.0,6100000.0]},"properties":{"name":"a"}},
        {"type":"Feature","id":20,"geometry":{"type":"Point","coordinates":[510000.0,6110000.0]},"properties":{"name":"b"}}
    ]
}"#;

#[tokio::test]
async fn summary_pass_emits_bbox_and_monotonic_keys() {
    let mut s = session(FIXTURE.as_bytes());
    let stream = s.stream_geometry_summary().await.unwrap();
    let summaries: Vec<_> = stream.map(Result::unwrap).collect().await;

    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].feature_id, FeatureId::I64(10));
    assert_eq!(summaries[1].feature_id, FeatureId::I64(20));
    // decode-order keys, strictly ascending.
    assert_eq!(summaries[0].row_key, key(0));
    assert_eq!(summaries[1].row_key, key(1));
    assert!(summaries[0].row_key < summaries[1].row_key);
    assert_eq!(summaries[0].bbox, [500_000.0, 6_100_000.0, 500_000.0, 6_100_000.0]);
    assert!(summaries[0].geom_byte_length > 0);
}

#[tokio::test]
async fn row_pass_keys_join_the_summary_pass() {
    let mut s = session(FIXTURE.as_bytes());

    let summary_keys: Vec<SourceRowKey> = s
        .stream_geometry_summary()
        .await
        .unwrap()
        .map(|r| r.unwrap().row_key)
        .collect()
        .await;

    let rows: Vec<_> = s.stream_rows().await.unwrap().map(Result::unwrap).collect().await;
    assert_eq!(rows.len(), 2);
    let row_keys: Vec<SourceRowKey> = rows.iter().map(|r| r.row_key).collect();
    assert_eq!(row_keys, summary_keys);

    assert_eq!(rows[0].feature_id, FeatureId::I64(10));
    assert!(!rows[0].geometry.is_empty());
    assert_eq!(rows[0].attributes.len(), 1);
    assert_eq!(rows[0].attributes[0].0, "name");

    s.commit().await.unwrap();
}
