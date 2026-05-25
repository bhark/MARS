//! mars-bench: Stage 1 driver. brings up the OSM parity stack, compiles a
//! snapshot, builds the runtime in-process, fires N renders per case, and
//! dumps a per-stage breakdown CSV plus the raw `/metrics`-equivalent text.
//!
//! the per-stage histograms (`mars_render_stage_seconds{stage}`) are
//! populated by mars-runtime regardless of whether render is driven over
//! HTTP or in-process; Stage 1 takes the in-process path to avoid hauling
//! in a TCP server + reqwest just for this attribution.
//!
//! output: `.local/bench/stage1/breakdown.csv` + `.local/bench/stage1/metrics.txt`.
//!
//! HTTP-level timing (keep-alive vs fresh TLS, connect cost) is Stage 4.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(all(feature = "mimalloc-allocator", feature = "jemalloc-allocator"))]
compile_error!("features `mimalloc-allocator` and `jemalloc-allocator` are mutually exclusive");

#[cfg(feature = "mimalloc-allocator")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "jemalloc-allocator")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use mars_bin_shared::build_stylesheet;
use mars_compiler::{Compiler, Deps as CompilerDeps, SourceRegistry};
use mars_config::{Config, config_dir};
use mars_render::{TinySkiaEncoder, TinySkiaRenderer};
use mars_render_port::{Canvas, DrawOp};
use mars_render_plan::{PerRequestOverrides, RenderPlan};
use mars_runtime::{Deps as RuntimeDeps, RasterSourceRegistry, Runtime, RuntimeState};
use mars_source_postgres::{PgConfig, PgSource};
use mars_store::ManifestStore;
use mars_store_fs::{FsCache, FsPublisher, FsStore};
use mars_types::{Bbox, CrsCode, ImageFormat, LayerId};
use rand::distr::{Alphanumeric, SampleString};
use tempfile::TempDir;
use testcontainers::{
    GenericImage, ImageExt,
    core::{AccessMode, IntoContainerPort, Mount, WaitFor},
    runners::AsyncRunner,
};
use tokio_postgres::NoTls;
use tokio_util::sync::CancellationToken;

mod compare;
mod report;

#[derive(Parser, Debug)]
#[command(version, about = "MARS perf-attribution driver", long_about = None)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// drive the in-process render pipeline and dump per-stage histograms.
    Bench(BenchArgs),
    /// diff two summary.json files; non-zero exit on render_total p95 regression.
    Compare(compare::CompareArgs),
}

