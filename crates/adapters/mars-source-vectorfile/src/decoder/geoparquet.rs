//! OGC GeoParquet 1.x decoder. Apache Parquet with a `geo` key in the
//! file-level metadata declaring per-column geometry encoding (WKB by
//! default). The decoder reads bytes through `parquet`'s synchronous
//! arrow reader; `parse_to_native=false` keeps the primary geometry
//! column as one of arrow's binary physical types (Binary / LargeBinary)
//! so the WKB bytes flow straight through to the reprojection layer
//! without a round-trip via native arrow geometry types.
//!
//! Spatial push-down: when the caller passes `Some(bbox)`, the decoder
//! prunes to row groups whose bbox covering intersects the request via the
//! geoparquet crate's `with_intersecting_row_groups`. Row-group prune is
//! preferred over `with_intersecting_row_filter` because the latter replaces
//! row-group selection with a per-row predicate, paying decode cost on
//! every row in every group. Files written without bbox covering metadata
//! transparently fall through to a full scan (no error).
//!
//! Attribute coverage: arrow primitive numerics (i8..i64 / u8..u32 /
//! f32, f64), booleans, utf8 and large_utf8 are mapped to `AttrValue`.
//! Other arrow types (binary, lists, structs, timestamps, decimals) are
//! lowered to `AttrValue::Null` rather than failing the row - matches the
//! flatgeobuf / geopackage decoders' "best-effort" attribute contract.

use std::collections::HashMap;

use arrow_array::cast::AsArray;
use arrow_array::types::{
    Float32Type, Float64Type, Int8Type, Int16Type, Int32Type, Int64Type, UInt8Type, UInt16Type, UInt32Type,
};
use arrow_array::{Array, BinaryArray, LargeBinaryArray};
use arrow_schema::DataType;
use bytes::Bytes;
use geoarrow_schema::CoordType;
use geoparquet::reader::GeoParquetReaderBuilder;
use mars_config::VectorFileFormat;
use mars_source::AttrValue;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

use super::{DecodedFeature, Decoder};
use crate::error::DecoderError;

/// GeoParquet decoder. Bytes (.parquet blob) -> per-feature `DecodedFeature`.
pub(crate) struct GeoParquetDecoder;

impl Decoder for GeoParquetDecoder {
    fn name(&self) -> &'static str {
        "geoparquet"
    }

    fn supports(&self, format: VectorFileFormat) -> bool {
        matches!(format, VectorFileFormat::GeoParquet)
    }

    fn decode(
        &self,
        bytes: &Bytes,
        bbox: Option<mars_types::Bbox>,
        sink: &mut dyn FnMut(DecodedFeature) -> bool,
    ) -> Result<(), DecoderError> {
        // bytes::Bytes implements ChunkReader so the parquet builder reads
        // pages directly out of the cached blob - no tempfile spool.
        let mut builder = ParquetRecordBatchReaderBuilder::try_new(bytes.clone()).map_err(parse_err)?;

        let geo_meta = builder
            .geoparquet_metadata()
            .ok_or_else(|| schema_err("parquet file has no 'geo' key-value metadata; not a GeoParquet container"))?
            .map_err(|e| schema_err(&format!("invalid geoparquet metadata: {e}")))?;

        // parse_to_native=false: keep geometries as opaque WKB so the
        // reprojection layer can mmap-walk the bytes without a native
        // arrow geometry round-trip.
        let target_schema = builder
            .geoarrow_schema(&geo_meta, false, CoordType::Separated)
            .map_err(|e| schema_err(&format!("inferring geoarrow schema: {e}")))?;

        // bbox push-down: prune to intersecting row groups. files without
        // bbox-covering metadata silently fall through to a full scan.
        if let Some(bb) = bbox {
            let rect = geo_types::Rect::new(
                geo_types::coord! { x: bb.min_x, y: bb.min_y },
                geo_types::coord! { x: bb.max_x, y: bb.max_y },
            );
            if let Ok(rgs) = builder.intersecting_row_groups(rect, &geo_meta, None) {
                builder = builder.with_row_groups(rgs);
            }
        }

        let reader = builder.build().map_err(parse_err)?;
        let target_schema_ref = target_schema.clone();
        let geoparquet_reader = geoparquet::reader::GeoParquetRecordBatchReader::try_new(reader, target_schema)
            .map_err(|e| schema_err(&format!("constructing geoparquet reader: {e}")))?;

        let primary_col = geo_meta.primary_column.clone();
        let primary_idx = target_schema_ref
            .index_of(&primary_col)
            .map_err(|e| schema_err(&format!("primary geometry column {primary_col:?} missing: {e}")))?;

        let mut row_idx: u64 = 0;
        for batch in geoparquet_reader {
            let batch = batch.map_err(parse_err)?;
            let geom_col = batch.column(primary_idx);

            // pre-collect per-row attribute values; columns scanned once each.
            let n_rows = batch.num_rows();
            let mut row_attrs: Vec<HashMap<String, AttrValue>> = (0..n_rows).map(|_| HashMap::new()).collect();
            for (col_idx, field) in batch.schema().fields().iter().enumerate() {
                if col_idx == primary_idx {
                    continue;
                }
                let col = batch.column(col_idx);
                let name = field.name().as_str();
                collect_attr_column(name, col.as_ref(), &mut row_attrs);
            }

            // parse_to_native=false leaves the primary column as one of arrow's
            // binary physical types; downcast directly to skip the geoarrow
            // wrapper allocation.
            match geom_col.data_type() {
                DataType::Binary => {
                    let a: &BinaryArray = geom_col.as_binary::<i32>();
                    if !emit_wkb_rows(a, &mut row_attrs, sink, &mut row_idx) {
                        return Ok(());
                    }
                }
                DataType::LargeBinary => {
                    let a: &LargeBinaryArray = geom_col.as_binary::<i64>();
                    if !emit_wkb_rows(a, &mut row_attrs, sink, &mut row_idx) {
                        return Ok(());
                    }
                }
                other => {
                    return Err(schema_err(&format!(
                        "geoparquet primary column has unexpected physical type {other:?} (expected Binary or LargeBinary)"
                    )));
                }
            }
        }
        let _ = row_idx;
        Ok(())
    }
}

