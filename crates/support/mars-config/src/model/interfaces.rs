use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::units;

/// External interface toggles.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Interfaces {
    /// WMS endpoint config.
    #[serde(default)]
    pub wms: Option<WmsConfig>,
    /// WMTS endpoint config.
    #[serde(default)]
    pub wmts: Option<WmtsConfig>,
    /// OGC API - Tiles endpoint config.
    #[serde(default)]
    pub ogc_tiles: Option<OgcTilesConfig>,
    /// OGC API - Maps endpoint config.
    #[serde(default)]
    pub ogc_maps: Option<OgcMapsConfig>,
    /// OGC API - Styles endpoint config.
    #[serde(default)]
    pub ogc_styles: Option<OgcStylesConfig>,
    /// WFS 2.0 endpoint config.
    #[serde(default)]
    pub wfs: WfsConfig,
    /// OGC API - Features endpoint config.
    #[serde(default)]
    pub ogc_features: OgcFeaturesConfig,
    /// Final tile cache config.
    #[serde(default)]
    pub tile_cache: Option<TileCacheConfig>,
    /// HTTP CORS policy. Absent disables CORS (today's behaviour); present
    /// mounts the configured origin / method allowlist on every route.
    #[serde(default)]
    pub cors: Option<CorsConfig>,
    /// Optional in-process per-IP rate limit. Absent (the default) disables
    /// the layer entirely. Intended as a runaway-client safety net; an
    /// authenticating TLS ingress remains the primary throttle.
    #[serde(default)]
    pub rate_limit: Option<RateLimitConfig>,
}

/// CORS policy. `allow_origins = ["*"]` advertises a wildcard origin;
/// otherwise the listed exact origins are reflected when the request
/// `Origin` header matches.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CorsConfig {
    /// Permitted origins. Use `["*"]` for a wildcard policy or an explicit
    /// list of `scheme://host[:port]` strings. Empty = effectively no
    /// origins allowed; configure `interfaces.cors: null` to disable
    /// instead.
    pub allow_origins: Vec<String>,
    /// HTTP methods exposed to cross-origin requests. Defaults to GET and
    /// HEAD which is what WMS / WMTS need.
    #[serde(default = "default_cors_methods")]
    pub allow_methods: Vec<String>,
    /// `Access-Control-Max-Age` value in seconds. `None` omits the header
    /// (browsers fall back to their own default, typically 5 seconds).
    #[serde(default)]
    pub max_age_seconds: Option<u64>,
}

fn default_cors_methods() -> Vec<String> {
    vec!["GET".to_owned(), "HEAD".to_owned()]
}

/// Per-IP token-bucket rate limit applied as a tower middleware. The bucket
/// refills at `per_ip_rps` tokens per second; up to `burst_size` requests
/// from the same client IP may pass back-to-back before the limiter kicks
/// in. Exceeding the bucket yields `429 Too Many Requests` with a
/// `Retry-After` header populated by the underlying governor.
///
/// Client IP is taken from the connection peer; behind a reverse proxy the
/// peer is the proxy itself, so this layer makes most sense either when
/// `mars` is exposed directly or when the ingress is itself the protection
/// boundary and this is an additional safety net against per-pod runaway.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RateLimitConfig {
    /// Sustained token replenishment rate, in requests per second per IP.
    #[serde(default = "default_per_ip_rps")]
    pub per_ip_rps: u32,
    /// Maximum burst length before the limiter starts shedding. A value of
    /// `per_ip_rps` allows ~1 second of bursting; tune higher for spiky
    /// clients.
    #[serde(default = "default_burst_size")]
    pub burst_size: u32,
}

fn default_per_ip_rps() -> u32 {
    100
}

fn default_burst_size() -> u32 {
    200
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            per_ip_rps: default_per_ip_rps(),
            burst_size: default_burst_size(),
        }
    }
}

impl RateLimitConfig {
    /// Cross-cutting validation: both knobs must be positive. Zero rates or
    /// zero bursts produce a limiter that immediately rejects every request,
    /// which is never what an operator wants from an opt-in safety net.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.per_ip_rps == 0 {
            return Err(ConfigError::Invalid(
                "interfaces.rate_limit.per_ip_rps must be > 0".into(),
            ));
        }
        if self.burst_size == 0 {
            return Err(ConfigError::Invalid(
                "interfaces.rate_limit.burst_size must be > 0".into(),
            ));
        }
        Ok(())
    }
}

