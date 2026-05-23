//! Per-call SQL builder.
//!
//! Page-keyed entry points (`stream_rows` for bootstrap, `stream_rows_by_id`
//! for incremental rebuild) on top of the same SQL builder + row decoder.

use bytes::Bytes;
use deadpool_postgres::Pool;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use mars_source::{
    AttrSchema, AttrTypeHint, AttrValue, BucketProjection, DimensionSpec, DimensionTuple, DimensionValue, RowBytes,
    SourceBinding, SourceError, SourceRowKey,
};
use tokio_postgres::types::{ToSql, Type};

use crate::SqlParam;
use crate::lower::lower_to_sql;
use crate::quote::{quote_ident, render_from_target};

const PG_ID_BATCH: usize = 16_384;

/// Stream every row of `binding`'s table in pg-table order. The producer runs
/// on a spawned task so the returned stream owns nothing borrowed from the
/// pool checkout; back-pressure flows through a bounded mpsc channel.
pub(crate) async fn stream_rows(
    pool: Pool,
    binding: SourceBinding,
) -> Result<BoxStream<'static, Result<RowBytes, SourceError>>, SourceError> {
    // build the SQL up front so we surface bad identifiers as InvalidBinding /
    // backend errors before the producer task is spawned.
    let (sql, params) = build_full_table_query(&binding)?;

    // bounded channel so a slow consumer back-pressures the producer rather
    // than letting an unbounded queue grow during a 50M-row bootstrap.
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<RowBytes, SourceError>>(64);

    tokio::spawn(async move {
        let send_err = |e: SourceError, tx: &tokio::sync::mpsc::Sender<_>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Err(e)).await;
            }
        };

        let client = match pool.get().await {
            Ok(c) => c,
            Err(e) => {
                send_err(SourceError::backend("pool checkout", e), &tx).await;
                return;
            }
        };
        let row_stream = match client.query_raw(&sql, params.iter()).await {
            Ok(s) => s,
            Err(e) => {
                send_err(SourceError::backend("query_raw full_table", e), &tx).await;
                return;
            }
        };
        tokio::pin!(row_stream);
        while let Some(item) = row_stream.next().await {
            let decoded = match item {
                Ok(row) => decode_row(&row, &binding),
                Err(e) => Err(SourceError::backend("row stream", e)),
            };
            if tx.send(decoded).await.is_err() {
                break;
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
    Ok(Box::pin(stream))
}

pub(crate) async fn stream_rows_by_id(
    pool: Pool,
    binding: SourceBinding,
    ids: Vec<i64>,
) -> Result<BoxStream<'static, Result<RowBytes, SourceError>>, SourceError> {
    let (sql, filter_params) = build_feature_ids_query(&binding)?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<RowBytes, SourceError>>(64);

    if ids.is_empty() {
        drop(tx);
        let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
        return Ok(Box::pin(stream));
    }

    tokio::spawn(async move {
        let send_err = |e: SourceError, tx: &tokio::sync::mpsc::Sender<_>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Err(e)).await;
            }
        };

        let client = match pool.get().await {
            Ok(c) => c,
            Err(e) => {
                send_err(SourceError::backend("pool checkout", e), &tx).await;
                return;
            }
        };

        for chunk in ids.chunks(PG_ID_BATCH) {
            let chunk_ids = chunk.to_vec();
            // $1 = id array, $2.. = binding filter params (if any).
            let mut bound: Vec<&(dyn ToSql + Sync)> = Vec::with_capacity(1 + filter_params.len());
            bound.push(&chunk_ids);
            for p in &filter_params {
                bound.push(p);
            }
            let row_stream = match client.query_raw(&sql, bound).await {
                Ok(s) => s,
                Err(e) => {
                    send_err(SourceError::backend("query_raw feature_ids", e), &tx).await;
                    return;
                }
            };
            tokio::pin!(row_stream);
            while let Some(item) = row_stream.next().await {
                let decoded = match item {
                    Ok(row) => decode_row(&row, &binding),
                    Err(e) => Err(SourceError::backend("row stream", e)),
                };
                if tx.send(decoded).await.is_err() {
                    return;
                }
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
    Ok(Box::pin(stream))
}

/// stream every feature id from `binding`'s table; used by the periodic
/// reconciliation hook to compare the source id set against the
/// page-membership sidecar's id set.
pub(crate) async fn stream_feature_ids(
    pool: Pool,
    binding: SourceBinding,
) -> Result<BoxStream<'static, Result<i64, SourceError>>, SourceError> {
    let (sql, params) = build_feature_ids_only_query(&binding)?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<i64, SourceError>>(64);

    tokio::spawn(async move {
        let send_err = |e: SourceError, tx: &tokio::sync::mpsc::Sender<_>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Err(e)).await;
            }
        };
        let client = match pool.get().await {
            Ok(c) => c,
            Err(e) => {
                send_err(SourceError::backend("pool checkout", e), &tx).await;
                return;
            }
        };
        let row_stream = match client.query_raw(&sql, params.iter()).await {
            Ok(s) => s,
            Err(e) => {
                send_err(SourceError::backend("query_raw stream_feature_ids", e), &tx).await;
                return;
            }
        };
        tokio::pin!(row_stream);
        while let Some(item) = row_stream.next().await {
            let decoded = match item {
                Ok(row) => match read_int(&row, 0) {
                    Ok(Some(id)) if id >= 0 => Ok(id),
                    Ok(Some(id)) => Err(SourceError::backend_msg(
                        "stream_feature_ids",
                        format!("negative feature id rejected: {id}"),
                    )),
                    Ok(None) => Err(SourceError::backend_msg(
                        "stream_feature_ids",
                        "feature id column is NULL",
                    )),
                    Err(e) => Err(e),
                },
                Err(e) => Err(SourceError::backend("row stream", e)),
            };
            if tx.send(decoded).await.is_err() {
                break;
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
    Ok(Box::pin(stream))
}

fn build_feature_ids_only_query(binding: &SourceBinding) -> Result<(String, Vec<SqlParam>), SourceError> {
    let from_q = render_from_target(&binding.from)?;
    let id_q = quote_ident(&binding.id_field)?;
    let mut sql = format!("SELECT {id_q} FROM {from_q}");
    let mut params: Vec<SqlParam> = Vec::new();
    if binding.filter.is_some() {
        // no other WHERE on this query, so insert the keyword before the AND
        // helper would. keep the helper's leading " AND ": stitch a no-op
        // `WHERE TRUE` so placeholders stay clean.
        sql.push_str(" WHERE TRUE");
        append_binding_filter(&mut sql, &mut params, binding, 0)?;
    }
    Ok((sql, params))
}

/// `SELECT id, ST_AsBinary(geom), attrs..., dim_buckets... FROM s.t WHERE
/// geom IS NOT NULL` -- no spatial filter, no ORDER BY. Used by snapshot
/// bootstrap. NULL geoms are filtered server-side: ST_AsBinary(NULL)
/// decodes as a NULL bytea which the non-Option Vec<u8> decoder cannot
/// represent, and a row with no geometry has nothing to render anyway.
pub(crate) fn build_full_table_query(binding: &SourceBinding) -> Result<(String, Vec<SqlParam>), SourceError> {
    let from_q = render_from_target(&binding.from)?;
    let id_q = quote_ident(&binding.id_field)?;
    let geom_q = quote_ident(&binding.geometry_field)?;

    let mut select = format!("{id_q}, ST_AsBinary({geom_q}) AS geom");
    for a in binding.attribute_names() {
        let q = quote_ident(a)?;
        select.push_str(", ");
        select.push_str(&q);
    }
    append_dim_select(&mut select, &binding.dimensions)?;
    let mut sql = format!("SELECT {select} FROM {from_q} WHERE {geom_q} IS NOT NULL");
    let mut params: Vec<SqlParam> = Vec::new();
    append_binding_filter(&mut sql, &mut params, binding, 0)?;
    Ok((sql, params))
}

fn build_feature_ids_query(binding: &SourceBinding) -> Result<(String, Vec<SqlParam>), SourceError> {
    let from_q = render_from_target(&binding.from)?;
    let id_q = quote_ident(&binding.id_field)?;
    let geom_q = quote_ident(&binding.geometry_field)?;

    let mut select = format!("{id_q}, ST_AsBinary({geom_q}) AS geom");
    for a in binding.attribute_names() {
        let q = quote_ident(a)?;
        select.push_str(", ");
        select.push_str(&q);
    }
    append_dim_select(&mut select, &binding.dimensions)?;
    // mirror build_full_table_query: NULL geoms have no rendering surface and
    // would crash the non-Option Vec<u8> decoder.
    let mut sql = format!("SELECT {select} FROM {from_q} WHERE {id_q} = ANY($1::bigint[]) AND {geom_q} IS NOT NULL");
    // id-array sits at $1, so the binding filter's placeholders start at $2.
    let mut params: Vec<SqlParam> = Vec::new();
    append_binding_filter(&mut sql, &mut params, binding, 1)?;
    Ok((sql, params))
}

/// append per-dimension bucket projections to the SELECT list. each dim
/// produces one column whose decoded value feeds the row's `dim_tuple`.
/// time buckets project an `int8` of unix milliseconds (`EXTRACT(EPOCH ...)`
/// stays on the server so the adapter has no chrono / time dep); numeric
/// steps project `float8`.
pub(crate) fn append_dim_select(select: &mut String, dims: &[DimensionSpec]) -> Result<(), SourceError> {
    for d in dims {
        let field_q = quote_ident(&d.field)?;
        let frag = match &d.bucket {
            BucketProjection::None => format!("({field_q})::text"),
            BucketProjection::TimeBucketSecs(secs) => time_bucket_sql(&field_q, *secs),
            BucketProjection::NumericStep(step) => {
                format!("(floor(({field_q})::float8 / {s}) * {s})::float8", s = step.get())
            }
        };
        select.push_str(", ");
        select.push_str(&frag);
    }
    Ok(())
}

/// canonical-size time buckets lower to `date_trunc(unit, col)`; everything
/// else falls back to `date_bin('<secs> seconds', col, TIMESTAMPTZ 'epoch')`.
/// the result is converted to unix milliseconds (`int8`) server-side so the
/// row decoder reads a plain integer regardless of timestamp variant.
fn time_bucket_sql(field_q: &str, secs: i64) -> String {
    let bucketed = match secs {
        60 => format!("date_trunc('minute', {field_q})"),
        3_600 => format!("date_trunc('hour', {field_q})"),
        86_400 => format!("date_trunc('day', {field_q})"),
        // mars-config flattens 'M' / 'Y' to 30 / 365 days, so the matching
        // canonical buckets are these exact values. otherwise date_bin.
        s if s == 30 * 86_400 => format!("date_trunc('month', {field_q})"),
        s if s == 365 * 86_400 => format!("date_trunc('year', {field_q})"),
        s => format!("date_bin('{s} seconds', {field_q}, TIMESTAMPTZ 'epoch')"),
    };
    format!("(extract(epoch from {bucketed}) * 1000)::int8")
}

/// AND the binding's `filter` (if any) into `sql`, pushing the lowered
/// params onto `params`. `prior_params` is the count of placeholders the
/// caller has already bound before us; the lowerer numbers from
/// `prior_params + params.len() + 1`.
pub(crate) fn append_binding_filter(
    sql: &mut String,
    params: &mut Vec<SqlParam>,
    binding: &SourceBinding,
    prior_params: usize,
) -> Result<(), SourceError> {
    if let Some(expr) = binding.filter.as_ref() {
        let start = prior_params + params.len() + 1;
        let (frag, fparams) = lower_to_sql(expr, binding, start)?;
        sql.push_str(" AND (");
        sql.push_str(&frag);
        sql.push(')');
        params.extend(fparams);
    }
    Ok(())
}

/// pub-crate alias so the compile-session module can reuse the row decoder
/// without re-deriving it.
pub(crate) fn decode_row_pub(row: &tokio_postgres::Row, binding: &SourceBinding) -> Result<RowBytes, SourceError> {
    decode_row(row, binding)
}

fn decode_row(row: &tokio_postgres::Row, binding: &SourceBinding) -> Result<RowBytes, SourceError> {
    // col 0 = id, col 1 = wkb geom, col 2.. = attrs in binding order, then
    // one column per dimension projection (in declared order). NULL ids
    // would silently coerce to 0 in some pg type paths; reject them up front
    // so a row with no id can never collide with a real feature_id of zero.
    let id_signed: i64 =
        read_int(row, 0)?.ok_or_else(|| SourceError::backend_msg("decode_row", "feature id column is NULL"))?;
    if id_signed < 0 {
        return Err(SourceError::backend_msg(
            "decode_row",
            format!("negative feature id rejected: {id_signed}"),
        ));
    }
    #[allow(clippy::cast_sign_loss)]
    let feature_id = id_signed as u64;

    let wkb: Vec<u8> = row
        .try_get::<_, Vec<u8>>(1)
        .map_err(|e| SourceError::backend("decode_geom", e))?;
    let geometry = Bytes::from(wkb);

    let mut attributes = Vec::with_capacity(binding.attributes.len());
    for (i, name) in binding.attribute_names().enumerate() {
        let col_idx = 2 + i;
        let v = decode_attr(row, col_idx)?;
        attributes.push((name.to_owned(), v));
    }

    let dim_tuple = decode_dim_tuple(row, binding, 2 + binding.attributes.len())?;

    // stateless source path has no snapshot to anchor row identity.
    Ok(RowBytes {
        feature_id,
        geometry,
        attributes,
        row_key: SourceRowKey::ZERO,
        dim_tuple,
    })
}

/// decode the trailing dim-bucket columns into a `DimensionTuple`. each
/// bucket variant projects a known sql type (`int8` for time, `float8` for
/// numeric, `text` for `None`); the decoder mirrors that. an empty
/// `dimensions` vec yields `DimensionTuple::empty()` and the row's
/// downstream layout is byte-identical to the pre-dimensions path.
pub(crate) fn decode_dim_tuple(
    row: &tokio_postgres::Row,
    binding: &SourceBinding,
    base_idx: usize,
) -> Result<DimensionTuple, SourceError> {
    if binding.dimensions.is_empty() {
        return Ok(DimensionTuple::empty());
    }
    let mut pairs: Vec<(_, _)> = Vec::with_capacity(binding.dimensions.len());
    for (i, dim) in binding.dimensions.iter().enumerate() {
        let idx = base_idx + i;
        let value = match &dim.bucket {
            BucketProjection::None => {
                let s = row
                    .try_get::<_, Option<String>>(idx)
                    .map_err(|e| SourceError::backend("decode_dim_text", e))?
                    .ok_or_else(|| {
                        SourceError::backend_msg("decode_dim_tuple", format!("dim {} column is NULL", dim.field))
                    })?;
                DimensionValue::Text(s)
            }
            BucketProjection::TimeBucketSecs(_) => {
                let ms = row
                    .try_get::<_, Option<i64>>(idx)
                    .map_err(|e| SourceError::backend("decode_dim_time", e))?
                    .ok_or_else(|| {
                        SourceError::backend_msg("decode_dim_tuple", format!("dim {} column is NULL", dim.field))
                    })?;
                DimensionValue::Instant(ms)
            }
            BucketProjection::NumericStep(_) => {
                let f = row
                    .try_get::<_, Option<f64>>(idx)
                    .map_err(|e| SourceError::backend("decode_dim_num", e))?
                    .ok_or_else(|| {
                        SourceError::backend_msg("decode_dim_tuple", format!("dim {} column is NULL", dim.field))
                    })?;
                DimensionValue::number(f)
                    .map_err(|e| SourceError::backend_msg("decode_dim_tuple", format!("{}: {e}", dim.field)))?
            }
        };
        pairs.push((dim.name.clone(), value));
    }
    DimensionTuple::from_pairs(pairs).map_err(|e| SourceError::backend_msg("decode_dim_tuple", format!("tuple: {e}")))
}

/// read a signed integer id column accepting INT2/INT4/INT8. returns Ok(None)
/// when the column is SQL NULL so the caller can decide whether NULL is valid;
/// for feature ids it is not.
fn read_int(row: &tokio_postgres::Row, idx: usize) -> Result<Option<i64>, SourceError> {
    let col_ty = row.columns()[idx].type_();
    let v = match *col_ty {
        Type::INT2 => row
            .try_get::<_, Option<i16>>(idx)
            .map_err(|e| SourceError::backend("decode_i2", e))?
            .map(i64::from),
        Type::INT4 => row
            .try_get::<_, Option<i32>>(idx)
            .map_err(|e| SourceError::backend("decode_i4", e))?
            .map(i64::from),
        Type::INT8 => row
            .try_get::<_, Option<i64>>(idx)
            .map_err(|e| SourceError::backend("decode_i8", e))?,
        ref other => {
            return Err(SourceError::backend_msg(
                "decode_row",
                format!("unsupported pg type for id column: {other}"),
            ));
        }
    };
    Ok(v)
}

fn decode_attr(row: &tokio_postgres::Row, idx: usize) -> Result<AttrValue, SourceError> {
    let col_ty = row.columns()[idx].type_();
    let v = match *col_ty {
        Type::BOOL => row
            .try_get::<_, Option<bool>>(idx)
            .map_err(map_decode_err("bool"))?
            .map_or(AttrValue::Null, AttrValue::Bool),
        Type::INT2 => row
            .try_get::<_, Option<i16>>(idx)
            .map_err(map_decode_err("int2"))?
            .map_or(AttrValue::Null, |x| AttrValue::Int(i64::from(x))),
        Type::INT4 => row
            .try_get::<_, Option<i32>>(idx)
            .map_err(map_decode_err("int4"))?
            .map_or(AttrValue::Null, |x| AttrValue::Int(i64::from(x))),
        Type::INT8 => row
            .try_get::<_, Option<i64>>(idx)
            .map_err(map_decode_err("int8"))?
            .map_or(AttrValue::Null, AttrValue::Int),
        Type::FLOAT4 => row
            .try_get::<_, Option<f32>>(idx)
            .map_err(map_decode_err("float4"))?
            .map_or(AttrValue::Null, |x| AttrValue::Float(f64::from(x))),
        Type::FLOAT8 => row
            .try_get::<_, Option<f64>>(idx)
            .map_err(map_decode_err("float8"))?
            .map_or(AttrValue::Null, AttrValue::Float),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR => row
            .try_get::<_, Option<String>>(idx)
            .map_err(map_decode_err("text"))?
            .map_or(AttrValue::Null, AttrValue::String),
        ref other => {
            return Err(SourceError::backend_msg(
                "decode_attr",
                format!("unsupported pg type: {other}"),
            ));
        }
    };
    Ok(v)
}

fn map_decode_err(label: &'static str) -> impl Fn(tokio_postgres::Error) -> SourceError {
    move |e| SourceError::backend(label, e)
}

/// Map an `information_schema.columns.udt_name` value to [`AttrTypeHint`].
/// `udt_name` is the underlying pg type name (e.g. `int4`, `varchar`,
/// `timestamptz`, `uuid`) - stable across pg versions and matches
/// `tokio_postgres::Type` names case-insensitively.
pub(crate) fn pg_udt_name_to_hint(udt: &str) -> AttrTypeHint {
    match udt.to_ascii_lowercase().as_str() {
        "bool" => AttrTypeHint::Bool,
        "int2" | "int4" | "int8" => AttrTypeHint::Int,
        "float4" | "float8" => AttrTypeHint::Float,
        "text" | "varchar" | "bpchar" => AttrTypeHint::String,
        "bytea" => AttrTypeHint::Bytes,
        "timestamp" | "timestamptz" => AttrTypeHint::Timestamp,
        "date" => AttrTypeHint::Date,
        "uuid" => AttrTypeHint::Uuid,
        _ => AttrTypeHint::Unknown,
    }
}

/// Build the AttrSchema vec for a binding from the column metadata of its
/// backing table. View-shaped (`sql:`) bindings whose `from` is a
/// parenthesised inline SELECT have no catalog entry - the caller is
/// expected to short-circuit to `AttrSchema::unknown`-filled defaults
/// rather than calling this.
pub(crate) async fn introspect_attribute_schemas(
    pool: &Pool,
    binding: &SourceBinding,
) -> Result<Vec<AttrSchema>, SourceError> {
    // inline SELECT bindings cannot be resolved against information_schema;
    // surface a safe permissive fallback so callers don't need a special-case.
    if binding.from.starts_with('(') {
        return Ok(binding.attribute_names().map(AttrSchema::unknown).collect());
    }
    let (schema, table) = split_schema_table(&binding.from);
    let attr_names: Vec<String> = binding.attribute_names().map(str::to_owned).collect();
    if attr_names.is_empty() {
        return Ok(Vec::new());
    }

    let client = pool
        .get()
        .await
        .map_err(|e| SourceError::backend("pool checkout for introspect", e))?;
    let rows = client
        .query(
            "SELECT column_name, udt_name, is_nullable \
               FROM information_schema.columns \
              WHERE table_schema = $1 \
                AND table_name = $2 \
                AND column_name = ANY($3::text[])",
            &[&schema, &table, &attr_names],
        )
        .await
        .map_err(|e| SourceError::backend("information_schema.columns", e))?;

    let mut meta: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::with_capacity(rows.len());
    for row in &rows {
        let name: String = row
            .try_get(0)
            .map_err(|e| SourceError::backend("introspect column_name", e))?;
        let udt: String = row
            .try_get(1)
            .map_err(|e| SourceError::backend("introspect udt_name", e))?;
        let is_nullable: String = row
            .try_get(2)
            .map_err(|e| SourceError::backend("introspect is_nullable", e))?;
        meta.insert(name, (udt, is_nullable));
    }

    // emit in binding's declared order so the AttrSchema vec lines up with
    // the existing projection. attributes the catalog cannot resolve (e.g.
    // generated columns suppressed from information_schema, computed exprs)
    // fall back to Unknown/nullable rather than failing the binding open.
    Ok(attr_names
        .iter()
        .map(|name| match meta.get(name) {
            Some((udt, is_nullable)) => AttrSchema {
                name: name.clone(),
                type_hint: pg_udt_name_to_hint(udt),
                nullable: !is_nullable.eq_ignore_ascii_case("NO"),
            },
            None => AttrSchema::unknown(name),
        })
        .collect())
}

/// Split a `schema.table` locator into `(schema, table)`, defaulting the
/// schema to `"public"` for bare-table forms. Kept private here to avoid
/// re-exporting the same split used in `quote.rs` - the catalog query takes
/// raw strings, not quoted identifiers.
fn split_schema_table(from: &str) -> (String, String) {
    match from.split_once('.') {
        Some((s, t)) => (s.to_string(), t.to_string()),
        None => ("public".to_string(), from.to_string()),
    }
}

// `SqlParam` -> `ToSql` so it can drive both `client.query` and unit tests.
impl ToSql for SqlParam {
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        match self {
            SqlParam::Bool(b) => match *ty {
                Type::BOOL => b.to_sql(ty, out),
                _ => Err(format!("cannot bind bool to {ty}").into()),
            },
            SqlParam::Int(i) => match *ty {
                // postgres binds parameters by exact wire type; an i64 sent
                // for an INT4 slot trips "incorrect binary data format". narrow
                // when we know the target is smaller. lossy conversions are
                // rejected up front rather than silently truncating.
                Type::INT2 => i16::try_from(*i)
                    .map_err(|_| -> Box<dyn std::error::Error + Sync + Send> {
                        format!("int {i} out of range for INT2").into()
                    })?
                    .to_sql(ty, out),
                Type::INT4 => i32::try_from(*i)
                    .map_err(|_| -> Box<dyn std::error::Error + Sync + Send> {
                        format!("int {i} out of range for INT4").into()
                    })?
                    .to_sql(ty, out),
                Type::INT8 => i.to_sql(ty, out),
                _ => Err(format!("cannot bind integer to {ty}").into()),
            },
            SqlParam::Float(f) => match *ty {
                Type::FLOAT4 => {
                    // mirror INT2/INT4 narrowing: refuse to silently truncate
                    // when the f64 cannot round-trip through f32.
                    let narrow = *f as f32;
                    if narrow as f64 != *f && !f.is_nan() {
                        return Err(format!("float {f} loses precision narrowing to FLOAT4").into());
                    }
                    narrow.to_sql(ty, out)
                }
                Type::FLOAT8 => f.to_sql(ty, out),
                _ => Err(format!("cannot bind float to {ty}").into()),
            },
            SqlParam::Text(s) => match *ty {
                Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME => s.to_sql(ty, out),
                _ => Err(format!("cannot bind text to {ty}").into()),
            },
        }
    }

    fn accepts(_ty: &Type) -> bool {
        // postgres validates per-call via to_sql_checked; accept-all here lets
        // the variant pick an appropriate target type at bind time.
        true
    }

    tokio_postgres::types::to_sql_checked!();
}

#[cfg(test)]
mod tests;
