//! WMS DescribeLayer (OGC SLD 1.0.0 / 1.1.0 profile).
//!
//! Per-layer source-protocol metadata: vector layers advertise WFS (with the
//! service's `/wfs` endpoint as `owsURL`), raster layers advertise WCS (with
//! the WMS endpoint as a fallback since MARS does not yet expose a separate
//! WCS adapter). Layers absent from the configured set yield
//! [`WmsError::InvalidParam`].
//!
//! Two wire shapes share one handler:
//!   - SLD 1.0.0: `<WMS_DescribeLayerResponse>` with `<LayerDescription
//!     name="..." wfs="...">` attribute-style references.
//!   - SLD 1.1.0: `<DescribeLayerResponse>` (xmlns
//!     `http://www.opengis.net/sld`) with `<owsType>` / `<owsURL>` / `<TypeName>`
//!     child elements.
//!
//! `SLD_VERSION` defaults to 1.1.0 when absent; the WMS protocol version
//! ([`WmsVersion`]) only flavours the response XML (`<WMS_DescribeLayerResponse
//! version="...">`) and the LegendURL-style URL stamping; it does not affect
//! the SLD body shape.

use std::io::Cursor;

use mars_ows_common::{PublicUrl, text_element, xml_err};
use mars_types::LayerId;
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};

use crate::{WmsConfig, WmsError, WmsVersion};

/// SLD profile version selecting the DescribeLayer XML shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SldVersion {
    /// SLD 1.0.0 - `<WMS_DescribeLayerResponse>` with attribute-style refs.
    V100,
    /// SLD 1.1.0 - `<DescribeLayerResponse>` with `<owsType>` / `<owsURL>`.
    #[default]
    V110,
}

impl SldVersion {
    /// Wire string (`"1.0.0"` / `"1.1.0"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V100 => "1.0.0",
            Self::V110 => "1.1.0",
        }
    }
}

/// Fully-resolved DescribeLayer request. Each `layer` is guaranteed to be
/// present in [`WmsConfig::layer_kinds`].
#[derive(Debug, Clone)]
pub struct ResolvedDescribeLayer {
    pub layers: Vec<LayerId>,
    pub sld_version: SldVersion,
}

/// Underlying OWS protocol that surfaces a layer's source data outside the
/// WMS render pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwsType {
    Wfs,
    Wcs,
}

impl OwsType {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Wfs => "WFS",
            Self::Wcs => "WCS",
        }
    }

    fn endpoint_suffix(self) -> &'static str {
        match self {
            Self::Wfs => "/wfs",
            // no dedicated WCS endpoint exists yet; point clients at the WMS
            // so the URL is at least dereferenceable for the configured host.
            Self::Wcs => "/wms",
        }
    }
}

/// Render the DescribeLayer XML for `request`. `public` is the resolved
/// public base URL for the request; `owsURL` is `public.join(endpoint)`.
pub fn describe_layer_xml(
    cfg: &WmsConfig,
    version: WmsVersion,
    public: &PublicUrl,
    request: &ResolvedDescribeLayer,
) -> Result<String, WmsError> {
    let mut buf = Cursor::new(Vec::new());
    let mut w = Writer::new(&mut buf);

    w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .map_err(xml_err)?;

    match request.sld_version {
        SldVersion::V100 => write_v100(&mut w, cfg, version, public, &request.layers)?,
        SldVersion::V110 => write_v110(&mut w, cfg, public, &request.layers)?,
    }

    String::from_utf8(buf.into_inner()).map_err(|e| WmsError::InvalidParam {
        name: "describe_layer",
        reason: e.to_string(),
    })
}

fn ows_type_for(cfg: &WmsConfig, layer: &LayerId) -> Option<OwsType> {
    cfg.layer_kinds.get(layer).map(|k| {
        if *k == LayerKind::Raster {
            OwsType::Wcs
        } else {
            OwsType::Wfs
        }
    })
}

fn write_v100<W: std::io::Write>(
    w: &mut Writer<W>,
    cfg: &WmsConfig,
    version: WmsVersion,
    public: &PublicUrl,
    layers: &[LayerId],
) -> Result<(), WmsError> {
    let mut root = BytesStart::new("WMS_DescribeLayerResponse");
    root.push_attribute(("version", version.as_str()));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    for name in layers {
        let Some(ows) = ows_type_for(cfg, name) else {
            continue;
        };
        let url = public.join(ows.endpoint_suffix());
        let mut ld = BytesStart::new("LayerDescription");
        ld.push_attribute(("name", name.as_str()));
        match ows {
            OwsType::Wfs => ld.push_attribute(("wfs", url.as_str())),
            OwsType::Wcs => ld.push_attribute(("wcs", url.as_str())),
        }
        w.write_event(Event::Start(ld)).map_err(xml_err)?;
        let mut q = BytesStart::new("Query");
        q.push_attribute(("typeName", name.as_str()));
        w.write_event(Event::Empty(q)).map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("LayerDescription")))
            .map_err(xml_err)?;
    }

    w.write_event(Event::End(BytesEnd::new("WMS_DescribeLayerResponse")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_v110<W: std::io::Write>(
    w: &mut Writer<W>,
    cfg: &WmsConfig,
    public: &PublicUrl,
    layers: &[LayerId],
) -> Result<(), WmsError> {
    let mut root = BytesStart::new("DescribeLayerResponse");
    root.push_attribute(("xmlns", "http://www.opengis.net/sld"));
    root.push_attribute(("xmlns:ows", "http://www.opengis.net/ows"));
    root.push_attribute(("xmlns:xlink", "http://www.w3.org/1999/xlink"));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    text_element(w, "Version", "1.1.0")?;

    for name in layers {
        let Some(ows) = ows_type_for(cfg, name) else {
            continue;
        };
        let url = public.join(ows.endpoint_suffix());
        w.write_event(Event::Start(BytesStart::new("LayerDescription")))
            .map_err(xml_err)?;
        text_element(w, "owsType", ows.as_str())?;
        text_element(w, "owsURL", &url)?;
        w.write_event(Event::Start(BytesStart::new("TypeName")))
            .map_err(xml_err)?;
        text_element(w, "ows:Identifier", name.as_str())?;
        w.write_event(Event::End(BytesEnd::new("TypeName"))).map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("LayerDescription")))
            .map_err(xml_err)?;
    }

    w.write_event(Event::End(BytesEnd::new("DescribeLayerResponse")))
        .map_err(xml_err)?;
    Ok(())
}

/// Layer kind classification used by the DescribeLayer response. Raster
/// layers advertise WCS; vector (geometry-backed) layers advertise WFS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    Vector,
    Raster,
}

#[cfg(test)]
mod tests;