#[derive(clap::Args, Debug)]
struct BenchArgs {
    /// number of timed render iterations per case at each concurrency level.
    /// each iteration populates the per-stage histograms; bigger N tightens
    /// percentile estimates.
    #[arg(long, default_value_t = 50)]
    samples: usize,
    /// number of untimed warmup iterations per case before sampling starts.
    /// excluded from the histograms so cold-mmap reads do not skew p50.
    #[arg(long, default_value_t = 5)]
    warmup: usize,
    /// concurrency levels to sweep, comma-separated (e.g. `1,4,16,64`). at
    /// each level the driver issues `samples` requests with that many
    /// in-flight at once, and emits an rps + p50/p95/p99 row. when the
    /// list has one entry the output matches Stage 1.
    #[arg(long, default_value = "1", value_delimiter = ',')]
    concurrency: Vec<usize>,
    /// output directory; the driver writes `breakdown.csv`, `metrics.txt`,
    /// and (when `concurrency` has >1 entry) `concurrency.csv`.
    #[arg(long, default_value = ".local/bench/stage1")]
    out_dir: PathBuf,
    /// pipeline shape per sample iteration. `full` runs fetch+decode+paint+
    /// encode for every render (default; matches the in-process Runtime
    /// path); `renderer-only` captures the assembled DrawOp stream from one
    /// warmup render per case and replays paint+encode against the captured
    /// stream for every sample. iteration loops on the renderer + encoder
    /// stay fast (no postgres / no decode) so Tier 1 / Tier 2 perf work can
    /// reuse a single bench process across many runs.
    #[arg(long, value_enum, default_value_t = BenchMode::Full)]
    bench_mode: BenchMode,
    /// optional path to emit a structured per-stage / per-case summary JSON.
    /// drives the PR perf gate (T5.2): the previous baseline lives as a CI
    /// artifact; `mars-bench compare` diffs render_total_p95 and fails on
    /// >10% regression.
    #[arg(long)]
    summary_json: Option<PathBuf>,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum BenchMode {
    /// full per-iteration pipeline: fetch + decode + paint + encode.
    Full,
    /// replay captured ops through paint + encode only.
    RendererOnly,
}

const ALL_LAYERS: &[&str] = &[
    "landuse",
    "water",
    "waterways",
    "roads_minor",
    "roads_major",
    "buildings",
    "boundary",
    "places",
];

struct Case {
    name: &'static str,
    plan: RenderPlan,
}

/// captured workload for `--bench-mode renderer-only`. holds the assembled
/// `Vec<DrawOp>` so the sample loop can paint+encode without rerunning the
/// fetch+decode stages. ops are `Arc`-shared across concurrent samples.
struct Captured {
    name: &'static str,
    plan: RenderPlan,
    canvas: Canvas,
    ops: Arc<Vec<DrawOp>>,
}

fn cases() -> Vec<Case> {
    let crs_3857 = || CrsCode::new("EPSG:3857");
    let scale_m = mars_render_plan::OGC_STANDARDIZED_PIXEL_SIZE_M;
    let layers = |names: &[&str]| names.iter().map(|n| LayerId::new(*n)).collect::<Vec<_>>();

    vec![
        // mid-zoom all-layers render. closest analogue to REPORT_NOCOMMIT.md
        // detail-coast: multiple layers + page intersection in the working set.
        Case {
            name: "mid-vaduz-3857-1024",
            plan: RenderPlan {
                layers: layers(ALL_LAYERS),
                bbox: Bbox::new(1_057_000.0, 5_958_000.0, 1_063_000.0, 5_964_000.0),
                width: 1024,
                height: 1024,
                crs: crs_3857(),
                format: ImageFormat::Png,
                scale_pixel_size_m: scale_m,
                overrides: PerRequestOverrides::default(),
            },
        },
        // overview all-layers. closest analogue to continental-dk: wide bbox,
        // many pages, low feature density per pixel.
        Case {
            name: "overview-3857-512",
            plan: RenderPlan {
                layers: layers(ALL_LAYERS),
                bbox: Bbox::new(1_040_000.0, 5_930_000.0, 1_090_000.0, 6_000_000.0),
                width: 512,
                height: 512,
                crs: crs_3857(),
                format: ImageFormat::Png,
                scale_pixel_size_m: scale_m,
                overrides: PerRequestOverrides::default(),
            },
        },
        // single-layer detail. isolates layers with heavy line geometry.
        Case {
            name: "detail-vaduz-roads-only-512",
            plan: RenderPlan {
                layers: layers(&["roads_major", "roads_minor"]),
                bbox: Bbox::new(1_059_400.0, 5_960_400.0, 1_060_600.0, 5_961_600.0),
                width: 512,
                height: 512,
                crs: crs_3857(),
                format: ImageFormat::Png,
                scale_pixel_size_m: scale_m,
                overrides: PerRequestOverrides::default(),
            },
        },
    ]
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../parity/fixtures/osm")
}

fn dump_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/parity-fixtures/osm-parity.sql.gz")
        .canonicalize()
        .unwrap_or_else(|_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/parity-fixtures/osm-parity.sql.gz")
        })
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Compare(args) => {
            // sync path: no runtime / no postgres / no docker. exit code mirrors
            // the legacy gate contract (0=pass, 1=regression, 2=invalid input).
            let outcome = compare::run(&args, std::io::stderr());
            std::process::exit(outcome.exit_code());
        }
        Command::Bench(args) => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(mars_observability::tokio_worker_threads())
                .enable_all()
                .build()?;
            rt.block_on(async_bench(args))
        }
    }
}

