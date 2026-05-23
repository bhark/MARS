//! `GetFeature` -> `FeatureQuery` resolution.

use mars_config::{Config, ServiceOp};
use mars_features::{AttrProjection, BboxFilter, FeatureFilter, FeatureQuery, SortKey};
use mars_types::{CrsCode, LayerId};

use crate::WfsConfig;
use crate::parse::GetFeatureParams;
use crate::{OutputFormat, WfsError};

/// Fully-resolved `GetFeature` request: one `(LayerId, FeatureQuery)` pair
/// per `typeNames` entry. The HTTP edge fan-outs over the pairs and unions
/// the resulting `FeaturePage`s into a single response.
#[derive(Debug, Clone)]
pub struct ResolvedGetFeature {
    /// One query per requested type, in request order.
    pub queries: Vec<ResolvedLayerQuery>,
    /// Negotiated output format.
    pub output_format: OutputFormat,
    /// `resultType=hits`. When true the edge skips emit and returns
    /// `numberMatched` only.
    pub hits_only: bool,
}

/// One layer's resolved query.
#[derive(Debug, Clone)]
pub struct ResolvedLayerQuery {
    /// Layer the query targets.
    pub layer: LayerId,
    /// Translated port-level query.
    pub query: FeatureQuery,
}

/// Resolve a parsed `GetFeatureParams` against the live `Config` and
/// `WfsConfig`. Layer existence, vector-only gating, op gating, and
/// max-feature capping all happen here.
pub fn resolve_get_feature(
    req: GetFeatureParams,
    cfg: &Config,
    wfs_cfg: &WfsConfig,
) -> Result<ResolvedGetFeature, WfsError> {
    let effective_count = clamp_count(req.count, wfs_cfg.count_default, wfs_cfg.max_features);

    let mut queries = Vec::with_capacity(req.type_names.len());
    for (idx, type_name) in req.type_names.iter().enumerate() {
        let layer_id = LayerId::new(type_name.as_str());
        let layer = cfg
            .layers
            .iter()
            .find(|l| l.name == layer_id)
            .ok_or_else(|| WfsError::UnknownTypeName {
                type_name: type_name.clone(),
            })?;
        if !is_vector_layer(layer) {
            return Err(WfsError::RasterOnlyType {
                type_name: type_name.clone(),
            });
        }
        if !layer.permits_op(ServiceOp::WfsGetFeature) {
            return Err(WfsError::OperationNotPermitted {
                layer: layer.name.clone(),
                op: ServiceOp::WfsGetFeature,
            });
        }

        let attributes = resolve_attr_projection(layer, req.property_names.get(idx).map(Vec::as_slice));
        let bbox_filter = req.bbox.as_ref().map(|b| BboxFilter {
            coords: b.coords,
            crs: b.crs.clone().unwrap_or_else(|| native_crs_for_layer(cfg, layer)),
        });
        let sort = req
            .sort_by
            .iter()
            .map(|s| SortKey {
                property: s.property.clone(),
                descending: s.descending,
            })
            .collect();
        let crs_out = req.srs_name.clone().unwrap_or_else(|| native_crs_for_layer(cfg, layer));

        let query = FeatureQuery {
            filter: FeatureFilter {
                bbox: bbox_filter,
                datetime: None,
                cql2: req.filter.clone(),
                eq_props: Vec::new(),
            },
            sort,
            limit: effective_count,
            offset: req.start_index,
            crs_out,
            attributes,
        };
        queries.push(ResolvedLayerQuery {
            layer: layer.name.clone(),
            query,
        });
    }

    Ok(ResolvedGetFeature {
        queries,
        output_format: req.output_format,
        hits_only: matches!(req.result_type, crate::parse::get_feature::ResultType::Hits),
    })
}

fn clamp_count(req: Option<u32>, default: u32, hard_cap: u32) -> u32 {
    let raw = req.unwrap_or(default).max(1);
    raw.min(hard_cap.max(1))
}

fn is_vector_layer(layer: &mars_config::Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}

fn resolve_attr_projection(layer: &mars_config::Layer, props: Option<&[String]>) -> AttrProjection {
    let Some(props) = props.filter(|p| !p.is_empty()) else {
        return AttrProjection::All;
    };
    // surface every requested name; the adapter validates against its
    // binding allowlist and rejects with UnknownIdent if needed.
    let _ = layer; // intentionally unused at this layer; validation lives in the adapter
    AttrProjection::Subset(props.to_vec())
}

fn native_crs_for_layer(cfg: &Config, layer: &mars_config::Layer) -> CrsCode {
    layer
        .sources
        .first()
        .and_then(|sb| cfg.sources.iter().find(|s| s.id == sb.source))
        .map(|s| s.native_crs.clone())
        .or_else(|| cfg.sources.first().map(|s| s.native_crs.clone()))
        .unwrap_or_else(|| CrsCode::new("EPSG:4326"))
}
