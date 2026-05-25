use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::units;

/// PNG encoder preset. `fast` keeps fdeflate's ultra-fast path paired with
/// the upstream adaptive filter heuristic - sub-millisecond encode for
/// typical tile sizes. `balanced` and `compact` switch to `Filter::NoFilter`
/// (which the adaptive heuristic cannot select but is optimal for
/// vector-rendered map content) and crank deflate, trading encode CPU
/// for noticeably smaller payloads. Choose `balanced` or `compact` when
/// CDN egress dominates the cost profile.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Compression {
    /// FdeflateUltraFast + adaptive filter. Lowest encode latency.
    #[default]
    Fast,
    /// Deflate level 6 + `NoFilter`. Smaller payloads, higher encode CPU.
    Balanced,
    /// Deflate level 9 + `NoFilter`. Smallest payloads, highest encode CPU.
    Compact,
}

/// Renderer / encoder configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Render {
    /// JPEG quality, 1-100. Defaults to 85.
    #[serde(default = "default_jpeg_quality")]
    pub jpeg_quality: u8,
    /// Total in-flight raw-pixmap memory budget across all concurrent renders,
    /// expressed as a unit-suffixed byte literal (`512MiB`). The runtime
    /// converts to a permit count of pixels (bytes / 4) and a render reserves
    /// `width * height` permits for its lifetime. When unset, the runtime
    /// self-sizes against the active cgroup memory limit: 40% of the limit
    /// minus a 256 MiB reservation. Outside a cgroup the fallback is 512 MiB.
    #[serde(default)]
    pub pixel_budget: Option<String>,
    /// PNG encoder preset. `fast` (default) prioritises encode latency;
    /// `balanced` and `compact` trade higher encode CPU for noticeably
    /// smaller payloads.
    #[serde(default)]
    pub compression: Compression,
    /// Maximum number of page artifacts fetched concurrently per layer
    /// during a single render. The render and GFI paths preserve page-key
    /// order across the fetch fan-out, so this caps in-flight store /
    /// cache pressure without affecting determinism. Must be `>= 1`.
    #[serde(default = "default_page_fetch_concurrency")]
    pub page_fetch_concurrency: usize,
    /// CPU thread pool size for paint. Runs on a dedicated rayon pool so the
    /// tokio async workers stay free for I/O while the rasteriser is busy.
    /// `0` (the default) self-sizes via `std::thread::available_parallelism()`.
    #[serde(default)]
    pub render_pool_size: usize,
    /// CPU thread pool size for encode. Partitioned from `render_pool_size`
    /// so a slow PNG / WebP encode does not starve paint workers under load.
    /// `0` (the default) auto-sizes to `max(1, available_parallelism() / 2)`
    /// clamped to 4 threads.
    #[serde(default)]
    pub encode_pool_size: usize,
    /// HTTP client knobs for XYZ raster sources. One client is shared across
    /// every XYZ-backed raster collection in the process.
    #[serde(default)]
    pub xyz_client: XyzClient,
    /// Object-store client knobs for COG raster sources. One adapter is
    /// shared across every COG-backed raster collection in the process.
    #[serde(default)]
    pub cog_client: CogClient,
    /// Object-store client knobs for PMTiles raster sources. One adapter is
    /// shared across every PMTiles-backed raster collection in the process.
    #[serde(default)]
    pub pmtiles_client: PmtilesClient,
}

/// HTTP client configuration for the XYZ raster source adapter. The adapter
/// itself imposes no defaults; the bin's composition root reads these values
/// and feeds them into the `reqwest::ClientBuilder`. Durations are humantime
/// strings (`"30s"`, `"1min"`); the empty string falls back to the default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct XyzClient {
    /// End-to-end request timeout (sent -> body received). Defaults to `30s`.
    #[serde(default = "default_xyz_timeout")]
    pub timeout: String,
    /// TCP / TLS connect timeout. Defaults to `10s`.
    #[serde(default = "default_xyz_connect_timeout")]
    pub connect_timeout: String,
    /// User-Agent header sent on every tile request. Public XYZ servers (OSM,
    /// Stadia, ...) typically require an identifying UA and may 429 / 403 a
    /// missing one. Defaults to `"mars-tile-fetcher/<crate-version>"`.
    #[serde(default = "default_xyz_user_agent")]
    pub user_agent: String,
}

impl Default for XyzClient {
    fn default() -> Self {
        Self {
            timeout: default_xyz_timeout(),
            connect_timeout: default_xyz_connect_timeout(),
            user_agent: default_xyz_user_agent(),
        }
    }
}

impl XyzClient {
    /// Resolve `timeout` to a `Duration`.
    pub fn timeout(&self) -> Result<Duration, ConfigError> {
        units::parse_duration(&self.timeout)
    }

    /// Resolve `connect_timeout` to a `Duration`.
    pub fn connect_timeout(&self) -> Result<Duration, ConfigError> {
        units::parse_duration(&self.connect_timeout)
    }
}

/// Configuration knobs for the COG raster source adapter. COG locators are
/// usually `s3://` / `gs://` / `https://` and need no extra knobs; this
/// struct exists to surface the `allow_http` opt-in for plain `http://`
/// upstreams, mirroring the `vectorfile.allow_http` precedent on the
/// vector-file source.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CogClient {
    /// Allow plain `http://` COG locators (no TLS). Defaults to false; only
    /// set to true if the operator explicitly intends to fetch tiles over
    /// an unencrypted channel.
    #[serde(default)]
    pub allow_http: bool,
}

/// Configuration knobs for the PMTiles raster source adapter. Mirrors the
/// `cog_client` shape — PMTiles locators are usually `s3://` / `gs://` /
/// `https://` and need no extra knobs; this struct exists to surface the
/// `allow_http` opt-in for plain `http://` upstreams.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PmtilesClient {
    /// Allow plain `http://` PMTiles locators (no TLS). Defaults to false;
    /// only set to true if the operator explicitly intends to fetch tiles
    /// over an unencrypted channel.
    #[serde(default)]
    pub allow_http: bool,
}

impl Default for Render {
    fn default() -> Self {
        Self {
            jpeg_quality: default_jpeg_quality(),
            pixel_budget: None,
            compression: Compression::default(),
            page_fetch_concurrency: default_page_fetch_concurrency(),
            render_pool_size: 0,
            encode_pool_size: 0,
            xyz_client: XyzClient::default(),
            cog_client: CogClient::default(),
            pmtiles_client: PmtilesClient::default(),
        }
    }
}

impl Render {
    /// Resolve `pixel_budget` to a permit count (raw pixels) when explicitly
    /// set. Saturates at `u32::MAX`. `None` means defer to cgroup auto-sizing.
    pub fn pixel_budget_permits(&self) -> Result<Option<u32>, ConfigError> {
        self.pixel_budget
            .as_deref()
            .map(|s| {
                let pixels = units::parse_bytes(s)? / 4;
                Ok(u32::try_from(pixels).unwrap_or(u32::MAX))
            })
            .transpose()
    }
}

fn default_jpeg_quality() -> u8 {
    85
}

fn default_page_fetch_concurrency() -> usize {
    16
}

fn default_xyz_timeout() -> String {
    "30s".to_owned()
}

fn default_xyz_connect_timeout() -> String {
    "10s".to_owned()
}

fn default_xyz_user_agent() -> String {
    concat!("mars-tile-fetcher/", env!("CARGO_PKG_VERSION")).to_owned()
}
