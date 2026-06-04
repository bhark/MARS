//! Runtime mode: serve WMS / WMTS / health / metrics, hot-swap state on
//! manifest changes.

use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use futures_util::StreamExt;
use mars_bin_shared::{build_feature_handles, build_store_and_publisher, build_stylesheet, load_fonts};
use mars_config::{Compression as ConfigCompression, Config};
use mars_ows_common::PublicUrl;
use mars_render::{Compression as RenderCompression, TinySkiaEncoder, TinySkiaRenderer};
use mars_runtime::{Deps as RuntimeDeps, Runtime, RuntimeState, run_manifest_reload_loop};
use mars_store::{LocalCache, ManifestStore};
use mars_store_fs::FsCache;
use mars_types::Manifest;
use tokio_util::sync::CancellationToken;

use crate::composition;

const DEFAULT_LISTEN_ADDR: &str = "0.0.0.0:8080";

pub(crate) async fn run(cfg: Arc<Config>, shutdown: CancellationToken) -> Result<()> {
    // build metrics up-front so adapter wiring can attach the same registry.
    let metrics = mars_observability::Metrics::new_with_options(mars_observability::MetricsOptions {
        per_layer_render_histogram: cfg.observability.per_layer_render_histogram,
    })
    .context("init metrics")?;
    let (store, publisher) = build_store_and_publisher(&cfg, &metrics)?;
    let cache = build_cache(&cfg, &metrics)?;
    let stylesheet = build_stylesheet(&cfg);
    let fonts = load_fonts(&cfg)?;

    let listen = resolve_listen(&cfg)?;
    let wms_cfg = mars_wms::WmsConfig::from_config(&cfg);
    let wmts_cfg = mars_wmts::WmtsConfig::from_config(&cfg);
    let ogc_tiles_cfg = mars_ogc_tiles::OgcTilesConfig::from_config(&cfg);
    let ogc_maps_cfg = mars_ogc_maps::OgcMapsConfig::from_config(&cfg);
    let ogc_styles_cfg = mars_ogc_styles::OgcStylesConfig::from_config(&cfg);
    let ogc_features_cfg = mars_ogc_features::OgcFeaturesConfig::from_config(&cfg);
    let wfs_cfg = mars_wfs::WfsConfig::from_config(&cfg);
    let feature_handles = build_feature_handles(&cfg).await?;
    let pixel_budget = mars_runtime::resolve_pixel_budget(&cfg.render).context("resolve render.pixel_budget")?;
    let images = Arc::new(mars_runtime::images::MutableImageRegistry::new());
    let raster_sources = composition::build_raster_sources(&cfg).context("build raster source registry")?;
    let render_pool = mars_runtime::new_render_pool(cfg.render.render_pool_size).context("build render thread pool")?;
    let encode_pool = mars_runtime::new_encode_pool(cfg.render.encode_pool_size).context("build encode thread pool")?;
    let runtime = Arc::new(Runtime::with_pixel_budget(
        RuntimeDeps {
            store,
            cache,
            renderer: Arc::new(TinySkiaRenderer::with_metrics(
                fonts.clone(),
                images.clone(),
                metrics.clone(),
            )),
            encoder: Arc::new(TinySkiaEncoder::new(
                cfg.render.jpeg_quality,
                map_compression(cfg.render.compression),
            )),
            metrics: metrics.clone(),
            fonts,
            images,
            raster_sources,
            render_pool,
            encode_pool,
        },
        pixel_budget,
        None,
    ));

    let manifest_opt = match publisher.current().await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(error = %e, "initial manifest unavailable");
            None
        }
    };

    match &manifest_opt {
        Some(manifest) => {
            match mars_runtime::images::load_from_manifest(
                manifest.image_artifact.as_ref(),
                &runtime.deps().cache,
                &runtime.deps().store,
            )
            .await
            {
                Ok(map) => runtime.deps().images.set(map),
                Err(e) => tracing::warn!(error = %e, "initial image_artifact load failed"),
            }
            match RuntimeState::from_config_and_manifest(&cfg, stylesheet.clone(), manifest.clone()) {
                Ok(state) => runtime.swap_state(Arc::new(state)),
                Err(e) => tracing::warn!(error = %e, "initial manifest rejected"),
            }
        }
        None => {
            tracing::warn!("no manifest published yet; readyz will return 503");
        }
    }

    let manifests: Arc<dyn ManifestStore> = publisher.clone();
    let reload_task = tokio::spawn({
        let runtime = runtime.clone();
        let cfg = cfg.clone();
        let stylesheet = stylesheet.clone();
        let manifests = manifests.clone();
        let shutdown = shutdown.clone();
        async move {
            if let Err(e) = run_manifest_reload_loop(runtime, manifests, cfg, stylesheet, shutdown).await {
                tracing::error!(error = %e, "manifest reload loop stopped");
            }
        }
    });

    let initial_manifest_for_caps = Arc::new(manifest_opt.clone().unwrap_or_else(|| empty_manifest(&cfg)));
    let caps_bundle = build_capabilities_bundle(cfg.clone(), initial_manifest_for_caps, cfg.interfaces.wfs.enabled);

    let caps_task = tokio::spawn(rebuild_capabilities_loop(
        manifests.clone(),
        caps_bundle.clone(),
        metrics.clone(),
        shutdown.clone(),
    ));

    // optional debug pprof listener. compiled out unless `--features pprof`.
    // a None listen address is a no-op even when the feature is on, so the
    // operator can ship one image and choose at config-time whether to bind.
    #[cfg(feature = "pprof")]
    let pprof_task = {
        let listen = cfg.observability.debug_pprof_listen.clone();
        let allow_non_loopback = cfg.observability.debug_pprof_allow_non_loopback;
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            if let Err(e) = crate::profiling::serve(listen.as_deref(), allow_non_loopback, shutdown).await {
                tracing::error!(error = %e, "pprof listener stopped");
            }
        })
    };

    let resolver = build_resolver(&cfg)?;
    // one-time deployment posture reminder. mars binds plaintext and never
    // authenticates a request itself; surface this in the boot log so
    // operators see it even without reading the docs.
    tracing::info!(
        listen = %listen,
        "mars: no in-process auth or TLS; deploy behind an authenticating TLS ingress (see docs/security.md)"
    );
    let serve_result = mars_http::serve(
        mars_http::ServerConfig { listen },
        runtime,
        caps_bundle,
        mars_http::InterfacesConfig {
            wms: wms_cfg,
            wmts: wmts_cfg,
            ogc_tiles: ogc_tiles_cfg,
            ogc_maps: ogc_maps_cfg,
            ogc_styles: ogc_styles_cfg,
            ogc_features: ogc_features_cfg,
            wfs: wfs_cfg,
            cors: cfg.interfaces.cors.clone(),
            rate_limit: cfg.interfaces.rate_limit.clone(),
            gfi_templates: mars_wms::GfiTemplates::from_config(&cfg),
            feature_source: feature_handles.read,
            feature_write_source: feature_handles.write,
            resolver,
        },
        metrics,
        shutdown.clone(),
    )
    .await;

    // signal background loops to drain. capabilities/manifest watch streams
    // close when the underlying store is dropped, but cancelling now lets us
    // tear down promptly even when the watch is mid-poll.
    shutdown.cancel();
    let drain = Duration::from_secs(30);
    #[cfg(feature = "pprof")]
    let drain_result = tokio::time::timeout(drain, async {
        let _ = tokio::join!(reload_task, caps_task, pprof_task);
    })
    .await;
    #[cfg(not(feature = "pprof"))]
    let drain_result = tokio::time::timeout(drain, async {
        let _ = tokio::join!(reload_task, caps_task);
    })
    .await;
    if drain_result.is_err() {
        tracing::warn!("background tasks did not drain within {}s", drain.as_secs());
    }

    serve_result.map_err(Into::into)
}

