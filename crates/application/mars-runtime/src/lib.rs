//! mars runtime use-case: per-request render pipeline.
//!
//! Renders WMS / WMTS responses directly from versioned page artifacts
//! resolved through the active manifest. The reload loop polls the
//! manifest store and atomically swaps a fresh `RuntimeState` (manifest +
//! derived `PageIndex` + stylesheet) into a lock-free slot; render and
//! GFI use whatever snapshot was current when the request arrived.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use arc_swap::ArcSwapOption;
use mars_observability::Metrics;
use mars_render_port::{Encoder, Renderer};
use mars_source::RasterSource;
use mars_store::{LocalCache, ObjectStore};
pub use mars_text::Fonts;
use mars_types::{Bbox, CrsCode, DimensionName, DimensionValue, ImageFormat, LayerId, SourceCollectionId};
use tokio::sync::Semaphore;

mod budget;
mod decode;
mod error;
mod exceptions;
mod fetch;
mod gfi;
pub mod images;
mod legend;
mod plan;
mod reload;
mod render;
mod state;

#[cfg(feature = "test-fixtures")]
pub mod test_fixtures;

#[cfg(feature = "bench-internals")]
#[doc(hidden)]
pub mod bench_internals {
    //! non-default re-exports of `pub(super)` collision internals so the
    //! label-collision bench can drive them directly. enabled only via
    //! `--features bench-internals`; never compiled in release builds.
    pub use crate::render::label::{
        PositionCandidate, PreparedLabel, PreparedPlacement, collide_and_emit_labels, new_position_candidate,
        new_prepared_label,
    };
    pub use crate::render::paint_and_encode_for_bench as paint_and_encode;
}

pub use budget::resolve_pixel_budget;
pub use error::RuntimeError;
pub use fetch::{fetch_page, fetch_sidecar};
pub use gfi::LayerFeatureInfo;
pub use legend::{LegendPlan, render_legend};
pub use mars_artifact::AttrValue;
pub use plan::{
    denom_from_plan, pick_binding_and_level, reproject_viewport, resolve_dim_tuple_for_layer, resolve_pages,
};
#[doc(hidden)]
pub use reload::RELOAD_IDLE_HINT;
pub use reload::run_manifest_reload_loop;
pub use state::{IndexError, PageIndex, RuntimeState};

/// default budget of in-flight raw-pixmap pixels across all concurrent renders.
const DEFAULT_PIXEL_BUDGET: u32 = 128_000_000;

/// Lookup table mapping a raster collection id to its constructed adapter.
/// Bins build one of these via composition and the runtime routes each
/// `RasterLayerEntry` through its declared collection. Mirrors
/// `mars_compiler::SourceRegistry` for the vector side.
#[derive(Clone, Default)]
pub struct RasterSourceRegistry {
    by_id: BTreeMap<SourceCollectionId, Arc<dyn RasterSource>>,
}

impl RasterSourceRegistry {
    /// Empty registry. Use [`Self::insert`] to populate.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a source. Replaces any prior entry for the same id.
    pub fn insert(&mut self, id: SourceCollectionId, source: Arc<dyn RasterSource>) {
        self.by_id.insert(id, source);
    }

    /// Borrow the source registered under `id`, if any.
    #[must_use]
    pub fn get(&self, id: &SourceCollectionId) -> Option<Arc<dyn RasterSource>> {
        self.by_id.get(id).cloned()
    }

    /// True when no sources are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// Number of registered sources.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// True when an entry exists for `id`.
    #[must_use]
    pub fn contains_key(&self, id: &SourceCollectionId) -> bool {
        self.by_id.contains_key(id)
    }

    /// Iterate over `(id, source)` pairs in id-ascending order.
    pub fn iter(&self) -> impl Iterator<Item = (&SourceCollectionId, &Arc<dyn RasterSource>)> {
        self.by_id.iter()
    }
}