/// WMS endpoint configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WmsConfig {
    /// Whether the endpoint is mounted.
    pub enabled: bool,
    /// Supported WMS versions.
    #[serde(default)]
    pub versions: Vec<String>,
    /// Supported MIME formats.
    #[serde(default)]
    pub formats: Vec<String>,
    /// Optional `host:port` to bind the WMS HTTP edge on. When unset the bin
    /// falls back to `MARS_HTTP_LISTEN` and finally `0.0.0.0:8080`.
    #[serde(default)]
    pub listen: Option<String>,
    /// Maximum width or height in pixels per GetMap request. Adapter default
    /// applies when unset.
    #[serde(default)]
    pub max_image_dimension: Option<u32>,
    /// Maximum `width * height` per GetMap request. Adapter default applies
    /// when unset.
    #[serde(default)]
    pub max_pixels: Option<u64>,
    /// MIME format used when a request omits `FORMAT=`. Unset preserves the
    /// strict-WMS behaviour (`MissingParam("format")`). Must also appear in
    /// `formats`. Lets operators pin a default for clients that do not send
    /// FORMAT explicitly.
    #[serde(default)]
    pub default_format: Option<String>,
    /// When true and the request omits `FORMAT=`, the edge negotiates
    /// `image/webp` whenever the `Accept` header advertises it and webp is
    /// in `formats`. Overrides `default_format` for that single request.
    /// Lets operators A/B webp-by-default against existing PNG traffic.
    #[serde(default)]
    pub prefer_webp_when_accepted: bool,
}

/// WMTS endpoint configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WmtsConfig {
    /// Whether the endpoint is mounted.
    pub enabled: bool,
    /// Supported WMTS versions.
    #[serde(default)]
    pub versions: Vec<String>,
    /// Tile matrix set names exposed.
    #[serde(default)]
    pub tile_matrix_sets: Vec<String>,
    /// Supported MIME formats.
    #[serde(default)]
    pub formats: Vec<String>,
    /// MIME format used when a KVP GetTile omits `FORMAT=`. Unset preserves
    /// the strict behaviour. REST GetTile carries the format in the URL
    /// extension and is unaffected.
    #[serde(default)]
    pub default_format: Option<String>,
    /// When true and a KVP GetTile omits `FORMAT=`, the edge negotiates
    /// `image/webp` whenever the `Accept` header advertises it and webp is
    /// in `formats`.
    #[serde(default)]
    pub prefer_webp_when_accepted: bool,
}

/// OGC API - Tiles endpoint configuration. Modern JSON-first sibling of
/// `WmtsConfig`; coexists indefinitely so the two protocols share renders
/// but expose independent toggles.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OgcTilesConfig {
    /// Whether the endpoint is mounted.
    pub enabled: bool,
    /// Tile matrix set names exposed.
    #[serde(default)]
    pub tile_matrix_sets: Vec<String>,
    /// Supported MIME formats.
    #[serde(default)]
    pub formats: Vec<String>,
    /// MIME format used when a request omits `f=`. Must also appear in
    /// `formats` when set.
    #[serde(default)]
    pub default_format: Option<String>,
    /// When true and a request omits `f=`, the edge negotiates `image/webp`
    /// whenever the `Accept` header advertises it and webp is in `formats`.
    #[serde(default)]
    pub prefer_webp_when_accepted: bool,
    /// `Cache-Control: max-age=...` value on tile responses.
    #[serde(default = "default_tile_max_age")]
    pub tile_cache_max_age_seconds: u64,
    /// `Cache-Control: max-age=...` value on metadata responses.
    #[serde(default = "default_metadata_max_age")]
    pub metadata_cache_max_age_seconds: u64,
}

fn default_tile_max_age() -> u64 {
    3600
}

fn default_metadata_max_age() -> u64 {
    300
}

