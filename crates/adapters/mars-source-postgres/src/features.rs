//! `FeatureSource` implementation for `PgSource`.
//!
//! Translates `FeatureQuery` into a parameterised `SELECT ... FROM ... WHERE
//! ... ORDER BY ... LIMIT $L OFFSET $O` against the binding's underlying
//! table, decoding rows through the same `fetch::decode_row_pub` path the
//! compile pipeline uses. The adapter does NOT reproject geometries: rows are
//! surfaced in the binding's native CRS as WKB, and the protocol layer is
//! responsible for any output-CRS transform via `mars-proj`. The adapter
//! trusts `query.limit` - the protocol layer is responsible for clamping
//! against `WfsConfig.max_features` / `OgcFeaturesConfig.max_features`
//! before calling.
//!
//! `count_matched` returns `Ok(None)` in phase 1; the protocol layer simply
//! omits `numberMatched` when this is `None`. A future revision can run an
//! optional COUNT keyed to an explicit feature-config flag.

use async_trait::async_trait;
use futures_util::StreamExt;
use mars_expr::{Expr, GeometryLit, GeometryRef, Literal, SpatialOp};
use mars_features::{FeatureError, FeatureFilter, FeaturePage, FeatureQuery, FeatureSource, SortKey};
use mars_source::{FeatureId, RowBytes, SourceBinding, SourceError};
use mars_types::DimensionName;
use tokio_postgres::types::ToSql;

use crate::SqlParam;
use crate::fetch::{append_dim_select, decode_row_pub};
use crate::lower::lower_to_sql;
use crate::quote::{quote_ident, render_from_target};
use crate::{PgSource, source_to_feature_err};

#[async_trait]
impl FeatureSource for PgSource {
    async fn query_items<'a>(
        &'a self,
        binding: &'a SourceBinding,
        query: &'a FeatureQuery,
    ) -> Result<FeaturePage, FeatureError> {
        let pool = self.pool_for(binding).map_err(source_to_feature_err)?;
        let (sql, params) = build_items_query(binding, query).map_err(source_to_feature_err)?;

        let client = pool
            .get()
            .await
            .map_err(|e| FeatureError::backend("pool checkout", e))?;
        let row_stream = client
            .query_raw(&sql, params.iter())
            .await
            .map_err(|e| FeatureError::backend("query_raw items", e))?;
        futures_util::pin_mut!(row_stream);

        let mut rows = Vec::with_capacity(query.limit.min(1024) as usize);
        while let Some(item) = row_stream.next().await {
            let row = item.map_err(|e| FeatureError::backend("row stream", e))?;
            let decoded = decode_row_pub(&row, binding).map_err(source_to_feature_err)?;
            rows.push(decoded);
        }

        Ok(FeaturePage::new(rows, None, query.limit, query.offset))
    }

    async fn get_item<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
    ) -> Result<Option<RowBytes>, FeatureError> {
        let pool = self.pool_for(binding).map_err(source_to_feature_err)?;
        let sql = build_get_item_query(binding).map_err(source_to_feature_err)?;
        let client = pool
            .get()
            .await
            .map_err(|e| FeatureError::backend("pool checkout", e))?;

        // bind the right ToSql impl for the binding's id type so pg can use
        // the matching index without an implicit cast. mixing variants is a
        // protocol-layer bug; surface it rather than coercing.
        let bound: BoundId = match feature_id {
            FeatureId::I64(v) => BoundId::I64(*v),
            FeatureId::Uuid(u) => BoundId::Uuid(*u),
            FeatureId::String(s) => BoundId::String(s.clone()),
        };
        let params: Vec<&(dyn ToSql + Sync)> = vec![bound.as_to_sql()];
        let row_stream = client
            .query_raw(&sql, params)
            .await
            .map_err(|e| FeatureError::backend("query_raw get_item", e))?;
        futures_util::pin_mut!(row_stream);
        if let Some(item) = row_stream.next().await {
            let row = item.map_err(|e| FeatureError::backend("row stream", e))?;
            let decoded = decode_row_pub(&row, binding).map_err(source_to_feature_err)?;
            return Ok(Some(decoded));
        }
        Ok(None)
    }

    async fn count_matched<'a>(
        &'a self,
        _binding: &'a SourceBinding,
        _filter: &'a FeatureFilter,
    ) -> Result<Option<u64>, FeatureError> {
        // phase 1: callers tolerate a missing `numberMatched`. an optional
        // COUNT keyed to an explicit feature-config flag is a future
        // revision (separate roundtrip vs single query trade-off).
        Ok(None)
    }
}