async fn async_bench(args: BenchArgs) -> Result<()> {
    let fixture = fixture_dir();
    let dump = dump_path();
    if !dump.exists() {
        return Err(anyhow::anyhow!(
            "osm-parity dump missing at {}\nrun `scripts/run-parity.sh` (auto-fetches) or \
             `tests/parity/scripts/fetch-fixture.sh` first; see {}/README.md.",
            dump.display(),
            fixture.display()
        ));
    }

    let (runtime, _container, _store_dir, _cache_dir, _cfg_dir) = bring_up(&fixture, &dump).await?;
    let runtime = Arc::new(runtime);

    // resolve outputs early so a permissions / mkdir failure surfaces before
    // the workload runs.
    std::fs::create_dir_all(&args.out_dir).with_context(|| format!("create out dir {}", args.out_dir.display()))?;
    let breakdown_path = args.out_dir.join("breakdown.csv");
    let metrics_path = args.out_dir.join("metrics.txt");
    let concurrency_path = args.out_dir.join("concurrency.csv");

    let cases = cases();
    let levels = if args.concurrency.is_empty() {
        vec![1]
    } else {
        args.concurrency.clone()
    };
    eprintln!(
        "mars-bench: mode={:?} {} cases x ({} warmup + {} samples) at concurrency {:?}",
        args.bench_mode,
        cases.len(),
        args.warmup,
        args.samples,
        levels,
    );

    // warmup populates page-cache + working-set; in renderer-only mode the
    // first warmup iteration also captures the ops stream so the sample loop
    // can replay paint+encode without re-running fetch+decode.
    let captures: Option<Vec<Captured>> = match args.bench_mode {
        BenchMode::Full => {
            for case in &cases {
                for _ in 0..args.warmup {
                    runtime
                        .render(&case.plan)
                        .await
                        .with_context(|| format!("warmup render case {}", case.name))?;
                }
            }
            None
        }
        BenchMode::RendererOnly => {
            let mut caps = Vec::with_capacity(cases.len());
            for case in &cases {
                let (_bytes, canvas, ops) = runtime
                    .render_capture(&case.plan)
                    .await
                    .with_context(|| format!("capture case {}", case.name))?;
                eprintln!(
                    "mars-bench: captured case {} ({} ops, {}x{}, format={:?})",
                    case.name, ops.len(), canvas.width, canvas.height, case.plan.format,
                );
                // remaining warmup iterations replay the captured stream so
                // first-touch renderer state (font cache, image LUT) is hot
                // before the sample loop, mirroring the full-mode warmup shape.
                for _ in 1..args.warmup {
                    mars_runtime::bench_internals::paint_and_encode(
                        runtime.deps(),
                        canvas,
                        &ops,
                        case.plan.format,
                    )
                    .with_context(|| format!("warmup replay case {}", case.name))?;
                }
                caps.push(Captured {
                    name: case.name,
                    plan: case.plan.clone(),
                    canvas,
                    ops: Arc::new(ops),
                });
            }
            Some(caps)
        }
    };

    // collect one breakdown per concurrency level plus the global aggregate at
    // the end. `concurrency.csv` rolls up render_total per level so a reader
    // can spot superlinear p95 growth without diffing histograms manually.
    let mut concurrency_rows = Vec::new();
    let mut final_metrics = String::new();
    for &c in &levels {
        let baseline = runtime
            .deps()
            .metrics
            .encode_text()
            .context("encode baseline metrics")?;
        let wall_start = std::time::Instant::now();
        match &captures {
            None => run_concurrent(&runtime, &cases, args.samples, c).await?,
            Some(caps) => run_concurrent_replay(&runtime, caps, args.samples, c).await?,
        }
        let wall = wall_start.elapsed();
        let after = runtime.deps().metrics.encode_text().context("encode level metrics")?;
        let report = report::compute_breakdown(&baseline, &after)?;
        let total_requests = cases.len() * args.samples;
        let rps = total_requests as f64 / wall.as_secs_f64();
        eprintln!(
            "mars-bench: concurrency={c} wall={:.3}s rps={:.1}\n{}",
            wall.as_secs_f64(),
            rps,
            report.summary_table()
        );
        if c == levels[0] {
            report.write_csv(&breakdown_path)?;
            eprintln!("mars-bench: wrote {}", breakdown_path.display());
        }
        concurrency_rows.push((c, total_requests, wall, rps, report));
        final_metrics = after;
    }

    std::fs::write(&metrics_path, &final_metrics).with_context(|| format!("write {}", metrics_path.display()))?;
    eprintln!("mars-bench: wrote {}", metrics_path.display());

    if levels.len() > 1 {
        write_concurrency_csv(&concurrency_path, &concurrency_rows)?;
        eprintln!("mars-bench: wrote {}", concurrency_path.display());
    }

    let summary_path = args.summary_json.clone().unwrap_or_else(|| args.out_dir.join("summary.json"));
    if let Some((_c, _n, _wall, _rps, report)) = concurrency_rows.last() {
        write_summary_json(
            &summary_path,
            args.bench_mode,
            args.samples,
            args.warmup,
            *levels.last().expect("non-empty levels"),
            report,
        )?;
        eprintln!("mars-bench: wrote {}", summary_path.display());
    }

    Ok(())
}