impl std::fmt::Debug for RasterSourceRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RasterSourceRegistry")
            .field("ids", &self.by_id.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// All ports the runtime needs.
#[derive(Clone)]
pub struct Deps {
    /// Object store.
    pub store: Arc<dyn ObjectStore>,
    /// Local SSD cache.
    pub cache: Arc<dyn LocalCache>,
    /// Renderer adapter.
    pub renderer: Arc<dyn Renderer>,
    /// Encoder adapter.
    pub encoder: Arc<dyn Encoder>,
    /// Metrics handle.
    pub metrics: Metrics,
    /// Font registry.
    pub fonts: Arc<Fonts>,
    /// Image registry shared with the renderer. The runtime refreshes its
    /// contents on every manifest swap that carries a bundled image
    /// artifact; the renderer reads through `Arc<dyn ImageRegistry>` and
    /// sees the new entries without being rebuilt.
    pub images: Arc<images::MutableImageRegistry>,
    /// Raster source registry keyed by collection id. Looked up per
    /// `RasterLayerEntry` to dispatch tile fetches. Empty when no raster
    /// layers are declared.
    pub raster_sources: RasterSourceRegistry,
    /// CPU-bound paint+encode pool. `render_plan` dispatches the rasterise
    /// and encode stages onto this pool via a oneshot, so the tokio worker
    /// that owns the request future stays free for other I/O while the
    /// rasteriser runs. Sized by the bin (typically to physical-cores).
    /// See [`new_render_pool`].
    pub render_pool: Arc<rayon::ThreadPool>,
}

/// Build a sensibly-sized rayon thread pool for paint+encode work. Threads
/// are named so they show up in samply / pprof traces as `mars-render-{n}`.
/// `pool_size = 0` falls back to `num_cpus::get_physical()`.
pub fn new_render_pool(pool_size: usize) -> Result<Arc<rayon::ThreadPool>, rayon::ThreadPoolBuildError> {
    let n = if pool_size == 0 {
        std::thread::available_parallelism().map(usize::from).unwrap_or(1)
    } else {
        pool_size
    };
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .thread_name(|i| format!("mars-render-{i}"))
        .build()
        .map(Arc::new)
}

/// The render plan as produced by the interface adapter (WMS / WMTS).
#[derive(Debug, Clone)]
pub struct RenderPlan {
    /// Layers to render in declared order.
    pub layers: Vec<LayerId>,
    /// Viewport bbox in `crs` units.
    pub bbox: Bbox,
    /// Viewport width in pixels.
    pub width: u32,
    /// Viewport height in pixels.
    pub height: u32,
    /// Request CRS.
    pub crs: CrsCode,
    /// Output image format.
    pub format: ImageFormat,
    /// Standardised pixel size in metres used to compute the scale
    /// denominator from `(bbox, width)`. WMS adapters source this from
    /// `service.scale_dpi` (default 96 dpi → ≈ 0.0002645833 m/pixel),
    /// optionally overridden per-request by `&DPI=`. WMTS adapters set
    /// it to the OGC reference [`OGC_STANDARDIZED_PIXEL_SIZE_M`] because
    /// TileMatrixSet scale denominators are spec-fixed at that value.
    pub scale_pixel_size_m: f64,
    /// Per-request KVP overrides (BGCOLOR/TRANSPARENT, BUFFER, FILTER,
    /// STYLES, TIME/ELEVATION/DIM_*). Grouped so interfaces that don't
    /// carry any of these (e.g. WMTS) can pass `Default::default()`.
    pub overrides: PerRequestOverrides,
}

/// Per-request KVP overrides extracted from the interface adapter
/// (WMS GetMap / OGC API Maps GetMap / WMS GetFeatureInfo / etc.).
/// Grouped on `RenderPlan` so call sites that don't carry any of these
/// fields can construct via `PerRequestOverrides::default()`.
#[derive(Debug, Clone, Default)]
pub struct PerRequestOverrides {
    /// Canvas background fill. `Some(c)` paints a solid background before
    /// any draw op; `None` leaves the canvas fully transparent. WMS adapters
    /// resolve this from `BGCOLOR` + `TRANSPARENT` per the 1.3.0 spec.
    pub background: Option<mars_style::Colour>,
    /// WMS `BUFFER=` gutter in pixels. When > 0, `width`/`height`/`bbox` are
    /// already inflated by `2*buffer_px` on each axis (the render canvas
    /// dims); the inner `(buffer_px, buffer_px, width-2*buffer_px,
    /// height-2*buffer_px)` rectangle is cropped before encode so labels and
    /// symbols rendered into the gutter bleed cleanly across the seam.
    pub buffer_px: u32,
    /// Per-request feature filter parsed from WMS `FILTER=` / `CQL_FILTER=`.
    /// Applied post-spatial-index, pre-class-resolution against each
    /// surviving slot's decoded attribute row; features that do not satisfy
    /// the predicate are dropped. `None` skips the pass entirely.
    pub filter: Option<mars_expr::Expr>,
    /// WMS `STYLES=` per-layer chosen style names, aligned 1:1 with
    /// `RenderPlan::layers`. `Some(name)` restricts the layer's class chain
    /// to that single named class; `None` falls through to default (all
    /// advertised classes participate per their scale windows). Empty vec
    /// defaults to all-None for callers that don't carry STYLES (e.g. WMTS).
    pub styles: Vec<Option<String>>,
    /// per-request dimension picks parsed from `TIME=` / `ELEVATION=` /
    /// `DIM_<name>=`. each entry is matched against the layer's available
    /// bucket set at request time per the layer's `ResolveMode`. empty map
    /// means the request omitted every axis (or the layer is dim-free) and
    /// the runtime falls back to per-axis defaults from the manifest.
    pub dimensions: BTreeMap<DimensionName, DimensionValue>,
}

/// OGC reference standardised pixel size: 0.28 mm = 90.7142857 dpi. WMTS
/// requires this exactly; WMS uses [`ServiceMeta::scale_pixel_size_m`].
///
/// [`ServiceMeta::scale_pixel_size_m`]: mars_config::ServiceMeta::scale_pixel_size_m
pub const OGC_STANDARDIZED_PIXEL_SIZE_M: f64 = 0.000_28;

/// The runtime service.
pub struct Runtime {
    state: ArcSwapOption<RuntimeState>,
    deps: Deps,
    last_reject_reason: ArcSwapOption<String>,
    render_sem: Arc<Semaphore>,
    pixel_budget: u32,
}

impl Runtime {
    /// Compose a runtime without an active manifest snapshot.
    #[must_use]
    pub fn empty(deps: Deps) -> Self {
        Self::with_pixel_budget(deps, DEFAULT_PIXEL_BUDGET, None)
    }

    /// Compose a runtime from a pre-built state snapshot and the dep set.
    #[must_use]
    pub fn from_state(state: Arc<RuntimeState>, deps: Deps) -> Self {
        Self::with_pixel_budget(deps, DEFAULT_PIXEL_BUDGET, Some(state))
    }

    /// Compose a runtime with a custom pixel budget.
    #[must_use]
    pub fn with_pixel_budget(deps: Deps, pixel_budget: u32, state: Option<Arc<RuntimeState>>) -> Self {
        if let Some(s) = state.as_ref() {
            deps.metrics.set_manifest_version(s.manifest.version);
            deps.metrics.set_manifest_loaded_at_now();
        }
        Self {
            state: state.map_or_else(ArcSwapOption::empty, |s| ArcSwapOption::from(Some(s))),
            deps,
            last_reject_reason: ArcSwapOption::empty(),
            render_sem: Arc::new(Semaphore::new(pixel_budget as usize)),
            pixel_budget,
        }
    }

    /// Snapshot of the most recent manifest reject reason.
    #[must_use]
    pub fn last_reject_reason(&self) -> Option<Arc<String>> {
        self.last_reject_reason.load_full()
    }

    /// Returns true when an active manifest snapshot is loaded.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.state.load().is_some()
    }

    /// Load the active state snapshot.
    #[must_use]
    pub fn current_state(&self) -> Option<Arc<RuntimeState>> {
        self.state.load_full()
    }

    /// Manifest version of the active state snapshot, or `None` before the
    /// first manifest activation. Drives cache-key invalidation at the edge.
    #[must_use]
    pub fn current_manifest_version(&self) -> Option<u64> {
        self.state.load().as_ref().map(|s| s.manifest.version)
    }

    /// Borrow the dep set. Useful for sites that need to refresh
    /// per-manifest registries (e.g. images) before calling
    /// [`Self::swap_state`].
    #[must_use]
    pub fn deps(&self) -> &Deps {
        &self.deps
    }

    /// Atomically replace the active state snapshot.
    pub fn swap_state(&self, state: Arc<RuntimeState>) {
        self.deps.metrics.set_manifest_version(state.manifest.version);
        self.deps.metrics.set_manifest_loaded_at_now();
        self.state.store(Some(state));
        self.last_reject_reason.store(None);
    }

    /// Resolve a pixel-space click into the matching `(layer, feature)` set
    /// for layers with `enable_get_feature_info`. The point is in render-plan
    /// pixel coordinates; out-of-bounds clicks return an empty list.
    pub async fn get_feature_info(
        &self,
        plan: &RenderPlan,
        point_px: (u32, u32),
    ) -> Result<Vec<LayerFeatureInfo>, RuntimeError> {
        let state = self.current_state().ok_or(RuntimeError::NotReady)?;
        gfi::get_feature_info(&state, &self.deps, plan, point_px).await
    }

    /// Render a WMS GetLegendGraphic image. Resolves the layer's classes
    /// against the active manifest's stylesheet so `ClassStyle::Ref` entries
    /// pick up the live style map. Requires the runtime to be ready.
    pub fn render_legend(&self, plan: &LegendPlan) -> Result<Vec<u8>, RuntimeError> {
        let state = self.current_state().ok_or(RuntimeError::NotReady)?;
        let cfg = state.config_or_err()?;
        legend::render_legend(plan, cfg, &state.stylesheet, &self.deps)
    }

    /// Encode a fully-transparent image of the plan's dimensions and format.
    /// Used for WMS `EXCEPTIONS=BLANK`; bypasses state so it works even when
    /// no manifest is loaded yet.
    pub fn blank_image(&self, plan: &RenderPlan) -> Result<Vec<u8>, RuntimeError> {
        exceptions::blank_image_bytes(&self.deps, self.pixel_budget, plan)
    }

    /// Render an error message as text centred on a transparent image of the
    /// plan's dimensions and format. Used for WMS `EXCEPTIONS=INIMAGE`;
    /// bypasses state so it works even when no manifest is loaded yet.
    pub fn inimage_error(&self, plan: &RenderPlan, message: &str) -> Result<Vec<u8>, RuntimeError> {
        exceptions::inimage_error_bytes(&self.deps, self.pixel_budget, plan, message)
    }

    /// Execute one render plan and return the encoded bytes plus the
    /// assembled canvas + draw-op stream. Lets the bench harness capture a
    /// real workload once and then replay paint+encode without re-running
    /// the fetch+decode stages. Feature-gated: never compiled in production.
    #[cfg(feature = "bench-internals")]
    pub async fn render_capture(
        &self,
        plan: &RenderPlan,
    ) -> Result<(Vec<u8>, mars_render_port::Canvas, Vec<mars_render_port::DrawOp>), RuntimeError> {
        let state = self.current_state().ok_or(RuntimeError::NotReady)?;
        let pixels = u64::from(plan.width).saturating_mul(u64::from(plan.height));
        if pixels > u64::from(self.pixel_budget) {
            return Err(RuntimeError::PixelBudgetExceeded {
                requested: pixels,
                budget: self.pixel_budget,
            });
        }
        let permits = u32::try_from(pixels).map_err(|_| RuntimeError::PixelBudgetExceeded {
            requested: pixels,
            budget: self.pixel_budget,
        })?;
        let wait_started = std::time::Instant::now();
        let _permit = self.render_sem.acquire_many(permits).await.map_err(|_| {
            RuntimeError::Render(mars_render_port::RenderError::Backend("render semaphore closed".into()))
        })?;
        self.deps.metrics.observe_render_admission_wait(wait_started.elapsed());
        let _inflight = InFlightPixels::acquire(&self.deps.metrics, i64::from(permits));
        let started = std::time::Instant::now();
        let result = render::render_plan_capture(&state, &self.deps, plan).await;
        self.deps
            .metrics
            .observe_render_stage(mars_observability::render_stage::RENDER_TOTAL, started.elapsed());
        result
    }

    /// Execute one render plan and return encoded image bytes.
    pub async fn render(&self, plan: &RenderPlan) -> Result<Vec<u8>, RuntimeError> {
        let state = self.current_state().ok_or(RuntimeError::NotReady)?;
        let pixels = u64::from(plan.width).saturating_mul(u64::from(plan.height));
        if pixels > u64::from(self.pixel_budget) {
            return Err(RuntimeError::PixelBudgetExceeded {
                requested: pixels,
                budget: self.pixel_budget,
            });
        }
        // gate concurrent renders against the configured pixel budget. permits
        // are u32; we already verified pixels fits below.
        let permits = u32::try_from(pixels).map_err(|_| RuntimeError::PixelBudgetExceeded {
            requested: pixels,
            budget: self.pixel_budget,
        })?;
        // admission wait spans the semaphore acquire; the histogram lives on
        // mars_render_admission_wait_seconds so render_total stays a clean
        // "work-only" timer.
        let wait_started = std::time::Instant::now();
        let _permit = self.render_sem.acquire_many(permits).await.map_err(|_| {
            RuntimeError::Render(mars_render_port::RenderError::Backend("render semaphore closed".into()))
        })?;
        self.deps.metrics.observe_render_admission_wait(wait_started.elapsed());
        // raii guard tracks in-flight pixels; gauge decrements on drop even
        // if render_plan returns Err.
        let _inflight = InFlightPixels::acquire(&self.deps.metrics, i64::from(permits));
        let started = std::time::Instant::now();
        let result = render::render_plan(&state, &self.deps, plan).await;
        self.deps
            .metrics
            .observe_render_stage(mars_observability::render_stage::RENDER_TOTAL, started.elapsed());
        result
    }

    pub(crate) fn record_reject(&self, reason: String) {
        self.last_reject_reason.store(Some(Arc::new(reason)));
    }
}

/// raii guard for the in-flight pixels gauge. cloning the metrics handle is
/// cheap (arc inside) and lets the guard outlive any borrow into `Deps`.
struct InFlightPixels {
    metrics: Metrics,
    pixels: i64,
}

impl InFlightPixels {
    fn acquire(metrics: &Metrics, pixels: i64) -> Self {
        metrics.add_render_in_flight_pixels(pixels);
        Self {
            metrics: metrics.clone(),
            pixels,
        }
    }
}

impl Drop for InFlightPixels {
    fn drop(&mut self) {
        self.metrics.sub_render_in_flight_pixels(self.pixels);
    }
}
