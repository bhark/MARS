//! end-to-end coverage of `VectorFileSource::stream_rows` decoding a
//! GeoParquet payload served from wiremock. mirrors the wiremock_http_decode
//! shape but synthesises the parquet on the fly so no binary blob lands in
//! the repo.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "common/mod.rs"]
mod common;

use std::sync::Arc;

use arrow_array::builder::GenericBinaryBuilder;
use arrow_array::{Int32Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use bytes::Bytes;
use geoarrow_schema::WkbType;
use geoparquet::writer::{GeoParquetRecordBatchEncoder, GeoParquetWriterOptionsBuilder};
use mars_config::VectorFileFormat;
use parquet::arrow::ArrowWriter;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::common::{binding_for, collect_rows, parse_wkb_point, source_with_temp_cache};

/// little-endian OGC WKB POINT(x, y).
fn point_wkb(x: f64, y: f64) -> Vec<u8> {
    let mut blob = Vec::with_capacity(21);
    blob.push(0x01);
    blob.extend_from_slice(&1u32.to_le_bytes());
    blob.extend_from_slice(&x.to_le_bytes());
    blob.extend_from_slice(&y.to_le_bytes());
    blob
}

/// synthesise a 3-feature geoparquet file with a WKB geometry column and a
/// string `name` attribute. matches the binding's attribute projection
/// (`["name"]`) used by `binding_for`.
fn build_three_points_geoparquet() -> Vec<u8> {
    const GEOM_COL: &str = "geometry";
    let options = GeoParquetWriterOptionsBuilder::default()
        .set_generate_covering(false)
        .set_primary_column(GEOM_COL.to_string())
        .build();

    let wkb_field = Field::new(GEOM_COL, DataType::Binary, false).with_extension_type(WkbType::default());
    let id_field = Field::new("id", DataType::Int32, false);
    let name_field = Field::new("name", DataType::Utf8, true);
    let schema = Arc::new(Schema::new(vec![wkb_field, id_field, name_field]));

    let mut g = GenericBinaryBuilder::<i32>::new();
    g.append_value(point_wkb(0.0, 0.0));
    g.append_value(point_wkb(10.0, 10.0));
    g.append_value(point_wkb(20.0, 20.0));
    let geom = Arc::new(g.finish());
    let id = Arc::new(Int32Array::from(vec![1, 2, 3]));
    let name = Arc::new(StringArray::from(vec![Some("a"), Some("b"), Some("c")]));

    let batch = RecordBatch::try_new(schema.clone(), vec![geom, id, name]).unwrap();
    let mut encoder = GeoParquetRecordBatchEncoder::try_new(schema.as_ref(), &options).unwrap();
    let target_schema = encoder.target_schema();
    let mut buf: Vec<u8> = Vec::new();
    {
        let mut writer = ArrowWriter::try_new(&mut buf, target_schema, None).unwrap();
        let encoded = encoder.encode_record_batch(&batch).unwrap();
        writer.write(&encoded).unwrap();
        let kv = encoder.into_keyvalue().unwrap();
        writer.append_key_value_metadata(kv);
        writer.finish().unwrap();
    }
    buf
}

async fn mount_object(server: &MockServer, path_str: &str, body: Vec<u8>) {
    let body_len = body.len();
    Mock::given(method("HEAD"))
        .and(path(path_str))
        .respond_with(ResponseTemplate::new(200).insert_header("Content-Length", body_len.to_string().as_str()))
        .expect(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(path_str))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn http_get_decodes_geoparquet_to_three_row_stream() {
    let server = MockServer::start().await;
    let parquet = build_three_points_geoparquet();
    mount_object(&server, "/three.parquet", parquet).await;

    let (src, _tmp) = source_with_temp_cache("EPSG:25832").await;
    // matching source_crs disables reprojection so we test pure decode wiring.
    let binding = binding_for(&server, "/three.parquet", VectorFileFormat::GeoParquet, "EPSG:25832");
    let rows = collect_rows(Arc::new(src), binding).await;

    assert_eq!(rows.len(), 3, "expected three features, got {}", rows.len());
    // each row a 21-byte POINT, coordinates intact (no reprojection).
    let mut coords: Vec<(f64, f64)> = rows
        .iter()
        .map(|r| parse_wkb_point(&Bytes::copy_from_slice(&r.geometry)))
        .collect();
    coords.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(coords, vec![(0.0, 0.0), (10.0, 10.0), (20.0, 20.0)]);

    // string attribute round-trip survives the binding projection.
    let names: Vec<String> = rows
        .iter()
        .filter_map(|r| {
            r.attributes
                .iter()
                .find(|(k, _)| k == "name")
                .and_then(|(_, v)| match v {
                    mars_source::AttrValue::String(s) => Some(s.clone()),
                    _ => None,
                })
        })
        .collect();
    assert_eq!(names.len(), 3, "expected three names, got {names:?}");
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(sorted, vec!["a".to_string(), "b".to_string(), "c".to_string()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn geoparquet_extension_inference_picks_decoder() {
    // smoke-test the .parquet extension -> GeoParquet inference path - no
    // explicit `#format=` fragment on the binding.
    let server = MockServer::start().await;
    let parquet = build_three_points_geoparquet();
    mount_object(&server, "/auto.parquet", parquet).await;

    let (src, _tmp) = source_with_temp_cache("EPSG:25832").await;
    // we bypass binding_for so the from-uri carries no fragment.
    let from = format!("{}/auto.parquet#source_crs=EPSG:25832", server.uri());
    let binding = mars_source::SourceBinding::new(
        mars_types::SourceCollectionId::new("ext_under_test"),
        from,
        "geom",
        "id",
        vec!["name".into()],
        mars_types::CrsCode::new("EPSG:25832"),
    )
    .expect("binding");
    let rows = collect_rows(Arc::new(src), binding).await;
    assert_eq!(rows.len(), 3);
}
