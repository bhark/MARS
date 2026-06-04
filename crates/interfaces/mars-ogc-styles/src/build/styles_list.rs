//! Build `/ogc/styles/styles` JSON. Filters `Config.styles` against the
//! `OgcStylesConfig` allowlist; emits one [`StyleSummary`] per exposed entry
//! plus a list-level `self` link.

use mars_config::Config;
use mars_ogc_common::ProtocolBase;
use mars_ogc_common::dto::links::Link;
use mars_ogc_common::media::{MEDIA_GEOJSON, MEDIA_GML32, MEDIA_JSON};
use mars_ogc_common::rels::{REL_ALTERNATE, REL_DATA, REL_ITEMS, REL_MAP, REL_SELF, REL_STYLESHEET, REL_TILESETS_MAP};
use serde_json::Value;

use crate::OgcStylesConfig;
use crate::dto::styles_list::{StyleSummary, StylesList};
use crate::parse::get_style::NATIVE_STYLE_MIME;
use crate::prepare::get_style::layers_using_style;

const MIME_PNG: &str = "image/png";
// wfs gml output format requested by the cross-protocol link
const WFS_GML32_OUTPUT_FORMAT: &str = "application/gml+xml;version=3.2";

#[must_use]
pub fn build_styles_list_json(cfg: &Config, ogc_cfg: &OgcStylesConfig, base_url: &str) -> Value {
    let base = ProtocolBase::new(base_url, "/ogc/styles");
    let tiles_enabled = cfg.interfaces.ogc_tiles.as_ref().is_some_and(|c| c.enabled);
    let maps_enabled = cfg.interfaces.ogc_maps.as_ref().is_some_and(|c| c.enabled);
    let features_enabled = cfg.interfaces.ogc_features.enabled;
    let wfs_enabled = cfg.interfaces.wfs.enabled;
    let mut styles: Vec<StyleSummary> = Vec::new();
    for id in cfg.styles.keys() {
        if !ogc_cfg.is_exposed(id) {
            continue;
        }
        let style_href = base.join(&format!("/styles/{id}"));
        let metadata_href = base.join(&format!("/styles/{id}/metadata"));
        let mut links = vec![
            Link::new(metadata_href, REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("Style metadata"),
            Link::new(style_href, REL_STYLESHEET)
                .with_type(NATIVE_STYLE_MIME)
                .with_title("Style document"),
        ];
        if tiles_enabled || maps_enabled || features_enabled || wfs_enabled {
            for layer in layers_using_style(cfg, id) {
                if tiles_enabled {
                    links.push(
                        Link::new(format!("{}/collections/{layer}", base.tiles()), REL_DATA)
                            .with_type(MEDIA_JSON)
                            .with_title(format!("Tiled layer using this style: {layer}")),
                    );
                    links.push(
                        Link::new(
                            format!("{}/collections/{layer}/styles/{id}/map/tiles", base.tiles()),
                            REL_TILESETS_MAP,
                        )
                        .with_type(MEDIA_JSON)
                        .with_title(format!("Styled tileset list for layer: {layer}")),
                    );
                }
                if maps_enabled {
                    links.push(
                        Link::new(format!("{}/collections/{layer}/map", base.maps()), REL_MAP)
                            .with_type(MIME_PNG)
                            .with_title(format!("Rendered map for layer: {layer}")),
                    );
                }
                if features_enabled {
                    links.push(
                        Link::new(
                            format!("{}/ogc/features/collections/{layer}/items", base.cross_root()),
                            REL_ITEMS,
                        )
                        .with_type(MEDIA_GEOJSON)
                        .with_title(format!("Features for layer: {layer}")),
                    );
                }
                if wfs_enabled {
                    links.push(
                        Link::new(
                            format!(
                                "{}/wfs?service=WFS&version=2.0.0&request=GetFeature&typeNames={layer}&outputFormat={WFS_GML32_OUTPUT_FORMAT}",
                                base.cross_root()
                            ),
                            REL_ALTERNATE,
                        )
                        .with_type(MEDIA_GML32)
                        .with_title(format!("GML 3.2 features via WFS for layer: {layer}")),
                    );
                }
            }
        }
        styles.push(StyleSummary {
            id: id.clone(),
            title: id.clone(),
            links,
        });
    }
    let list = StylesList {
        styles,
        links: vec![
            Link::new(base.join("/styles"), REL_SELF)
                .with_type(MEDIA_JSON)
                .with_title("This document"),
        ],
    };
    serde_json::to_value(list).unwrap_or(Value::Null)
}