/// OGC API - Maps endpoint configuration. Modern dynamic-viewport sibling of
/// WMS GetMap; shares the `RenderPlan` path but exposes the OGC API request
/// shape with independent format / dimension / cache toggles.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OgcMapsConfig {
    /// Whether the endpoint is mounted.
    pub enabled: bool,
    /// Supported MIME formats.
    #[serde(default)]
    pub formats: Vec<String>,
    /// MIME format used when a request omits `f=`. Must also appear in
    /// `formats` when set.
    #[serde(default)]
    pub default_format: Option<String>,
    /// When true and a request omits `f=`, the edge negotiates `image/webp`
    /// whenever the `Accept` header advertises it and webp is in `formats`.
    #[serde(default)]
    pub prefer_webp_when_accepted: bool,
    /// Maximum width or height in pixels per request. Adapter default applies
    /// when unset.
    #[serde(default)]
    pub max_image_dimension: Option<u32>,
    /// Maximum `width * height` per request. Adapter default applies when
    /// unset.
    #[serde(default)]
    pub max_pixels: Option<u64>,
    /// Maximum number of collections per dataset map request. None = unlimited.
    /// Mirrors `WmsConfig::max_layers` semantics for the
    /// `GET /ogc/maps/map?collections=a,b,c` dataset endpoint.
    #[serde(default)]
    pub max_collections: Option<u32>,
    /// `Cache-Control: max-age=...` value on map image responses.
    #[serde(default = "default_tile_max_age")]
    pub map_cache_max_age_seconds: u64,
    /// `Cache-Control: max-age=...` value on metadata responses.
    #[serde(default = "default_metadata_max_age")]
    pub metadata_cache_max_age_seconds: u64,
}

/// OGC API - Styles endpoint configuration. Exposes `Config.styles` as
/// discoverable resources; render paths are unaffected (styles drive layer
/// classes, not their own endpoints).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OgcStylesConfig {
    /// Whether the endpoint is mounted.
    pub enabled: bool,
    /// Allowlist of style ids surfaced to clients. Empty = expose every style
    /// defined in `Config.styles`.
    #[serde(default)]
    pub exposed_styles: Vec<String>,
    /// `Cache-Control: max-age=...` value on metadata responses (the only
    /// response kind this protocol serves).
    #[serde(default = "default_metadata_max_age")]
    pub metadata_cache_max_age_seconds: u64,
}

/// Final tile cache configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TileCacheConfig {
    /// Whether the tile cache is enabled.
    pub enabled: bool,
    /// Cache directory.
    pub path: String,
    /// Max disk size (unit-suffixed).
    pub max_size: String,
}

impl TileCacheConfig {
    /// Resolve `max_size` to bytes.
    pub fn max_size_bytes(&self) -> Result<u64, ConfigError> {
        units::parse_bytes(&self.max_size)
    }
}

/// XML namespace declaration for qualifying WFS FeatureType names.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NamespaceConfig {
    /// Namespace prefix that qualifies FeatureType names (e.g. `ex` in `ex:Roads`).
    pub prefix: String,
    /// Namespace URI bound to `prefix` in capabilities / DescribeFeatureType.
    pub uri: String,
}

/// WFS 2.0 endpoint configuration. Vector feature delivery via the legacy
/// XML/KVP OWS protocol; peer of `OgcFeaturesConfig` which exposes the same
/// features over the modern JSON/REST OGC API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WfsConfig {
    /// Whether the endpoint is mounted.
    #[serde(default)]
    pub enabled: bool,
    /// Supported WFS versions.
    #[serde(default = "default_wfs_versions")]
    pub versions: Vec<String>,
    /// Supported MIME formats.
    #[serde(default = "default_wfs_formats")]
    pub formats: Vec<String>,
    /// MIME format used when a request omits `outputFormat=`. Must also appear
    /// in `formats` when set.
    #[serde(default)]
    pub default_format: Option<String>,
    /// Hard upper bound on features returned in a single response; requests
    /// asking for more are clamped down at the protocol edge.
    #[serde(default = "default_max_features")]
    pub max_features: u32,
    /// Default count when a request omits `count=`.
    #[serde(default = "default_count_default")]
    pub count_default: u32,
    /// Additional declared CRS surfaced in capabilities beyond the binding's
    /// native CRS. Empty = native-only.
    #[serde(default)]
    pub declared_crs: Vec<String>,
    /// Optional XML namespace used to qualify FeatureType names in WFS responses.
    #[serde(default)]
    pub default_namespace: Option<NamespaceConfig>,
}

