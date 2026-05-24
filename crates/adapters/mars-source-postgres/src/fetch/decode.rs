use bytes::Bytes;
use deadpool_postgres::Pool;
use mars_source::{
    AttrSchema, AttrTypeHint, AttrValue, BucketProjection, DimensionTuple, DimensionValue, FeatureId, FeatureIdKind,
    RowBytes, SourceBinding, SourceError, SourceRowKey,
};
use tokio_postgres::types::Type;

use super::sql_build::split_schema_table;

/// pub-crate alias so the compile-session module can reuse the row decoder
/// without re-deriving it.
pub(crate) fn decode_row_pub(row: &tokio_postgres::Row, binding: &SourceBinding) -> Result<RowBytes, SourceError> {
    decode_row(row, binding)
}

pub(super) fn decode_row(row: &tokio_postgres::Row, binding: &SourceBinding) -> Result<RowBytes, SourceError> {
    // col 0 = id, col 1 = wkb geom, col 2.. = attrs in binding order, then
    // one column per dimension projection (in declared order). NULL ids
    // would silently coerce to 0 in some pg type paths; reject them up front
    // so a row with no id can never collide with a real feature_id of zero.
    let feature_id =
        read_feature_id(row, 0)?.ok_or_else(|| SourceError::backend_msg("decode_row", "feature id column is NULL"))?;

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

/// read a feature id column. branches on the column's pg type so int /
/// uuid / text variants land as the matching [`FeatureId`]. returns
/// `Ok(None)` when the column is SQL NULL; callers that consider NULL
/// invalid (every snapshot / change-feed path) lift that into an error.
pub(crate) fn read_feature_id(row: &tokio_postgres::Row, idx: usize) -> Result<Option<FeatureId>, SourceError> {
    let col_ty = row.columns()[idx].type_();
    let v = match *col_ty {
        Type::INT2 => row
            .try_get::<_, Option<i16>>(idx)
            .map_err(|e| SourceError::backend("decode_i2", e))?
            .map(|x| FeatureId::I64(i64::from(x))),
        Type::INT4 => row
            .try_get::<_, Option<i32>>(idx)
            .map_err(|e| SourceError::backend("decode_i4", e))?
            .map(|x| FeatureId::I64(i64::from(x))),
        Type::INT8 => row
            .try_get::<_, Option<i64>>(idx)
            .map_err(|e| SourceError::backend("decode_i8", e))?
            .map(FeatureId::I64),
        Type::UUID => row
            .try_get::<_, Option<uuid::Uuid>>(idx)
            .map_err(|e| SourceError::backend("decode_uuid", e))?
            .map(FeatureId::Uuid),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR => row
            .try_get::<_, Option<String>>(idx)
            .map_err(|e| SourceError::backend("decode_text_id", e))?
            .map(FeatureId::String),
        ref other => {
            return Err(SourceError::backend_msg(
                "decode_row",
                format!("unsupported pg type for id column: {other}"),
            ));
        }
    };
    Ok(v)
}

/// Map a pg `Type` (as carried on prepared-statement column metadata) to
/// the matching [`FeatureIdKind`]. Used at compile-session-open to set
/// `SourceBinding.feature_id_kind` without needing a row first.
pub(crate) fn pg_type_to_feature_id_kind(ty: &Type) -> Option<FeatureIdKind> {
    match *ty {
        Type::INT2 | Type::INT4 | Type::INT8 => Some(FeatureIdKind::I64),
        Type::UUID => Some(FeatureIdKind::Uuid),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR => Some(FeatureIdKind::String),
        _ => None,
    }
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

/// Resolve the binding's id-column type and map it to a
/// [`FeatureIdKind`]. View-shaped (`sql:`) bindings whose `from` is a
/// parenthesised inline SELECT have no catalog entry; we fall back to
/// preparing the binding's select to read the column type off the
/// prepared statement's column metadata. Anything unmappable surfaces
/// as `InvalidBinding` so the operator hears about it before a row ever
/// lands.
pub(crate) async fn introspect_feature_id_kind(
    pool: &Pool,
    binding: &SourceBinding,
) -> Result<FeatureIdKind, SourceError> {
    let client = pool
        .get()
        .await
        .map_err(|e| SourceError::backend("pool checkout for id kind introspect", e))?;

    if binding.from.starts_with('(') {
        // inline SELECT: prepare a 1-row probe to discover the id column type.
        // the binding's filter is irrelevant for type discovery; a LIMIT 0
        // never returns rows and still lets pg report the column type.
        let id_q = crate::quote::quote_ident(&binding.id_field)?;
        let stmt = format!("SELECT {id_q} FROM {} LIMIT 0", binding.from);
        let prepared = client
            .prepare(&stmt)
            .await
            .map_err(|e| SourceError::backend("prepare id-type probe", e))?;
        let ty = prepared.columns()[0].type_();
        return pg_type_to_feature_id_kind(ty).ok_or_else(|| {
            SourceError::InvalidBinding(format!(
                "unsupported id column pg type {ty} for binding {}",
                binding.collection
            ))
        });
    }

    let (schema, table) = split_schema_table(&binding.from);
    let rows = client
        .query(
            "SELECT udt_name \
               FROM information_schema.columns \
              WHERE table_schema = $1 \
                AND table_name = $2 \
                AND column_name = $3",
            &[&schema, &table, &binding.id_field],
        )
        .await
        .map_err(|e| SourceError::backend("information_schema.columns id", e))?;
    let row = rows.first().ok_or_else(|| {
        SourceError::InvalidBinding(format!(
            "id column {:?} not found on {}.{}",
            binding.id_field, schema, table
        ))
    })?;
    let udt: String = row
        .try_get(0)
        .map_err(|e| SourceError::backend("introspect id udt_name", e))?;
    udt_name_to_feature_id_kind(&udt).ok_or_else(|| {
        SourceError::InvalidBinding(format!(
            "unsupported id column udt {udt:?} for binding {}",
            binding.collection
        ))
    })
}

/// Mirror of [`pg_type_to_feature_id_kind`] for the stringly-typed
/// `information_schema.columns.udt_name` values. Names are stable across
/// pg versions and match `tokio_postgres::Type` names case-insensitively.
fn udt_name_to_feature_id_kind(udt: &str) -> Option<FeatureIdKind> {
    match udt.to_ascii_lowercase().as_str() {
        "int2" | "int4" | "int8" => Some(FeatureIdKind::I64),
        "uuid" => Some(FeatureIdKind::Uuid),
        "text" | "varchar" | "bpchar" => Some(FeatureIdKind::String),
        _ => None,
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