#[derive(serde::Serialize)]
struct StageReport {
    aggregate: report::StageSummary,
    per_case: std::collections::BTreeMap<String, report::StageSummary>,
}

#[derive(serde::Serialize)]
struct BenchSummary {
    bench_mode: &'static str,
    samples: usize,
    warmup: usize,
    concurrency: usize,
    git_sha: Option<String>,
    stages: std::collections::BTreeMap<&'static str, StageReport>,
}

/// emit a structured per-stage / per-case summary at `path`. drives the PR
/// perf gate (T5.2): `mars-bench compare` reads two of these and fails on a
/// >10% render_total_p95 regression.
fn write_summary_json(
    path: &Path,
    bench_mode: BenchMode,
    samples: usize,
    warmup: usize,
    concurrency: usize,
    report: &report::Breakdown,
) -> Result<()> {
    // encode no longer rides on render_stage_seconds; it has its own
    // histogram (mars_render_encode_seconds, format-labelled). bench summary
    // skips it for now - render_total is the latency signal we compare on.
    let stage_keys: &[&'static str] = &[
        mars_observability::render_stage::PARSE,
        mars_observability::render_stage::FETCH,
        mars_observability::render_stage::DECODE,
        mars_observability::render_stage::COLLIDE,
        mars_observability::render_stage::PAINT,
        mars_observability::render_stage::RENDER_TOTAL,
    ];
    let mut stages = std::collections::BTreeMap::new();
    for stage in stage_keys {
        let agg = report.stage_summary(stage);
        if agg.count == 0 {
            continue;
        }
        stages.insert(
            *stage,
            StageReport {
                aggregate: agg,
                per_case: report.case_summaries(stage),
            },
        );
    }
    let summary = BenchSummary {
        bench_mode: match bench_mode {
            BenchMode::Full => "full",
            BenchMode::RendererOnly => "renderer-only",
        },
        samples,
        warmup,
        concurrency,
        git_sha: std::env::var("GITHUB_SHA").ok().filter(|s| !s.is_empty()),
        stages,
    };
    let text = serde_json::to_string_pretty(&summary).context("serialize summary")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

async fn run_concurrent(runtime: &Arc<Runtime>, cases: &[Case], samples: usize, concurrency: usize) -> Result<()> {
    use tokio::sync::Semaphore;
    let sem = Arc::new(Semaphore::new(concurrency.max(1)));
    let mut handles = Vec::with_capacity(cases.len() * samples);
    // round-robin across cases so each concurrency wave touches all of them.
    // the alternative (per-case batches) would over-warm one case's working
    // set before moving to the next and hide cross-case contention.
    for i in 0..samples {
        for case in cases {
            let permit = sem.clone().acquire_owned().await.expect("semaphore");
            let runtime = runtime.clone();
            let plan = case.plan.clone();
            let name = case.name;
            let idx = i;
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                // tag the render with the case so per-stage histograms
                // carry a `case` label under the `bench` feature.
                mars_observability::bench_case::scope(name.to_owned(), async move {
                    runtime
                        .render(&plan)
                        .await
                        .with_context(|| format!("render case {name} iter {idx}"))
                })
                .await
            }));
        }
    }
    for h in handles {
        h.await.context("join")??;
    }
    Ok(())
}