/// OGC API - Features endpoint configuration. Modern JSON/REST sibling of
/// `WfsConfig`; coexists indefinitely so both protocols share the same
/// `FeatureSource` but expose independent toggles.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OgcFeaturesConfig {
    /// Whether the endpoint is mounted.
    #[serde(default)]
    pub enabled: bool,
    /// Supported MIME formats.
    #[serde(default = "default_ogc_features_formats")]
    pub formats: Vec<String>,
    /// MIME format used when a request omits `f=`. Must also appear in
    /// `formats` when set.
    #[serde(default)]
    pub default_format: Option<String>,
    /// Hard upper bound on features returned in a single response.
    #[serde(default = "default_max_features")]
    pub max_features: u32,
    /// Default count when a request omits `limit=`.
    #[serde(default = "default_count_default")]
    pub count_default: u32,
    /// Additional declared CRS surfaced on collections beyond the binding's
    /// native CRS. Empty = native-only.
    #[serde(default)]
    pub declared_crs: Vec<String>,
    /// `Cache-Control: max-age=...` value on landing / collections /
    /// conformance responses.
    #[serde(default = "default_features_metadata_max_age")]
    pub metadata_cache_max_age_seconds: u32,
    /// `Cache-Control: max-age=...` value on items responses.
    #[serde(default = "default_features_items_max_age")]
    pub items_cache_max_age_seconds: u32,
    /// Toggle for the HTML representation (Features Part 1 HTML conformance).
    #[serde(default = "default_true")]
    pub html: bool,
    // extra COUNT(*) per /items request; off by default
    #[serde(default)]
    pub count_matched: bool,
}

fn default_wfs_versions() -> Vec<String> {
    vec!["2.0.0".to_owned()]
}

fn default_wfs_formats() -> Vec<String> {
    vec![
        "application/geo+json".to_owned(),
        "application/gml+xml;version=3.2".to_owned(),
    ]
}

fn default_ogc_features_formats() -> Vec<String> {
    vec![
        "application/geo+json".to_owned(),
        "application/gml+xml;version=3.2".to_owned(),
        "text/html".to_owned(),
    ]
}

fn default_max_features() -> u32 {
    10_000
}

fn default_count_default() -> u32 {
    1_000
}

fn default_features_metadata_max_age() -> u32 {
    300
}

fn default_features_items_max_age() -> u32 {
    60
}

fn default_true() -> bool {
    true
}

impl Default for WfsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            versions: default_wfs_versions(),
            formats: default_wfs_formats(),
            default_format: None,
            max_features: default_max_features(),
            count_default: default_count_default(),
            declared_crs: Vec::new(),
            default_namespace: None,
        }
    }
}

impl Default for OgcFeaturesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            formats: default_ogc_features_formats(),
            default_format: None,
            max_features: default_max_features(),
            count_default: default_count_default(),
            declared_crs: Vec::new(),
            metadata_cache_max_age_seconds: default_features_metadata_max_age(),
            items_cache_max_age_seconds: default_features_items_max_age(),
            html: true,
            count_matched: false,
        }
    }
}

impl WfsConfig {
    /// Distil a `WfsConfig` from a full service `Config`. Returns the
    /// configured block verbatim, or `Default` when the interface is unset.
    #[must_use]
    pub fn from_config(cfg: &super::Config) -> Self {
        cfg.interfaces.wfs.clone()
    }

    /// Cross-cutting WFS checks beyond serde: a configured `default_namespace`
    /// must carry both a non-empty prefix and uri.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(ns) = &self.default_namespace {
            if ns.prefix.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "interfaces.wfs.default_namespace.prefix must not be empty".into(),
                ));
            }
            if ns.uri.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "interfaces.wfs.default_namespace.uri must not be empty".into(),
                ));
            }
        }
        Ok(())
    }
}

impl OgcFeaturesConfig {
    /// Distil an `OgcFeaturesConfig` from a full service `Config`. Returns the
    /// configured block verbatim, or `Default` when the interface is unset.
    #[must_use]
    pub fn from_config(cfg: &super::Config) -> Self {
        cfg.interfaces.ogc_features.clone()
    }
}

#[cfg(test)]
mod tests;
