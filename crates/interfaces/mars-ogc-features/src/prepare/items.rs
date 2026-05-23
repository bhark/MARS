//! `GET /items` resolver. Validates layer existence + gating + vector-only
//! constraint, distils the parsed query into a port-level `FeatureQuery`,
//! and pre-computes paging links (`prev`/`next`/`self`).

use mars_config::{Config, Layer, OgcFeaturesConfig, ServiceOp};
use mars_features::{AttrProjection, BboxFilter, FeatureFilter, FeatureQuery, SortKey, TemporalFilter};
use mars_types::{CrsCode, LayerId};

use crate::OgcFeaturesError;
use crate::dto::links::{Link, MEDIA_JSON, REL_COLLECTION, REL_NEXT, REL_PREV, REL_SELF};
use crate::parse::{FeaturesOutputFormat, ParsedDatetime, ParsedItemsPath, ParsedItemsQuery};

/// Fully-resolved items request: a port-level query, the negotiated output
/// format, and the link bundle the encoder writes at the top of the
/// response envelope.
#[derive(Debug, Clone)]
pub struct ResolvedItems {
    pub layer: LayerId,
    pub query: FeatureQuery,
    pub format: FeaturesOutputFormat,
    pub links: Vec<Link>,
}

/// Resolve a parsed items request against the live config.
pub fn resolve_items(
    path: &ParsedItemsPath,
    query: ParsedItemsQuery,
    cfg: &Config,
    ogc_cfg: &OgcFeaturesConfig,
    base_url: &str,
) -> Result<ResolvedItems, OgcFeaturesError> {
    let layer = lookup_vector_layer(cfg, &path.collection)?;
    if !layer.permits_op(ServiceOp::OgcFeaturesGetItems) {
        return Err(OgcFeaturesError::OperationNotPermitted {
            layer: layer.name.clone(),
            op: ServiceOp::OgcFeaturesGetItems,
        });
    }

    let limit = clamp_limit(query.limit, ogc_cfg.count_default, ogc_cfg.max_features);
    let offset = query.offset;
    let format = negotiate_format(query.format, ogc_cfg)?;
    let crs_out = query.crs.unwrap_or_else(|| native_crs_for_layer(cfg, layer));

    let bbox = query.bbox.as_ref().map(|b| {
        let coords = [b.coords[0], b.coords[1], b.coords[3], b.coords[4]];
        let crs = b
            .crs
            .clone()
            .or_else(|| query.bbox_crs.clone())
            .unwrap_or_else(|| CrsCode::new("OGC:CRS84"));
        BboxFilter { coords, crs }
    });

    let datetime = query.datetime.map(|dt| match dt {
        ParsedDatetime::Instant(s) => TemporalFilter::Instant(s),
        ParsedDatetime::Interval { start, end } => TemporalFilter::Interval { start, end },
    });

    let sort = query
        .sortby
        .into_iter()
        .map(|s| SortKey {
            property: s.property,
            descending: s.descending,
        })
        .collect();

    let attributes = if query.properties.is_empty() {
        AttrProjection::All
    } else {
        AttrProjection::Subset(query.properties)
    };

    let feature_query = FeatureQuery {
        filter: FeatureFilter {
            bbox,
            datetime,
            cql2: query.filter,
            eq_props: query.eq_props,
        },
        sort,
        limit,
        offset,
        crs_out,
        attributes,
    };

    let links = paging_links(base_url, &layer.name, format, offset, limit);

    Ok(ResolvedItems {
        layer: layer.name.clone(),
        query: feature_query,
        format,
        links,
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

fn clamp_limit(req: Option<u32>, default: u32, hard_cap: u32) -> u32 {
    let raw = req.unwrap_or(default).max(1);
    raw.min(hard_cap.max(1))
}

fn native_crs_for_layer(cfg: &Config, layer: &Layer) -> CrsCode {
    layer
        .sources
        .first()
        .and_then(|sb| cfg.sources.iter().find(|s| s.id == sb.source))
        .map(|s| s.native_crs.clone())
        .or_else(|| cfg.sources.first().map(|s| s.native_crs.clone()))
        .unwrap_or_else(|| CrsCode::new("EPSG:4326"))
}

fn paging_links(base_url: &str, layer: &LayerId, format: FeaturesOutputFormat, offset: u32, limit: u32) -> Vec<Link> {
    let id = layer.as_str();
    let self_href = items_href(base_url, id, format, offset, limit);
    let mut links = vec![
        Link::new(self_href, REL_SELF)
            .with_type(format.mime())
            .with_title("This page"),
        Link::new(format!("{base_url}/collections/{id}"), REL_COLLECTION)
            .with_type(MEDIA_JSON)
            .with_title("Parent collection"),
    ];
    if let Some(prev_offset) = offset.checked_sub(limit) {
        links.push(
            Link::new(items_href(base_url, id, format, prev_offset, limit), REL_PREV)
                .with_type(format.mime())
                .with_title("Previous page"),
        );
    }
    // `next` is speculative: backend may know fewer rows exist, but the
    // edge cannot know that at prepare time. always emit; clients tolerate
    // an empty next page per ogc 17-069.
    let next_offset = offset.saturating_add(limit);
    links.push(
        Link::new(items_href(base_url, id, format, next_offset, limit), REL_NEXT)
            .with_type(format.mime())
            .with_title("Next page"),
    );
    links
}

fn items_href(base_url: &str, id: &str, format: FeaturesOutputFormat, offset: u32, limit: u32) -> String {
    let f = match format {
        FeaturesOutputFormat::GeoJson => "json",
        FeaturesOutputFormat::Gml32 => "gml",
        FeaturesOutputFormat::Html => "html",
    };
    format!("{base_url}/collections/{id}/items?f={f}&limit={limit}&offset={offset}")
}
