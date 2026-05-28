//! manifest data-transfer object - the top-level wire envelope.

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::MANIFEST_FORMAT_VERSION;
use crate::binding::BindingMetadata;
use crate::content::ArtifactEntry;
use crate::dimension::{DimensionName, DimensionValue};
use crate::ids::{CrsCode, LayerId, SourceCollectionId};
use crate::spatial::{LayerSidecarEntry, PageEntry};

/// manifest data-transfer object.
///
/// substrate is `(binding × decimation_level × dim_tuple × page)`. each
/// render-time page lookup resolves the dimension tuple from the request,
/// then binary-searches `pages` (sorted by `(binding_id, level, dim_tuple,
/// hilbert_range.0)`) plus a bounded linear scan for spatial-bbox hits.
/// dimension-free layers carry an empty `dim_tuple`, which is the natural
/// identity and decodes without changes for the dimension-free case.
/// `format_version` is bumped on incompatible changes to this struct;
/// readers reject anything other than the current value (exact-match only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// On-disk format version of this manifest envelope. Exact-match only.
    pub format_version: u32,
    pub version: u64,
    pub service: String,
    /// publication wall-clock time. SystemTime to avoid pulling chrono into
    /// the workspace; serde encodes as `{ secs_since_epoch, nanos_since_epoch }`.
    pub created_at: SystemTime,
    pub bindings: Vec<BindingMetadata>,
    /// page entries sorted by `(binding_id, level, dim_tuple, hilbert_range.0)`;
    /// a render request resolves `(binding_id, level, dim_tuple)` first,
    /// binary-searches into the matching slice, then linear-scans for
    /// spatial-bbox intersection.
    pub pages: Vec<PageEntry>,
    pub class_sidecars: Vec<LayerSidecarEntry>,
    pub label_sidecars: Vec<LayerSidecarEntry>,
    /// per-feature computed style attributes baked at compile time. one entry
    /// per (layer, page) when at least one of the layer's classes carries a
    /// `FillSpec::Computed` style. omitted from the serialised wire form when
    /// empty so dimension-free / literal-only configs stay byte-identical to
    /// pre-B2 manifests.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub computed_sidecars: Vec<LayerSidecarEntry>,
    pub style_artifact: Option<ArtifactEntry>,
    /// optional bundled image-resources artifact, parallel to `style_artifact`.
    /// carries the bitmap pack referenced by `FillPaint::Image { name }` so
    /// runtime renderers resolve names without out-of-band coordination.
    /// `None` when no style references an image resource.
    #[serde(default)]
    pub image_artifact: Option<ArtifactEntry>,
    /// raster layer entries: metadata-only bindings (no published bytes).
    /// runtime reads these to dispatch tile fetches through the appropriate
    /// `RasterSource` adapter at render time. one entry per `kind: raster`
    /// layer in the source config; empty when no raster layers are declared.
    #[serde(default)]
    pub raster_layers: Vec<RasterLayerEntry>,
    /// opaque source-side cursor at which this manifest's state was captured
    /// (e.g. WAL position, change-stream token). snapshot compiles set this
    /// to `None`.
    pub source_version: Option<String>,
    /// monotonic counter cross-checked by readers as a sanity gate against
    /// out-of-order manifest pointer publishes.
    pub epoch: u64,
    /// per-layer dimension metadata. holds the layer's declared `<Dimension>`
    /// axes and the set of bucket values the compiler actually observed during
    /// this snapshot. consumed by the runtime to resolve request-time bucket
    /// picks and by WMS capabilities to emit per-layer `<Dimension>` value
    /// lists. omitted from the serialised wire form when empty, so manifests
    /// for dimension-free configs stay byte-identical to the pre-dimensions
    /// layout.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dimension_metadata: BTreeMap<LayerId, LayerDimensionMetadata>,
}

impl Manifest {
    /// build the smallest valid manifest: zero bindings, zero pages, zero
    /// sidecars. used by stubs and tests; production paths populate the
    /// collections from compiler output.
    #[must_use]
    pub fn empty(version: u64, service: impl Into<String>) -> Self {
        Self {
            format_version: MANIFEST_FORMAT_VERSION,
            version,
            service: service.into(),
            created_at: SystemTime::now(),
            bindings: Vec::new(),
            pages: Vec::new(),
            class_sidecars: Vec::new(),
            label_sidecars: Vec::new(),
            computed_sidecars: Vec::new(),
            style_artifact: None,
            image_artifact: None,
            raster_layers: Vec::new(),
            source_version: None,
            epoch: 0,
            dimension_metadata: BTreeMap::new(),
        }
    }
}

/// per-layer dimension metadata baked into the manifest. carries the
/// layer's declared dimensions plus the set of bucket values the compiler
/// actually observed during the snapshot. consumers:
/// - runtime: `available_buckets` drives the `Floor`/`Nearest` lookup at
///   request time.
/// - WMS capabilities: emits one `<Dimension>` element per entry, listing
///   the observed values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerDimensionMetadata {
    /// declarations in canonical (sorted) order. matches the layer config.
    pub dimensions: Vec<crate::dimension::DimensionDeclaration>,
    /// per-axis observed bucket values. empty axis = no rows produced any
    /// bucket value for it during the snapshot (capabilities falls back to
    /// `default` only).
    pub available_buckets: BTreeMap<DimensionName, BTreeSet<DimensionValue>>,
}

/// raster layer manifest entry. metadata-only: the runtime fans this out to
/// the `RasterSource` adapter registered for `collection` and composites the
/// returned tiles into the render canvas. no bytes are published with the
/// manifest; the upstream tile endpoint (or COG, or PostGIS raster) is the
/// payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RasterLayerEntry {
    /// layer this entry binds. matches `Layer.name` in the source config.
    pub layer_id: LayerId,
    /// logical collection the runtime uses to pick a `RasterSource` impl.
    pub collection: SourceCollectionId,
    /// opaque backend locator (URL template, COG key, etc.). interpreted by
    /// the chosen adapter, not by core.
    pub locator: String,
    /// native CRS of the source tiles. the runtime first cut rejects requests
    /// whose plan CRS differs (reprojection is its own follow-up arc).
    pub source_crs: CrsCode,
    /// tile edge length in pixels (e.g. 256).
    pub tile_size: u32,
    /// inclusive maximum zoom level the source publishes.
    pub max_level: u32,
    /// per-layer opacity multiplier in `[0,1]`. clamped at draw time.
    pub opacity: f32,
    /// optional symbology for typed scalar tiles. the runtime samples this
    /// colour ramp to fold non-`u8` samples into RGBA; absent = linear
    /// stretch to grayscale.
    #[serde(default)]
    pub symbol: Option<mars_style::RasterSymbol>,
}

#[cfg(test)]
mod tests;
