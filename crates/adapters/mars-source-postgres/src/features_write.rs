//! `FeatureWriteSource` implementation for `PgSource` (OGC API - Features
//! Part 4 transactions).
//!
//! Lowers create / replace / update / delete into parameterised
//! `INSERT` / `UPDATE` / `DELETE` against the binding's table. Geometry
//! arrives as a GeoJSON geometry object (RFC 7946) and is turned into PostGIS
//! geometry with `ST_SetSRID(ST_GeomFromGeoJSON($n), <native srid>)` - the
//! adapter is the only layer that knows both the wire form and the SQL, so the
//! port stays geometry-format-agnostic.
//!
//! # Freshness
//!
//! These writes mutate the **source** table. They are durable on `Ok`, but a
//! runtime replica keeps serving the previously-compiled artifact until the
//! next compiler pass materialises the change. The port docs
//! ([`mars_features::FeatureWriteSource`]) carry the authoritative contract;
//! this adapter does nothing to shortcut it.
//!
//! Only `postgis_table` bindings are writable. Inline-`SELECT` bindings render
//! a `(SELECT …)` FROM target that is not a valid INSERT/UPDATE/DELETE target,
//! so they are rejected up front with `InvalidBinding` rather than producing a
//! malformed statement.

use async_trait::async_trait;
use deadpool_postgres::Pool;
use mars_features::{FeatureError, FeatureWrite, FeatureWriteSource};
use mars_source::{AttrValue, FeatureId, SourceBinding, SourceError};
use tokio_postgres::types::ToSql;

use crate::SqlParam;
use crate::lower::parse_epsg_srid;
use crate::quote::{quote_ident, render_from_target};
use crate::{PgSource, source_to_feature_err};

#[async_trait]
impl FeatureWriteSource for PgSource {
    async fn create_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        write: &'a FeatureWrite,
    ) -> Result<FeatureId, FeatureError> {
        let pool = self.pool_for(binding).map_err(source_to_feature_err)?;
        let (sql, params) = build_insert(binding, write).map_err(source_to_feature_err)?;
        let client = pool
            .get()
            .await
            .map_err(|e| FeatureError::backend("pool checkout", e))?;
        let bound: Vec<&(dyn ToSql + Sync)> = params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let row = client
            .query_one(&sql, &bound)
            .await
            .map_err(|e| FeatureError::backend("insert feature", e))?;
        decode_returned_id(&row, binding)
    }

    async fn replace_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
        write: &'a FeatureWrite,
    ) -> Result<bool, FeatureError> {
        // PUT is a full replacement: geometry is mandatory and absent columns
        // reset to NULL.
        if write.geometry.is_none() {
            return Err(FeatureError::InvalidBinding("replace (PUT) requires a geometry".into()));
        }
        let pool = self.pool_for(binding).map_err(source_to_feature_err)?;
        let (sql, params) =
            build_update(binding, write, feature_id, UpdateMode::Replace).map_err(source_to_feature_err)?;
        self.execute_affecting(&pool, &sql, &params, "replace feature").await
    }

    async fn update_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
        write: &'a FeatureWrite,
    ) -> Result<bool, FeatureError> {
        // PATCH touches only the supplied geometry/columns; an empty body is a
        // no-op the edge should have rejected, but guard anyway so we never
        // emit `UPDATE t SET  WHERE …`.
        if write.geometry.is_none() && write.properties.is_empty() {
            return Err(FeatureError::InvalidBinding(
                "update (PATCH) body has no geometry or properties".into(),
            ));
        }
        let pool = self.pool_for(binding).map_err(source_to_feature_err)?;
        let (sql, params) =
            build_update(binding, write, feature_id, UpdateMode::Patch).map_err(source_to_feature_err)?;
        self.execute_affecting(&pool, &sql, &params, "update feature").await
    }

    async fn delete_feature<'a>(
        &'a self,
        binding: &'a SourceBinding,
        feature_id: &'a FeatureId,
    ) -> Result<bool, FeatureError> {
        let pool = self.pool_for(binding).map_err(source_to_feature_err)?;
        let (sql, params) = build_delete(binding, feature_id).map_err(source_to_feature_err)?;
        self.execute_affecting(&pool, &sql, &params, "delete feature").await
    }
}