/// Build the items SELECT. Column order mirrors the compile-time fetch
/// layout (`id, ST_AsBinary(geom), attrs..., dim_buckets...`) so the same
/// `decode_row_pub` decoder works unchanged.
fn build_items_query(binding: &SourceBinding, query: &FeatureQuery) -> Result<(String, Vec<SqlParam>), SourceError> {
    let from_q = render_from_target(&binding.from)?;
    let id_q = quote_ident(&binding.id_field)?;
    let geom_q = quote_ident(&binding.geometry_field)?;

    let projection = resolve_attr_projection(binding, &query.attributes)?;

    let mut select = format!("{id_q}, ST_AsBinary({geom_q}) AS geom");
    for a in &projection {
        let q = quote_ident(a)?;
        select.push_str(", ");
        select.push_str(&q);
    }
    append_dim_select(&mut select, &binding.dimensions)?;

    let mut sql = format!("SELECT {select} FROM {from_q} WHERE {geom_q} IS NOT NULL");
    let mut params: Vec<SqlParam> = Vec::new();

    let where_clauses = compose_where(binding, &query.filter, &mut params)?;
    for clause in where_clauses {
        sql.push_str(" AND (");
        sql.push_str(&clause);
        sql.push(')');
    }

    if !query.sort.is_empty() {
        let order = build_order_by(binding, &query.sort)?;
        sql.push_str(" ORDER BY ");
        sql.push_str(&order);
    }

    // limit / offset are server-side ints rendered inline (typed bigint cast
    // would require re-numbering placeholders past every where param). they
    // come from a `u32` field so there is no injection vector.
    sql.push_str(&format!(" LIMIT {} OFFSET {}", query.limit, query.offset));

    Ok((sql, params))
}

fn build_get_item_query(binding: &SourceBinding) -> Result<String, SourceError> {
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
    Ok(format!(
        "SELECT {select} FROM {from_q} WHERE {id_q} = $1 AND {geom_q} IS NOT NULL"
    ))
}

/// Project the binding's attribute set against the requested subset.
/// Unknown attributes resolve to `UnknownIdent` so a request can never
/// inject identifiers outside the binding's allowlist.
fn resolve_attr_projection(
    binding: &SourceBinding,
    projection: &mars_features::AttrProjection,
) -> Result<Vec<String>, SourceError> {
    match projection {
        mars_features::AttrProjection::All => Ok(binding.attribute_names().map(str::to_owned).collect()),
        mars_features::AttrProjection::Subset(names) => {
            let mut out = Vec::with_capacity(names.len());
            for n in names {
                if !binding.has_attribute(n) {
                    return Err(SourceError::UnknownIdent { name: n.clone() });
                }
                out.push(n.clone());
            }
            Ok(out)
        }
    }
}

/// Compose the filter components into a vector of WHERE fragments (joined
/// with AND by the caller). Each fragment is fully parameterised; `params`
/// is extended in placeholder order.
fn compose_where(
    binding: &SourceBinding,
    filter: &FeatureFilter,
    params: &mut Vec<SqlParam>,
) -> Result<Vec<String>, SourceError> {
    let mut clauses: Vec<String> = Vec::new();

    // binding-level gating predicate first, mirroring the compile path.
    if let Some(expr) = binding.filter.as_ref() {
        let start = params.len() + 1;
        let (frag, fparams) = lower_to_sql(expr, binding, start)?;
        params.extend(fparams);
        clauses.push(frag);
    }

    if let Some(bbox) = filter.bbox.as_ref() {
        let bbox_expr = Expr::SpatialPred {
            op: SpatialOp::Intersects,
            lhs: GeometryRef::AttrGeom,
            rhs: GeometryLit::Bbox {
                coords: bbox.coords,
                crs: bbox.crs.as_str().to_string(),
            },
        };
        let start = params.len() + 1;
        let (frag, fparams) = lower_to_sql(&bbox_expr, binding, start)?;
        params.extend(fparams);
        clauses.push(frag);
    }

    if let Some(dt) = filter.datetime.as_ref() {
        let col = temporal_column(binding)?;
        let expr = datetime_to_expr(col, dt);
        let start = params.len() + 1;
        let (frag, fparams) = lower_to_sql(&expr, binding, start)?;
        params.extend(fparams);
        clauses.push(frag);
    }

    if let Some(cql2) = filter.cql2.as_ref() {
        let start = params.len() + 1;
        let (frag, fparams) = lower_to_sql(cql2, binding, start)?;
        params.extend(fparams);
        clauses.push(frag);
    }

    for (name, lit) in &filter.eq_props {
        if !is_allowlisted(binding, name) {
            return Err(SourceError::UnknownIdent { name: name.clone() });
        }
        let q = quote_ident(name)?;
        clauses.push(format!("{q} = {}", lower_literal_param(lit, params)));
    }

    Ok(clauses)
}

