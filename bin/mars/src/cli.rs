//! clap-facing CLI surface for the `mars` binary.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    name = "mars",
    version,
    about = "MARS - Map Artifact Rendering Service",
    long_about = None,
    // top-level args (--mode, --config) are mutually exclusive with the
    // tooling subcommands. clap enforces this at parse time so renames or
    // new subcommands can't drift away from the constraint.
    args_conflicts_with_subcommands = true,
)]
pub(crate) struct Cli {
    /// Service operation mode. Required for service operation; mutually
    /// exclusive with subcommands.
    #[arg(long, value_enum)]
    pub(crate) mode: Option<Mode>,

    /// Path to the service configuration file.
    #[arg(long, default_value = "/etc/mars/mars.yaml")]
    pub(crate) config: PathBuf,

    /// Operational tooling. Mutually exclusive with `--mode`.
    #[command(subcommand)]
    pub(crate) tool: Option<Tool>,
}

/// Parsed `--bbox minx,miny,maxx,maxy` value in the TMS CRS.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BboxArg {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

/// Parsed `--zoom z0-z1` or `--zoom z` value; inclusive on both ends.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ZoomRange {
    pub lo: u32,
    pub hi: u32,
}

fn parse_bbox(raw: &str) -> Result<BboxArg, String> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(format!(
            "expected `minx,miny,maxx,maxy`, got {} component(s)",
            parts.len()
        ));
    }
    let parse =
        |i: usize, name: &str| -> Result<f64, String> { parts[i].parse::<f64>().map_err(|e| format!("{name}: {e}")) };
    let min_x = parse(0, "minx")?;
    let min_y = parse(1, "miny")?;
    let max_x = parse(2, "maxx")?;
    let max_y = parse(3, "maxy")?;
    if min_x >= max_x {
        return Err(format!("minx ({min_x}) must be < maxx ({max_x})"));
    }
    if min_y >= max_y {
        return Err(format!("miny ({min_y}) must be < maxy ({max_y})"));
    }
    Ok(BboxArg {
        min_x,
        min_y,
        max_x,
        max_y,
    })
}

fn parse_zoom_range(raw: &str) -> Result<ZoomRange, String> {
    let (lo, hi) = match raw.split_once('-') {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (raw.trim(), raw.trim()),
    };
    let lo: u32 = lo.parse().map_err(|e| format!("zoom lo: {e}"))?;
    let hi: u32 = hi.parse().map_err(|e| format!("zoom hi: {e}"))?;
    if lo > hi {
        return Err(format!("zoom lo ({lo}) must be <= hi ({hi})"));
    }
    Ok(ZoomRange { lo, hi })
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum Mode {
    /// Serve WMS / WMTS / health / metrics. Stateless. Multiple replicas allowed.
    Runtime,
    /// Subscribe to the source change feed, build artifacts, publish manifests.
    /// Singleton per service.
    Compiler,
    /// Both compiler and runtime in one process. Dev / tiny deployments only.
    AllInOne,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Tool {
    /// Validate a configuration file. Accepts a `.yaml` / `.yml` document, a
    /// `.cue` file, or a CUE module directory. When `--deployment` is given,
    /// the primary path is a CUE `RenderDefinition` module and the deployment
    /// path supplies the `Deployment` half; both are composed before
    /// validation (mirrors the operator's compose step).
    Validate {
        /// Path to the configuration file or CUE module directory.
        path: PathBuf,
        /// Optional CUE `Deployment` module composed with `path` (which is
        /// then interpreted as a `RenderDefinition`).
        #[arg(long)]
        deployment: Option<PathBuf>,
    },
    /// Inspect a `.mars` artifact: footer, sections, hashes, bbox, schema.
    Inspect {
        /// Path to the artifact file.
        path: PathBuf,
    },
    /// Perform an HTTP health check against a URL.
    /// Exits 0 on 2xx, 1 otherwise. Used by container health probes.
    Healthcheck {
        /// URL to GET.
        #[arg(long)]
        url: String,
    },
    /// Idempotently provision the postgres catalog objects MARS needs (role,
    /// grants, publication, slot). Reads names + schemas from the config file.
    Setup {
        /// Path to the configuration file.
        #[arg(long)]
        config: PathBuf,
        /// libpq DSN for an admin connection (CREATE ROLE / CREATE PUBLICATION
        /// / pg_create_logical_replication_slot privileges).
        #[arg(long, env = "MARS_ADMIN_DSN")]
        admin_dsn: String,
        /// Password to set on the runtime role.
        #[arg(long, env = "MARS_RUNTIME_PASSWORD")]
        runtime_password: String,
        /// Print the SQL that would be executed and exit without connecting.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// Pre-render a tile pyramid for a layer to a slippy-map directory.
    ///
    /// Iterates the chosen TMS over `--bbox` and `--zoom` and writes
    /// `<out>/<z>/<x>/<y>.png` for each tile. v1 emits PNGs only; MBTiles /
    /// PMTiles sinks are out of scope and live behind the planned sink ports.
    SeedTiles {
        /// Path to the service configuration file.
        #[arg(long)]
        config: PathBuf,
        /// Layer name to render. Must be declared in the config.
        #[arg(long)]
        layer: String,
        /// Tile matrix set id from `tile_matrix_sets:` in the config.
        #[arg(long)]
        tms: String,
        /// Geographic extent to seed, in the TMS CRS, as `minx,miny,maxx,maxy`.
        #[arg(long, value_parser = parse_bbox)]
        bbox: BboxArg,
        /// Inclusive zoom range `z0-z1` or a single `z`. Levels must exist in
        /// the named TMS.
        #[arg(long, value_parser = parse_zoom_range)]
        zoom: ZoomRange,
        /// Output directory; created if missing.
        #[arg(long)]
        out: PathBuf,
        /// Maximum tiles rendered in parallel. Defaults to half the available
        /// parallelism (min 1).
        #[arg(long)]
        concurrency: Option<usize>,
    },
    /// Run the configured `tile_export` jobs: pre-render each job's pyramid
    /// and stream the tiles into its single-file sink (MBTiles / PMTiles).
    ///
    /// Requires a published manifest (run the compiler first). Absent any
    /// `tile_export:` block in the config this is an error, not a silent no-op.
    TileExport {
        /// Path to the service configuration file.
        #[arg(long)]
        config: PathBuf,
        /// Maximum tiles rendered in parallel. Defaults to half the available
        /// parallelism (min 1).
        #[arg(long)]
        concurrency: Option<usize>,
    },
    /// Inverse of `setup`. Each drop is opt-in.
    Teardown {
        /// Path to the configuration file.
        #[arg(long)]
        config: PathBuf,
        #[arg(long, env = "MARS_ADMIN_DSN")]
        admin_dsn: String,
        /// Drop the replication slot.
        #[arg(long, default_value_t = false)]
        drop_slot: bool,
        /// Drop the publication.
        #[arg(long, default_value_t = false)]
        drop_publication: bool,
        /// Drop the runtime role.
        #[arg(long, default_value_t = false)]
        drop_role: bool,
        /// Print the SQL that would be executed and exit without connecting.
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
}