impl PgSource {
    /// Run a single-statement write and report whether it touched a row.
    async fn execute_affecting(
        &self,
        pool: &Pool,
        sql: &str,
        params: &[SqlParam],
        what: &'static str,
    ) -> Result<bool, FeatureError> {
        let client = pool
            .get()
            .await
            .map_err(|e| FeatureError::backend("pool checkout", e))?;
        let bound: Vec<&(dyn ToSql + Sync)> = params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let affected = client
            .execute(sql, &bound)
            .await
            .map_err(|e| FeatureError::backend(what, e))?;
        Ok(affected > 0)
    }
}

#[derive(Clone, Copy)]
enum UpdateMode {
    /// PUT: overwrite every projected column (absent -> NULL).
    Replace,
    /// PATCH: touch only supplied geometry/columns.
    Patch,
}

fn build_insert(binding: &SourceBinding, write: &FeatureWrite) -> Result<(String, Vec<SqlParam>), SourceError> {
    let table = writable_target(binding)?;
    let geom = write
        .geometry
        .as_ref()
        .ok_or_else(|| SourceError::InvalidBinding("create (POST) requires a geometry".into()))?;
    let srid = parse_epsg_srid(binding.crs.as_str())?;
    let id_q = quote_ident(&binding.id_field)?;
    let geom_q = quote_ident(&binding.geometry_field)?;

    let mut params: Vec<SqlParam> = Vec::with_capacity(write.properties.len() + 1);
    let mut cols: Vec<String> = vec![geom_q.clone()];
    let mut vals: Vec<String> = vec![geom_value_sql(geom, srid, &mut params)];

    for (name, value) in &write.properties {
        let col_q = check_writable_ident(binding, name)?;
        cols.push(col_q);
        vals.push(attr_value_sql(value, &mut params));
    }

    let sql = format!(
        "INSERT INTO {table} ({}) VALUES ({}) RETURNING {id_q}",
        cols.join(", "),
        vals.join(", ")
    );
    Ok((sql, params))
}

fn build_update(
    binding: &SourceBinding,
    write: &FeatureWrite,
    feature_id: &FeatureId,
    mode: UpdateMode,
) -> Result<(String, Vec<SqlParam>), SourceError> {
    let table = writable_target(binding)?;
    let srid = parse_epsg_srid(binding.crs.as_str())?;
    let id_q = quote_ident(&binding.id_field)?;
    let geom_q = quote_ident(&binding.geometry_field)?;

    let mut params: Vec<SqlParam> = Vec::new();
    let mut assigns: Vec<String> = Vec::new();

    match &write.geometry {
        Some(geom) => assigns.push(format!("{geom_q} = {}", geom_value_sql(geom, srid, &mut params))),
        // PUT (Replace) reaches here only after the caller guaranteed Some.
        None => {}
    }

    // Replace overwrites every projected column (NULL when omitted); Patch
    // touches only the columns the body carries.
    match mode {
        UpdateMode::Replace => {
            for attr in binding.attribute_names() {
                let value = write
                    .properties
                    .iter()
                    .find(|(n, _)| n == attr)
                    .map(|(_, v)| v.clone())
                    .unwrap_or(AttrValue::Null);
                let col_q = quote_ident(attr)?;
                assigns.push(format!("{col_q} = {}", attr_value_sql(&value, &mut params)));
            }
        }
        UpdateMode::Patch => {
            for (name, value) in &write.properties {
                let col_q = check_writable_ident(binding, name)?;
                assigns.push(format!("{col_q} = {}", attr_value_sql(value, &mut params)));
            }
        }
    }

    let id_pred = id_predicate(&id_q, feature_id, &mut params);
    let sql = format!("UPDATE {table} SET {} WHERE {id_pred}", assigns.join(", "));
    Ok((sql, params))
}

fn build_delete(binding: &SourceBinding, feature_id: &FeatureId) -> Result<(String, Vec<SqlParam>), SourceError> {
    let table = writable_target(binding)?;
    let id_q = quote_ident(&binding.id_field)?;
    let mut params: Vec<SqlParam> = Vec::new();
    let id_pred = id_predicate(&id_q, feature_id, &mut params);
    Ok((format!("DELETE FROM {table} WHERE {id_pred}"), params))
}

/// Render the FROM/INTO target for a writable binding. Only `postgis_table`
/// bindings produce a real table reference; inline-SELECT bindings render a
/// `(SELECT …)` subquery, which is not a mutation target, so reject them.
fn writable_target(binding: &SourceBinding) -> Result<String, SourceError> {
    if binding.from.trim_start().starts_with('(') {
        return Err(SourceError::InvalidBinding(
            "collection is backed by an inline SELECT; not writable".into(),
        ));
    }
    render_from_target(&binding.from)
}

