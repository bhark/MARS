#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use arrow_array::builder::GenericBinaryBuilder;
use arrow_array::{Float64Array, Int32Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use bytes::Bytes;
use geoarrow_schema::WkbType;
use geoparquet::writer::{GeoParquetRecordBatchEncoder, GeoParquetWriterOptionsBuilder};
use mars_types::Bbox;
use parquet::arrow::ArrowWriter;
use parquet::file::properties::WriterProperties;

use super::*;

/// Encode an OGC WKB POINT (xy, little-endian).
fn point_wkb(x: f64, y: f64) -> Vec<u8> {
    let mut blob = Vec::with_capacity(21);
    blob.push(0x01); // little-endian
    blob.extend_from_slice(&1u32.to_le_bytes()); // type 1 = Point
    blob.extend_from_slice(&x.to_le_bytes());
    blob.extend_from_slice(&y.to_le_bytes());
    blob
}

/// Build a tiny in-memory GeoParquet with three point features and two
/// attribute columns (one int, one float, one string).
fn synth_geoparquet_bytes() -> Vec<u8> {
    const GEOM_COL: &str = "geometry";

    let options = GeoParquetWriterOptionsBuilder::default()
        // disable bbox covering generation - simplest schema for the round-trip.
        // a real-world GeoParquet 1.1 file would carry one, but the decoder
        // doesn't require it today (no spatial push-down yet).
        .set_generate_covering(false)
        .set_primary_column(GEOM_COL.to_string())
        .build();

    // input schema: geometry column as Binary with the geoarrow.wkb extension
    // marker (so the writer keeps it as WKB instead of re-encoding to native).
    let wkb_field = Field::new(GEOM_COL, DataType::Binary, false).with_extension_type(WkbType::default());
    let id_field = Field::new("id", DataType::Int32, false);
    let name_field = Field::new("name", DataType::Utf8, true);
    let score_field = Field::new("score", DataType::Float64, true);
    let schema = Arc::new(Schema::new(vec![wkb_field, id_field, name_field, score_field]));

    // build the geometry column as a Binary array holding raw WKB bytes.
    let mut geom_builder = GenericBinaryBuilder::<i32>::new();
    geom_builder.append_value(point_wkb(10.0, 20.0));
    geom_builder.append_value(point_wkb(30.0, 40.0));
    geom_builder.append_value(point_wkb(-7.5, 55.25));
    let geom_array = Arc::new(geom_builder.finish());

    let id_array = Arc::new(Int32Array::from(vec![1, 2, 3]));
    let name_array = Arc::new(StringArray::from(vec![Some("alpha"), Some("beta"), Some("gamma")]));
    let score_array = Arc::new(Float64Array::from(vec![Some(1.5), Some(2.5), Some(3.5)]));

    let batch = RecordBatch::try_new(schema.clone(), vec![geom_array, id_array, name_array, score_array]).unwrap();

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

#[test]
fn decodes_three_points_with_attributes() {
    let bytes = Bytes::from(synth_geoparquet_bytes());
    let mut got: Vec<DecodedFeature> = Vec::new();
    GeoParquetDecoder
        .decode(&bytes, None, &mut |f| {
            got.push(f);
            true
        })
        .unwrap();
    assert_eq!(got.len(), 3);

    // wkb sanity: byte_order(1) + type(4) + 2*f64 per row.
    for f in &got {
        assert_eq!(f.geometry_wkb.len(), 1 + 4 + 16);
        assert_eq!(f.geometry_wkb[0], 1);
    }

    // attribute round-trip: names come back as String, ids as Int, scores as Float.
    let names: Vec<String> = got
        .iter()
        .filter_map(|f| match f.attributes.get("name") {
            Some(AttrValue::String(s)) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert!(names.contains(&"alpha".to_string()));
    assert!(names.contains(&"beta".to_string()));
    assert!(names.contains(&"gamma".to_string()));

    let ids: Vec<i64> = got
        .iter()
        .filter_map(|f| match f.attributes.get("id") {
            Some(AttrValue::Int(i)) => Some(*i),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 3);

    let scores: Vec<f64> = got
        .iter()
        .filter_map(|f| match f.attributes.get("score") {
            Some(AttrValue::Float(v)) => Some(*v),
            _ => None,
        })
        .collect();
    assert_eq!(scores.len(), 3);
}

#[test]
fn sink_cancel_stops_iteration() {
    let bytes = Bytes::from(synth_geoparquet_bytes());
    let mut count = 0;
    GeoParquetDecoder
        .decode(&bytes, None, &mut |_| {
            count += 1;
            // cancel after the first row.
            false
        })
        .unwrap();
    assert_eq!(count, 1);
}

/// Build a geoparquet with two row groups (one per spatial cluster) and
/// bbox-covering metadata, so a bbox push-down prunes the non-overlapping
/// group out at row-group selection time.
fn synth_two_rowgroup_bytes() -> Vec<u8> {
    const GEOM_COL: &str = "geometry";

    let options = GeoParquetWriterOptionsBuilder::default()
        .set_generate_covering(true)
        .set_primary_column(GEOM_COL.to_string())
        .build();

    let wkb_field = Field::new(GEOM_COL, DataType::Binary, false).with_extension_type(WkbType::default());
    let id_field = Field::new("id", DataType::Int32, false);
    let schema = Arc::new(Schema::new(vec![wkb_field, id_field]));

    // batch A: near (10, 20) cluster
    let mut g_a = GenericBinaryBuilder::<i32>::new();
    g_a.append_value(point_wkb(10.0, 20.0));
    g_a.append_value(point_wkb(11.0, 21.0));
    g_a.append_value(point_wkb(12.0, 22.0));
    let batch_a = RecordBatch::try_new(
        schema.clone(),
        vec![Arc::new(g_a.finish()), Arc::new(Int32Array::from(vec![1, 2, 3]))],
    )
    .unwrap();

    // batch B: far away (500, 500) cluster
    let mut g_b = GenericBinaryBuilder::<i32>::new();
    g_b.append_value(point_wkb(500.0, 500.0));
    g_b.append_value(point_wkb(501.0, 501.0));
    let batch_b = RecordBatch::try_new(
        schema.clone(),
        vec![Arc::new(g_b.finish()), Arc::new(Int32Array::from(vec![4, 5]))],
    )
    .unwrap();

    let mut encoder = GeoParquetRecordBatchEncoder::try_new(schema.as_ref(), &options).unwrap();
    let target_schema = encoder.target_schema();
    let mut buf: Vec<u8> = Vec::new();
    {
        // tiny row-group size guarantees each batch lands in its own group.
        let props = WriterProperties::builder().set_max_row_group_row_count(Some(3)).build();
        let mut writer = ArrowWriter::try_new(&mut buf, target_schema, Some(props)).unwrap();
        let enc_a = encoder.encode_record_batch(&batch_a).unwrap();
        writer.write(&enc_a).unwrap();
        writer.flush().unwrap(); // close row group 0
        let enc_b = encoder.encode_record_batch(&batch_b).unwrap();
        writer.write(&enc_b).unwrap();
        let kv = encoder.into_keyvalue().unwrap();
        writer.append_key_value_metadata(kv);
        writer.finish().unwrap();
    }
    buf
}

#[test]
fn bbox_prunes_nonoverlapping_row_groups() {
    let bytes = Bytes::from(synth_two_rowgroup_bytes());

    // sanity: with no bbox the decoder yields every row.
    let mut all: Vec<DecodedFeature> = Vec::new();
    GeoParquetDecoder
        .decode(&bytes, None, &mut |f| {
            all.push(f);
            true
        })
        .unwrap();
    assert_eq!(all.len(), 5, "full scan must see both row groups");

    // bbox covering only cluster A. push-down should drop cluster B's row
    // group entirely; cluster A rows survive (none re-tested in-batch).
    let bbox = Bbox::new(0.0, 0.0, 100.0, 100.0);
    let mut pruned: Vec<DecodedFeature> = Vec::new();
    GeoParquetDecoder
        .decode(&bytes, Some(bbox), &mut |f| {
            pruned.push(f);
            true
        })
        .unwrap();
    assert_eq!(pruned.len(), 3, "bbox push-down must prune the far cluster's row group");
}

#[test]
fn rejects_non_geoparquet_bytes() {
    let mut buf: Vec<u8> = Vec::new();
    {
        // a plain parquet file without the geo key.
        let schema = Arc::new(Schema::new(vec![Field::new("x", DataType::Int32, false)]));
        let id_array = Arc::new(Int32Array::from(vec![1, 2, 3]));
        let batch = RecordBatch::try_new(schema.clone(), vec![id_array]).unwrap();
        let mut writer = ArrowWriter::try_new(&mut buf, schema, None).unwrap();
        writer.write(&batch).unwrap();
        writer.finish().unwrap();
    }
    let err = GeoParquetDecoder
        .decode(&Bytes::from(buf), None, &mut |_| true)
        .unwrap_err();
    match err {
        DecoderError::Schema(msg) => assert!(msg.contains("no 'geo' key")),
        other => panic!("expected schema error, got {other:?}"),
    }
}