/// renderer-only sample loop: replay each captured ops stream through
/// paint+encode. observes RENDER_TOTAL itself so the breakdown CSV still
/// produces a render_total row; in this mode it covers paint+encode only.
async fn run_concurrent_replay(
    runtime: &Arc<Runtime>,
    captures: &[Captured],
    samples: usize,
    concurrency: usize,
) -> Result<()> {
    use tokio::sync::Semaphore;
    let sem = Arc::new(Semaphore::new(concurrency.max(1)));
    let mut handles = Vec::with_capacity(captures.len() * samples);
    for i in 0..samples {
        for cap in captures {
            let permit = sem.clone().acquire_owned().await.expect("semaphore");
            let runtime = runtime.clone();
            let canvas = cap.canvas;
            let ops = cap.ops.clone();
            let format = cap.plan.format;
            let name = cap.name;
            let idx = i;
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                mars_observability::bench_case::scope(name.to_owned(), async move {
                    let started = std::time::Instant::now();
                    let res = mars_runtime::bench_internals::paint_and_encode(runtime.deps(), canvas, &ops, format);
                    runtime
                        .deps()
                        .metrics
                        .observe_render_stage(mars_observability::render_stage::RENDER_TOTAL, started.elapsed());
                    res.map(|_| ())
                        .with_context(|| format!("replay case {name} iter {idx}"))
                })
                .await
            }));
        }
    }
    for h in handles {
        h.await.context("join")??;
    }
    Ok(())
}