fn is_allowlisted(binding: &SourceBinding, name: &str) -> bool {
    binding.id_field == name || binding.has_attribute(name)
}

/// Cast each literal to the matching pg type explicitly so the planner does
/// not need to infer from the operand, mirroring `lower::lower_literal`.
fn lower_literal_param(l: &Literal, params: &mut Vec<SqlParam>) -> String {
    match l {
        Literal::Null => "NULL".to_string(),
        Literal::Bool(b) => {
            params.push(SqlParam::Bool(*b));
            format!("${}::boolean", params.len())
        }
        Literal::Int(i) => {
            params.push(SqlParam::Int(*i));
            format!("${}::bigint", params.len())
        }
        Literal::Float(f) => {
            params.push(SqlParam::Float(*f));
            format!("${}::double precision", params.len())
        }
        Literal::String(s) => {
            params.push(SqlParam::Text(s.clone()));
            format!("${}::text", params.len())
        }
    }
}

/// Find the binding's temporal column: the first dimension whose canonical
/// name is `Time`. Bindings with no temporal dimension reject the request
/// (Cf. `FeatureFilter::datetime` contract).
fn temporal_column(binding: &SourceBinding) -> Result<String, SourceError> {
    binding
        .dimensions
        .iter()
        .find(|d| matches!(d.name, DimensionName::Time))
        .map(|d| d.field.clone())
        .ok_or_else(|| SourceError::InvalidBinding("datetime filter on binding without a Time dimension".into()))
}

fn datetime_to_expr(col: String, dt: &mars_features::TemporalFilter) -> Expr {
    use mars_expr::{TemporalLit, TemporalOp, TemporalRef};
    let lhs = TemporalRef::AttrTime(col);
    let (op, rhs) = match dt {
        mars_features::TemporalFilter::Instant(s) => (TemporalOp::TEquals, TemporalLit::Instant(s.clone())),
        mars_features::TemporalFilter::Interval { start, end } => (
            TemporalOp::TDuring,
            TemporalLit::Interval {
                start: start.clone(),
                end: end.clone(),
            },
        ),
    };
    Expr::TemporalPred { op, lhs, rhs }
}

fn build_order_by(binding: &SourceBinding, sort: &[SortKey]) -> Result<String, SourceError> {
    let mut frags = Vec::with_capacity(sort.len());
    for s in sort {
        if !is_allowlisted(binding, &s.property) {
            return Err(SourceError::UnknownIdent {
                name: s.property.clone(),
            });
        }
        let q = quote_ident(&s.property)?;
        if s.descending {
            frags.push(format!("{q} DESC"));
        } else {
            frags.push(format!("{q} ASC"));
        }
    }
    Ok(frags.join(", "))
}

/// owned id parameter rendered as a single ToSql binding. owns its data so
/// the &dyn ToSql ref handed to query_raw outlives the await point.
enum BoundId {
    I64(i64),
    Uuid(uuid::Uuid),
    String(String),
}

impl BoundId {
    fn as_to_sql(&self) -> &(dyn ToSql + Sync) {
        match self {
            Self::I64(v) => v,
            Self::Uuid(v) => v,
            Self::String(v) => v,
        }
    }
}

#[cfg(test)]
mod tests;
