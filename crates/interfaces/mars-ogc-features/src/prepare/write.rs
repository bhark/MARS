//! OGC API - Features Part 4 write resolver + GeoJSON body decoder.
//!
//! Pure: no DB call. [`resolve_write`] validates that the collection exists,
//! is vector-backed, and permits the requested write op (default deny);
//! [`decode_feature_write`] turns a GeoJSON `Feature` request body into the
//! port-level [`FeatureWrite`]. The HTTP edge wires the result straight into
//! [`mars_features::FeatureWriteSource`].
//!
//! Geometry is carried verbatim as GeoJSON-geometry text - the adapter is the
//! only layer that turns it into backend geometry, so this crate never touches
//! WKB or a CRS transform on the write path. GeoJSON coordinates are WGS84
//! lon/lat (RFC 7946); the adapter reprojects to the binding's native CRS.

use mars_config::{Config, Layer, ServiceOp};
use mars_features::{AttrValue, FeatureWrite};
use mars_types::{FeatureId, LayerId};
use serde_json::Value;

use crate::OgcFeaturesError;

/// The four Part 4 write operations, each mapping to a gating [`ServiceOp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOp {
    /// POST .../items
    Create,
    /// PUT .../items/{id}
    Replace,
    /// PATCH .../items/{id}
    Update,
    /// DELETE .../items/{id}
    Delete,
}

impl WriteOp {
    fn service_op(self) -> ServiceOp {
        match self {
            Self::Create => ServiceOp::OgcFeaturesCreateItem,
            Self::Replace => ServiceOp::OgcFeaturesReplaceItem,
            Self::Update => ServiceOp::OgcFeaturesUpdateItem,
            Self::Delete => ServiceOp::OgcFeaturesDeleteItem,
        }
    }
}

/// Resolved write request: the target layer, ready for the edge to look up the
/// port binding and dispatch the matching `FeatureWriteSource` method.
#[derive(Debug, Clone)]
pub struct ResolvedWrite {
    /// Target layer / collection.
    pub layer: LayerId,
}

/// Validate a write request against the live config. Existence-leak-safe:
/// a denied write op surfaces `OperationNotPermitted`, which the edge collapses
/// to the same 404 a genuinely absent collection produces. Raster-only and
/// vector-file collections reject here (raster-only directly; vector-file is
/// caught at binding construction since it is not a postgis target).
pub fn resolve_write(collection: &str, op: WriteOp, cfg: &Config) -> Result<ResolvedWrite, OgcFeaturesError> {
    let layer = lookup_vector_layer(cfg, collection)?;
    let service_op = op.service_op();
    if !layer.permits_op(service_op) {
        return Err(OgcFeaturesError::OperationNotPermitted {
            layer: layer.name.clone(),
            op: service_op,
        });
    }
    Ok(ResolvedWrite {
        layer: layer.name.clone(),
    })
}

/// `true` when any layer in the config permits at least one Part 4 write op.
/// Drives conditional advertisement of the transactions conformance classes.
#[must_use]
pub fn any_collection_writable(cfg: &Config) -> bool {
    cfg.layers.iter().any(Layer::permits_any_features_write)
}

/// Decode a GeoJSON `Feature` request body into a [`FeatureWrite`] plus the
/// optional body-supplied `id`. Property keys are validated against
/// `allowed_props` (the binding allowlist) so the edge rejects unknown columns
/// with a 4xx before touching the adapter. `require_geometry` is set for
/// create/replace (POST/PUT), where a `null` geometry is invalid.
pub fn decode_feature_write(
    body: &[u8],
    allowed_props: &[String],
    require_geometry: bool,
) -> Result<(FeatureWrite, Option<FeatureId>), OgcFeaturesError> {
    let root: Value = serde_json::from_slice(body).map_err(|e| OgcFeaturesError::InvalidParam {
        name: "body",
        reason: format!("request body is not valid JSON: {e}"),
    })?;
    let obj = root.as_object().ok_or_else(|| OgcFeaturesError::InvalidParam {
        name: "body",
        reason: "request body must be a GeoJSON Feature object".into(),
    })?;

    match obj.get("type").and_then(Value::as_str) {
        Some("Feature") => {}
        other => {
            return Err(OgcFeaturesError::InvalidParam {
                name: "body",
                reason: format!("expected GeoJSON `Feature`, got {other:?}"),
            });
        }
    }

    let geometry = match obj.get("geometry") {
        None | Some(Value::Null) => {
            if require_geometry {
                return Err(OgcFeaturesError::InvalidParam {
                    name: "geometry",
                    reason: "a non-null GeoJSON geometry is required".into(),
                });
            }
            None
        }
        Some(g) => {
            // re-serialise the geometry sub-object so the adapter receives a
            // standalone GeoJSON geometry for ST_GeomFromGeoJSON.
            Some(serde_json::to_string(g).map_err(|e| OgcFeaturesError::InvalidParam {
                name: "geometry",
                reason: format!("geometry is not serialisable: {e}"),
            })?)
        }
    };

    let properties = match obj.get("properties") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) => decode_properties(map, allowed_props)?,
        Some(_) => {
            return Err(OgcFeaturesError::InvalidParam {
                name: "properties",
                reason: "`properties` must be a JSON object or null".into(),
            });
        }
    };

    let id = match obj.get("id") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(
                serde_json::from_value::<FeatureId>(v.clone()).map_err(|e| OgcFeaturesError::InvalidParam {
                    name: "id",
                    reason: format!("invalid feature id: {e}"),
                })?,
            )
        }
    };

    Ok((FeatureWrite { geometry, properties }, id))
}

fn decode_properties(
    map: &serde_json::Map<String, Value>,
    allowed_props: &[String],
) -> Result<Vec<(String, AttrValue)>, OgcFeaturesError> {
    let mut out = Vec::with_capacity(map.len());
    for (k, v) in map {
        if !allowed_props.iter().any(|a| a == k) {
            return Err(OgcFeaturesError::InvalidParam {
                name: "properties",
                reason: format!("unknown property `{k}`"),
            });
        }
        out.push((k.clone(), json_to_attr(k, v)?));
    }
    Ok(out)
}

fn json_to_attr(key: &str, v: &Value) -> Result<AttrValue, OgcFeaturesError> {
    match v {
        Value::Null => Ok(AttrValue::Null),
        Value::Bool(b) => Ok(AttrValue::Bool(*b)),
        Value::String(s) => Ok(AttrValue::String(s.clone())),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(AttrValue::Int(i))
            } else if let Some(f) = n.as_f64() {
                Ok(AttrValue::Float(f))
            } else {
                Err(OgcFeaturesError::InvalidParam {
                    name: "properties",
                    reason: format!("property `{key}` number out of range"),
                })
            }
        }
        // nested arrays/objects have no scalar column mapping today.
        Value::Array(_) | Value::Object(_) => Err(OgcFeaturesError::InvalidParam {
            name: "properties",
            reason: format!("property `{key}` must be a scalar (bool, number, string, or null)"),
        }),
    }
}

fn lookup_vector_layer<'c>(cfg: &'c Config, collection: &str) -> Result<&'c Layer, OgcFeaturesError> {
    let layer = cfg
        .layers
        .iter()
        .find(|l| l.name.as_str() == collection)
        .ok_or_else(|| OgcFeaturesError::CollectionNotFound(collection.to_owned()))?;
    if layer.sources.is_empty() || layer.raster.is_some() {
        return Err(OgcFeaturesError::RasterOnlyCollection {
            collection: collection.to_owned(),
        });
    }
    Ok(layer)
}

#[cfg(test)]
mod tests;