/// Quote a property identifier after asserting it is in the binding allowlist
/// (`attributes ∪ {id_field}`), mirroring the read path so a write can never
/// name a column outside the projection.
fn check_writable_ident(binding: &SourceBinding, name: &str) -> Result<String, SourceError> {
    if binding.id_field != name && !binding.has_attribute(name) {
        return Err(SourceError::UnknownIdent { name: name.to_owned() });
    }
    quote_ident(name)
}

// GeoJSON coordinates are WGS84 lon/lat (RFC 7946); ST_GeomFromGeoJSON yields
// SRID 4326 geometry.
const GEOJSON_SRID: i32 = 4326;

/// Turn the request GeoJSON geometry into a native-SRID PostGIS geometry. The
/// text is bound as a parameter so the body never splices into SQL. PostGIS's
/// `ST_GeomFromGeoJSON` always yields SRID 4326 (GeoJSON is WGS84 lon/lat), so
/// we `ST_Transform` to the binding's native SRID when it differs.
fn geom_value_sql(geojson: &str, native_srid: i32, params: &mut Vec<SqlParam>) -> String {
    params.push(SqlParam::Text(geojson.to_owned()));
    let raw = format!(
        "ST_SetSRID(ST_GeomFromGeoJSON(${}::text), {GEOJSON_SRID})",
        params.len()
    );
    if native_srid == GEOJSON_SRID {
        raw
    } else {
        format!("ST_Transform({raw}, {native_srid})")
    }
}

/// Cast each literal to the matching pg type explicitly so the planner does
/// not infer from the operand. Mirrors `features::lower_literal_param`. NULL is
/// rendered inline (no placeholder) because `SqlParam` carries no null variant.
fn attr_value_sql(value: &AttrValue, params: &mut Vec<SqlParam>) -> String {
    match value {
        AttrValue::Null => "NULL".to_owned(),
        AttrValue::Bool(b) => {
            params.push(SqlParam::Bool(*b));
            format!("${}::boolean", params.len())
        }
        AttrValue::Int(i) => {
            params.push(SqlParam::Int(*i));
            format!("${}::bigint", params.len())
        }
        AttrValue::Float(f) => {
            params.push(SqlParam::Float(*f));
            format!("${}::double precision", params.len())
        }
        AttrValue::String(s) => {
            params.push(SqlParam::Text(s.clone()));
            format!("${}::text", params.len())
        }
    }
}

/// `<id_col> = $n` with the id bound through the variant-appropriate cast so
/// the planner can use the matching index. UUID and i64 ids reuse `SqlParam`'s
/// text/int variants with an explicit cast.
fn id_predicate(id_q: &str, feature_id: &FeatureId, params: &mut Vec<SqlParam>) -> String {
    match feature_id {
        FeatureId::I64(v) => {
            params.push(SqlParam::Int(*v));
            format!("{id_q} = ${}::bigint", params.len())
        }
        FeatureId::Uuid(u) => {
            params.push(SqlParam::Text(u.to_string()));
            format!("{id_q} = ${}::uuid", params.len())
        }
        FeatureId::String(s) => {
            params.push(SqlParam::Text(s.clone()));
            format!("{id_q} = ${}::text", params.len())
        }
    }
}

/// Decode the `RETURNING <id>` value into a `FeatureId` matching the binding's
/// advertised id kind.
fn decode_returned_id(row: &tokio_postgres::Row, binding: &SourceBinding) -> Result<FeatureId, FeatureError> {
    use mars_types::FeatureIdKind;
    match binding.feature_id_kind {
        FeatureIdKind::I64 => row
            .try_get::<_, i64>(0)
            .map(FeatureId::I64)
            .map_err(|e| FeatureError::backend("decode returned id", e)),
        FeatureIdKind::Uuid => row
            .try_get::<_, uuid::Uuid>(0)
            .map(FeatureId::Uuid)
            .map_err(|e| FeatureError::backend("decode returned id", e)),
        FeatureIdKind::String => row
            .try_get::<_, String>(0)
            .map(FeatureId::String)
            .map_err(|e| FeatureError::backend("decode returned id", e)),
    }
}

#[cfg(test)]
mod tests;