/// Emit one `DecodedFeature` per non-null row, draining `row_attrs` in
/// place. Returns false when the sink signals cancel; the caller should
/// stop iterating batches.
fn emit_wkb_rows<O: arrow_array::OffsetSizeTrait>(
    a: &arrow_array::GenericBinaryArray<O>,
    row_attrs: &mut [HashMap<String, AttrValue>],
    sink: &mut dyn FnMut(DecodedFeature) -> bool,
    row_idx: &mut u64,
) -> bool {
    for (i, row) in row_attrs.iter_mut().enumerate().take(a.len()) {
        if a.is_null(i) {
            *row_idx = row_idx.saturating_add(1);
            continue;
        }
        let wkb_bytes = a.value(i);
        let attrs = std::mem::take(row);
        let cont = sink(DecodedFeature {
            feature_id: 0,
            geometry_wkb: Bytes::copy_from_slice(wkb_bytes),
            attributes: attrs,
        });
        *row_idx = row_idx.saturating_add(1);
        if !cont {
            return false;
        }
    }
    true
}

/// Map one arrow column into per-row `AttrValue` entries. Unsupported types
/// surface as `AttrValue::Null` (consistent with the other decoders'
/// best-effort attribute contract).
fn collect_attr_column(name: &str, col: &dyn Array, row_attrs: &mut [HashMap<String, AttrValue>]) {
    let n = col.len();
    debug_assert_eq!(n, row_attrs.len());
    match col.data_type() {
        DataType::Boolean => {
            let a = col.as_boolean();
            for (i, row) in row_attrs.iter_mut().enumerate().take(n) {
                let v = if a.is_null(i) {
                    AttrValue::Null
                } else {
                    AttrValue::Bool(a.value(i))
                };
                row.insert(name.to_string(), v);
            }
        }
        DataType::Int8 => copy_primitive_i64::<Int8Type>(name, col, row_attrs, i64::from),
        DataType::Int16 => copy_primitive_i64::<Int16Type>(name, col, row_attrs, i64::from),
        DataType::Int32 => copy_primitive_i64::<Int32Type>(name, col, row_attrs, i64::from),
        DataType::Int64 => copy_primitive_i64::<Int64Type>(name, col, row_attrs, |v| v),
        DataType::UInt8 => copy_primitive_i64::<UInt8Type>(name, col, row_attrs, i64::from),
        DataType::UInt16 => copy_primitive_i64::<UInt16Type>(name, col, row_attrs, i64::from),
        DataType::UInt32 => copy_primitive_i64::<UInt32Type>(name, col, row_attrs, i64::from),
        DataType::Float32 => copy_primitive_f64::<Float32Type>(name, col, row_attrs, f64::from),
        DataType::Float64 => copy_primitive_f64::<Float64Type>(name, col, row_attrs, |v| v),
        DataType::Utf8 => {
            let a = col.as_string::<i32>();
            for (i, row) in row_attrs.iter_mut().enumerate().take(n) {
                let v = if a.is_null(i) {
                    AttrValue::Null
                } else {
                    AttrValue::String(a.value(i).to_string())
                };
                row.insert(name.to_string(), v);
            }
        }
        DataType::LargeUtf8 => {
            let a = col.as_string::<i64>();
            for (i, row) in row_attrs.iter_mut().enumerate().take(n) {
                let v = if a.is_null(i) {
                    AttrValue::Null
                } else {
                    AttrValue::String(a.value(i).to_string())
                };
                row.insert(name.to_string(), v);
            }
        }
        // unsupported types surface as null - downstream filters on the
        // binding's attribute list still see the column, just empty.
        _ => {
            for row in row_attrs.iter_mut().take(n) {
                row.insert(name.to_string(), AttrValue::Null);
            }
        }
    }
}

fn copy_primitive_i64<T>(
    name: &str,
    col: &dyn Array,
    row_attrs: &mut [HashMap<String, AttrValue>],
    cast: fn(T::Native) -> i64,
) where
    T: arrow_array::ArrowPrimitiveType,
{
    let a = col.as_primitive::<T>();
    for (i, row) in row_attrs.iter_mut().enumerate().take(col.len()) {
        let v = if a.is_null(i) {
            AttrValue::Null
        } else {
            AttrValue::Int(cast(a.value(i)))
        };
        row.insert(name.to_string(), v);
    }
}

fn copy_primitive_f64<T>(
    name: &str,
    col: &dyn Array,
    row_attrs: &mut [HashMap<String, AttrValue>],
    cast: fn(T::Native) -> f64,
) where
    T: arrow_array::ArrowPrimitiveType,
{
    let a = col.as_primitive::<T>();
    for (i, row) in row_attrs.iter_mut().enumerate().take(col.len()) {
        let v = if a.is_null(i) {
            AttrValue::Null
        } else {
            AttrValue::Float(cast(a.value(i)))
        };
        row.insert(name.to_string(), v);
    }
}

fn parse_err<E: std::error::Error + Send + Sync + 'static>(e: E) -> DecoderError {
    DecoderError::Parse {
        format: "geoparquet",
        source: Box::new(e),
    }
}

fn schema_err(msg: &str) -> DecoderError {
    DecoderError::Schema(msg.to_string())
}

#[cfg(test)]
mod tests;