/// Subscribe to the manifest watch stream and invalidate every cached
/// capabilities document whenever the manifest changes. The next
/// GetCapabilities request re-renders against the freshly-installed
/// manifest. Errors on the watch are logged; the task keeps running so
/// transient adapter failures do not freeze the document.
async fn rebuild_capabilities_loop(
    manifests: Arc<dyn ManifestStore>,
    bundle: mars_http::CapabilitiesBundle,
    metrics: mars_observability::Metrics,
    shutdown: CancellationToken,
) {
    let mut stream = match manifests.watch().await {
        Ok(s) => s,
        Err(e) => {
            metrics.inc_capabilities_rebuild_failures();
            tracing::error!(error = %e, "capabilities: manifest watch unavailable");
            return;
        }
    };
    loop {
        let next = tokio::select! {
            biased;
            _ = shutdown.cancelled() => return,
            n = stream.next() => match n {
                Some(n) => n,
                None => return,
            },
        };
        let manifest = match next {
            Ok(m) => m,
            Err(e) => {
                metrics.inc_capabilities_rebuild_failures();
                tracing::warn!(error = %e, "capabilities: ignoring invalid snapshot");
                continue;
            }
        };
        bundle.invalidate(Arc::new(manifest));
    }
}

/// Build the forwarded-headers resolver state from service config.
/// Validates the configured override URL and trust CIDRs up-front so a
/// bad knob fails fast at boot rather than at first request.
fn build_resolver(cfg: &Config) -> Result<mars_http::ResolverState> {
    let trust = mars_http::TrustPolicy::from_config(&cfg.service.forwarded_headers_trust)
        .context("service.forwarded_headers_trust")?;
    let override_url = cfg
        .service
        .public_url_override
        .as_deref()
        .map(|raw| {
            PublicUrl::parse(raw)
                .ok_or_else(|| anyhow!("service.public_url_override is not a valid http(s) URL: {raw}"))
        })
        .transpose()?
        .map(Arc::new);
    Ok(mars_http::ResolverState {
        trust: Arc::new(trust),
        override_url,
    })
}