fn write_concurrency_csv(
    path: &Path,
    rows: &[(usize, usize, std::time::Duration, f64, report::Breakdown)],
) -> Result<()> {
    use std::fmt::Write as _;
    // encode column dropped: encode is on its own format-labelled histogram
    // now and bench summary aggregation hasn't been ported to it yet.
    let mut s = String::from(
        "concurrency,total_requests,wall_seconds,rps,render_total_mean_ms,render_total_p50_ms,\
         render_total_p95_ms,render_total_p99_ms,paint_mean_ms,paint_p95_ms\n",
    );
    for (c, n, wall, rps, report) in rows {
        let r = report.stage_summary(mars_observability::render_stage::RENDER_TOTAL);
        let p = report.stage_summary(mars_observability::render_stage::PAINT);
        let _ = writeln!(
            s,
            "{},{},{:.6},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3}",
            c,
            n,
            wall.as_secs_f64(),
            rps,
            r.mean_ms,
            r.p50_ms,
            r.p95_ms,
            r.p99_ms,
            p.mean_ms,
            p.p95_ms,
        );
    }
    std::fs::write(path, s).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

async fn bring_up(
    fixture: &Path,
    dump: &Path,
) -> Result<(
    Runtime,
    testcontainers::ContainerAsync<GenericImage>,
    TempDir,
    TempDir,
    TempDir,
)> {
    let json_template = std::fs::read_to_string(fixture.join("service.json")).context("read service.json")?;
    let seed_sql = fixture.join("seed.sql");
    let restore_sh = fixture.join("restore.sh");
    let views_sql = fixture.join("02-views.sql");

    let password = Alphanumeric.sample_string(&mut rand::rng(), 16);
    let container = GenericImage::new("postgis/postgis", "18-3.6")
        .with_exposed_port(5432.tcp())
        .with_wait_for(WaitFor::message_on_stderr(
            "database system is ready to accept connections",
        ))
        .with_mount(
            Mount::bind_mount(seed_sql.to_string_lossy(), "/docker-entrypoint-initdb.d/00-seed.sql")
                .with_access_mode(AccessMode::ReadOnly),
        )
        .with_mount(
            Mount::bind_mount(
                restore_sh.to_string_lossy(),
                "/docker-entrypoint-initdb.d/01-restore.sh",
            )
            .with_access_mode(AccessMode::ReadOnly),
        )
        .with_mount(
            Mount::bind_mount(views_sql.to_string_lossy(), "/docker-entrypoint-initdb.d/02-views.sql")
                .with_access_mode(AccessMode::ReadOnly),
        )
        .with_mount(
            Mount::bind_mount(dump.to_string_lossy(), "/opt/parity-fixture/osm-parity.sql.gz")
                .with_access_mode(AccessMode::ReadOnly),
        )
        .with_env_var("POSTGRES_PASSWORD", &password)
        .with_env_var("POSTGRES_USER", "mars")
        .with_env_var("POSTGRES_DB", "mars")
        .start()
        .await
        .context("start postgis container")?;
    let port = container.get_host_port_ipv4(5432).await.context("host port")?;
    let dsn = format!("host=127.0.0.1 port={port} user=mars password={password} dbname=mars");

    wait_for_dump_ready(&dsn).await.context("wait for postgres + dump")?;

    let store_dir = TempDir::new().context("store tempdir")?;
    let cache_dir = TempDir::new().context("cache tempdir")?;
    let cfg_dir = TempDir::new().context("cfg tempdir")?;

    let json = json_template
        .replace("{{DSN}}", &dsn)
        .replace("{{STORE}}", store_dir.path().to_str().unwrap())
        .replace("{{CACHE}}", cache_dir.path().to_str().unwrap());
    let cfg_path = cfg_dir.path().join("mars.json");
    std::fs::write(&cfg_path, json).context("write rendered json")?;

    let mut cfg: Config = mars_config::load_json(&cfg_path).context("load fixture config")?;
    mars_config::validate(&mut cfg, &config_dir(&cfg_path)).context("validate fixture config")?;

    run_compile(&cfg).await.context("compile snapshot")?;

    let publisher = FsPublisher::new(store_dir.path()).context("open publisher")?;
    let manifest = publisher
        .current()
        .await
        .context("read current manifest")?
        .context("manifest absent after compile")?;
    assert!(!manifest.pages.is_empty(), "no page artifacts published");

    let stylesheet = build_stylesheet(&cfg);
    let state = RuntimeState::from_config_and_manifest(&cfg, stylesheet, manifest)
        .map_err(|e| anyhow::anyhow!("runtime state: {e}"))?;
    let store = Arc::new(FsStore::new(store_dir.path()).context("open store")?);
    let cache = Arc::new(
        FsCache::with_trust_path_hash(cache_dir.path(), u64::MAX, true).context("open cache")?,
    );
    let fonts = Arc::new(mars_runtime::Fonts::with_default());
    let images = Arc::new(mars_runtime::images::MutableImageRegistry::new());
    let metrics = mars_observability::Metrics::new().expect("metrics");
    let runtime = Runtime::from_state(
        Arc::new(state),
        RuntimeDeps {
            store,
            cache,
            renderer: Arc::new(TinySkiaRenderer::with_metrics(
                fonts.clone(),
                images.clone(),
                metrics.clone(),
            )),
            encoder: Arc::new(TinySkiaEncoder::default()),
            metrics,
            fonts,
            images,
            raster_sources: RasterSourceRegistry::new(),
            render_pool: mars_runtime::new_render_pool(0).expect("render pool"),
            encode_pool: mars_runtime::new_encode_pool(0).expect("encode pool"),
        },
    );

    Ok((runtime, container, store_dir, cache_dir, cfg_dir))
}

async fn wait_for_dump_ready(dsn: &str) -> Result<()> {
    let mut last_err = None;
    for _ in 0..240 {
        match tokio_postgres::connect(dsn, NoTls).await {
            Ok((client, conn)) => {
                tokio::spawn(async move {
                    if let Err(e) = conn.await {
                        tracing::warn!("postgres connection ended: {e}");
                    }
                });
                let row: Option<bool> = client
                    .query_one("SELECT to_regclass('public.parity_landuse') IS NOT NULL", &[])
                    .await
                    .ok()
                    .and_then(|r| r.try_get::<_, bool>(0).ok());
                if row == Some(true) {
                    return Ok(());
                }
            }
            Err(e) => last_err = Some(e),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(anyhow::anyhow!(
        "postgres / osm-parity dump did not become ready: {:?}",
        last_err
    ))
}

async fn run_compile(cfg: &Config) -> Result<()> {
    let pg_source_cfg = cfg
        .sources
        .iter()
        .find_map(|s| s.postgis().map(|b| (s.id.clone(), b)))
        .context("config has no postgis source")?;
    let pg_cfg = PgConfig {
        dsn: pg_source_cfg.1.dsn.clone(),
        publication: String::new(),
        slot: String::new(),
        ..Default::default()
    };
    let source = Arc::new(PgSource::connect(pg_cfg).await.context("pg connect")?);
    let store = Arc::new(FsStore::new(cfg.artifacts.store.path.as_deref().unwrap()).context("open compile store")?);
    let publisher =
        Arc::new(FsPublisher::new(cfg.artifacts.store.path.as_deref().unwrap()).context("open compile publisher")?);
    let mut registry = SourceRegistry::new();
    registry.insert(pg_source_cfg.0, source.clone());
    let compiler = Compiler::new(
        CompilerDeps {
            sources: Arc::new(registry),
            change_feed: source.clone(),
            leader_lock: source,
            store,
            manifest: publisher,
            metrics: mars_observability::Metrics::new().unwrap(),
        },
        cfg.clone(),
    );
    compiler
        .run_snapshot_once(CancellationToken::new())
        .await
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!(e))
}
