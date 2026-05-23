//! `GET /items/{featureId}` resolver. No DB call here - validates the
//! collection exists and is vector-only, then surfaces the feature id for
//! the HTTP edge to hand straight to `FeatureSource::get_item`.

use mars_config::{Config, Layer, OgcFeaturesConfig, ServiceOp};
use mars_types::LayerId;

use crate::OgcFeaturesError;
use crate::parse::{FeaturesOutputFormat, ParsedItemPath};

/// Resolved single-item request.
#[derive(Debug, Clone)]
pub struct ResolvedItem {
    pub layer: LayerId,
    /// Feature id pulled from the path. Carried as the raw string so the
    /// adapter can choose its own integer / uuid parse (postgres `bigint`
    /// today; uuid-keyed layers are a future axis).
    pub feature_id: String,
    pub format: FeaturesOutputFormat,
}

/// Resolve a parsed item-path against the live config.
pub fn resolve_item(
    path: &ParsedItemPath,
    requested_format: Option<FeaturesOutputFormat>,
    cfg: &Config,
    ogc_cfg: &OgcFeaturesConfig,
) -> Result<ResolvedItem, OgcFeaturesError> {
    let layer = lookup_vector_layer(cfg, &path.collection)?;
    if !layer.permits_op(ServiceOp::OgcFeaturesGetItem) {
        return Err(OgcFeaturesError::OperationNotPermitted {
            layer: layer.name.clone(),
            op: ServiceOp::OgcFeaturesGetItem,
        });
    }
    let format = negotiate_format(requested_format, ogc_cfg)?;
    Ok(ResolvedItem {
        layer: layer.name.clone(),
        feature_id: path.feature_id.clone(),
        format,
    })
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

fn negotiate_format(
    requested: Option<FeaturesOutputFormat>,
    ogc_cfg: &OgcFeaturesConfig,
) -> Result<FeaturesOutputFormat, OgcFeaturesError> {
    if let Some(f) = requested {
        if f == FeaturesOutputFormat::Html && !ogc_cfg.html {
            return Err(OgcFeaturesError::UnsupportedMediaType("text/html".into()));
        }
        return Ok(f);
    }
    if let Some(default) = ogc_cfg
        .default_format
        .as_deref()
        .and_then(FeaturesOutputFormat::from_wire)
    {
        return Ok(default);
    }
    Ok(FeaturesOutputFormat::GeoJson)
}