/// Build the per-protocol capabilities-cache bundle. Each cache captures
/// a clone of the service `Config` so the render closure can be invoked
/// off the request path without re-fetching config from the runtime.
///
/// `wfs_enabled` selects whether a WFS 2.0.0 capabilities cache is wired
/// into the bundle; when `false` the slot stays `None` and the router
/// short-circuits the WFS endpoint to a typed exception at request time.
fn build_capabilities_bundle(
    cfg: Arc<Config>,
    initial_manifest: Arc<Manifest>,
    wfs_enabled: bool,
) -> mars_http::CapabilitiesBundle {
    let cfg_v111 = cfg.clone();
    let v111 = Arc::new(mars_http::CapabilitiesCache::new(
        initial_manifest.clone(),
        move |m, p| {
            mars_wms::capabilities_xml(&cfg_v111, m, mars_wms::WmsVersion::V111, p)
                .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))
        },
    ));
    let cfg_v130 = cfg.clone();
    let v130 = Arc::new(mars_http::CapabilitiesCache::new(
        initial_manifest.clone(),
        move |m, p| {
            mars_wms::capabilities_xml(&cfg_v130, m, mars_wms::WmsVersion::V130, p)
                .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))
        },
    ));
    let cfg_wmts = cfg.clone();
    let wmts = Arc::new(mars_http::CapabilitiesCache::new(
        initial_manifest.clone(),
        move |m, p| {
            mars_wmts::capabilities_xml(&cfg_wmts, m, p)
                .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))
        },
    ));
    let wfs = wfs_enabled.then(|| {
        let cfg_wfs = cfg;
        let v200 = Arc::new(mars_http::CapabilitiesCache::new(initial_manifest, move |m, p| {
            // WFS capabilities_xml currently takes the public URL as &str;
            // PublicUrl's Display impl is its canonical string form.
            mars_wfs::capabilities_xml(&cfg_wfs, m, &p.to_string())
                .map_err(|e| Box::<dyn std::error::Error + Send + Sync>::from(e.to_string()))
        }));
        mars_http::WfsCapabilitiesCache { v200 }
    });
    mars_http::CapabilitiesBundle {
        wms: mars_http::WmsCapabilitiesCache { v111, v130 },
        wmts,
        wfs,
    }
}

fn build_cache(cfg: &Config, metrics: &mars_observability::Metrics) -> Result<Arc<dyn LocalCache>> {
    let max = cfg
        .artifacts
        .cache
        .max_size_bytes()
        .map_err(|e| anyhow!("parse cache max_size: {e}"))?;
    let cache = FsCache::with_trust_path_hash(&cfg.artifacts.cache.path, max, cfg.artifacts.cache.trust_path_hash)
        .context("open fs cache")?
        .with_metrics(metrics.clone());
    Ok(Arc::new(cache))
}

fn empty_manifest(cfg: &Config) -> Manifest {
    Manifest::empty(0, cfg.service.name.clone())
}

fn map_compression(c: ConfigCompression) -> RenderCompression {
    match c {
        ConfigCompression::Fast => RenderCompression::Fast,
        ConfigCompression::Balanced => RenderCompression::Balanced,
        ConfigCompression::Compact => RenderCompression::Compact,
    }
}

fn resolve_listen(cfg: &Config) -> Result<SocketAddr> {
    let raw = cfg
        .interfaces
        .wms
        .as_ref()
        .and_then(|w| w.listen.clone())
        .or_else(|| std::env::var("MARS_HTTP_LISTEN").ok())
        .unwrap_or_else(|| DEFAULT_LISTEN_ADDR.to_owned());
    SocketAddr::from_str(&raw).with_context(|| format!("parse listen addr {raw:?}"))
}
