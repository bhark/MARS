use mars_source::{BucketProjection, DimensionSpec, FeatureIdKind, SourceBinding, SourceError};
use mars_types::Bbox;
use tokio_postgres::types::{ToSql, Type};

use crate::SqlParam;
use crate::lower::{lower_to_sql, parse_epsg_srid};
use crate::quote::{quote_ident, render_from_target};

pub(super) fn build_feature_ids_only_query(binding: &SourceBinding) -> Result<(String, Vec<SqlParam>), SourceError> {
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
/// geom IS NOT NULL [AND ST_Intersects(geom, ST_MakeEnvelope(...))] [AND
/// <binding filter>]` -- no ORDER BY. Used by snapshot bootstrap. NULL
/// geoms are filtered server-side: ST_AsBinary(NULL) decodes as a NULL
/// bytea which the non-Option `Vec<u8>` decoder cannot represent, and a row
/// with no geometry has nothing to render anyway.
///
/// When `bbox` is `Some`, it is interpreted as being in the binding's
/// source CRS (the port contract) and ANDed onto the WHERE as a fast-path
/// `ST_Intersects` against an envelope at the column SRID -- no
/// reprojection needed at predicate time so postgis can use the GiST
/// index directly.
pub(crate) fn build_full_table_query(
    binding: &SourceBinding,
    bbox: Option<&Bbox>,
) -> Result<(String, Vec<SqlParam>), SourceError> {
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
    if let Some(bb) = bbox {
        let srid = parse_epsg_srid(binding.crs.as_str())?;
        params.push(SqlParam::Float(bb.min_x));
        params.push(SqlParam::Float(bb.min_y));
        params.push(SqlParam::Float(bb.max_x));
        params.push(SqlParam::Float(bb.max_y));
        sql.push_str(&format!(
            " AND ST_Intersects({geom_q}, ST_MakeEnvelope($1, $2, $3, $4, {srid}))"
        ));
    }
    append_binding_filter(&mut sql, &mut params, binding, 0)?;
    Ok((sql, params))
}

pub(super) fn build_feature_ids_query(binding: &SourceBinding) -> Result<(String, Vec<SqlParam>), SourceError> {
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
    // would crash the non-Option Vec<u8> decoder. id-array element type matches
    // the binding's feature_id_kind so pg can index-probe instead of falling
    // back to a sequential scan with implicit casts.
    let array_cast = id_array_cast(binding.feature_id_kind);
    let mut sql =
        format!("SELECT {select} FROM {from_q} WHERE {id_q} = ANY($1::{array_cast}) AND {geom_q} IS NOT NULL");
    // id-array sits at $1, so the binding filter's placeholders start at $2.
    let mut params: Vec<SqlParam> = Vec::new();
    append_binding_filter(&mut sql, &mut params, binding, 1)?;
    Ok((sql, params))
}

/// SQL array type matching the binding's id discriminator. used as the
/// `ANY($1::T[])` operand type in `build_feature_ids_query`.
pub(crate) fn id_array_cast(kind: FeatureIdKind) -> &'static str {
    match kind {
        FeatureIdKind::I64 => "bigint[]",
        FeatureIdKind::Uuid => "uuid[]",
        FeatureIdKind::String => "text[]",
    }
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

/// Split a `schema.table` locator into `(schema, table)`, defaulting the
/// schema to `"public"` for bare-table forms. Kept private here to avoid
/// re-exporting the same split used in `quote.rs` - the catalog query takes
/// raw strings, not quoted identifiers.
pub(super) fn split_schema_table(from: &str) -> (String, String) {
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
