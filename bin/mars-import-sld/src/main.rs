//! mars-import-sld: translator from an OGC SLD 1.0 / 1.1 (SE 1.1) document
//! to a MARS CUE layers fragment.
//!
//! Synchronous; no tokio. The output is a partial fragment - it exposes only
//! a top-level `layers: [...]` array - meant to be composed into a full
//! `RenderDefinition` by the author. Service metadata, sources, and scale
//! bands are not part of the SLD vocabulary and must be supplied separately.
//!
//! # Vendor-option conventions
//!
//! SLD / SE has no first-class gradient symbolizer. MARS lowers polygon
//! gradient fills via a vendor option on `<Fill>`:
//!
//! ```xml
//! <PolygonSymbolizer>
//!   <Fill>
//!     <!-- linear gradient: requires start, end, stops (>=2); bbox-relative -->
//!     <VendorOption name="gradient">
//!       linear; start=0,0; end=1,0; stops=0:#ff0000,0.5:#00ff00,1:#0000ff
//!     </VendorOption>
//!   </Fill>
//! </PolygonSymbolizer>
//! ```
//!
//! ```xml
//!   <Fill>
//!     <!-- radial gradient: requires center, radius (bbox-relative), stops -->
//!     <VendorOption name="gradient">
//!       radial; center=0.5,0.5; radius=0.5; stops=0:#ffffff,1:#000000
//!     </VendorOption>
//!   </Fill>
//! ```
//!
//! Body grammar: `kind ';' key=value (';' key=value)*` where `kind` is
//! `linear` or `radial`, points are bbox-relative `x,y` floats in `[0,1]`,
//! and `stops` is a comma list of `offset:#rrggbb[aa]`. The gradient vendor
//! option, if present, wins over both `<CssParameter name="fill">` and
//! `<GraphicFill>`. A `fill-opacity` CssParameter still flows onto
//! `Style.opacity`; an inline `fill` colour emits a warning and is dropped.

mod cue;
mod cue_text;

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result};
use clap::Parser;
use mars_style_sld::parse_sld;
use tracing::warn;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer};

use crate::cue::{FlattenOptions, has_unsupported, package_name_from, render};

#[derive(Debug, Parser)]
#[command(
    name = "mars-import-sld",
    version,
    about = "Translate an OGC SLD 1.0/1.1 (SE 1.1) document into a MARS CUE layers fragment."
)]
struct Cli {
    /// path to the input SLD XML file.
    input: PathBuf,
    /// path to write the output `.cue` file to (defaults to stdout). The
    /// emitted document is a partial fragment - compose it into a full
    /// `mars.#RenderDefinition` by importing the package.
    #[arg(long)]
    output: Option<PathBuf>,
    /// cue package name to emit. defaults to the slugified input file stem,
    /// falling back to `sld` when the stem is empty or starts with a digit.
    #[arg(long = "package")]
    package: Option<String>,
    /// exit non-zero (code 2) if any warnings were emitted.
    #[arg(long)]
    strict: bool,
    /// exit non-zero (code 3) if any SLD construct was dropped or degraded
    /// because the import adapter does not support it (raster symbolizers,
    /// spatial filter operators, function calls, ...). independent of
    /// `--strict`.
    #[arg(long = "fail-on-unsupported")]
    fail_on_unsupported: bool,
    /// retain only UserStyles whose `NamedLayer/Name` matches one of these
    /// (case-insensitive, repeatable). when omitted, every layer is kept.
    #[arg(long = "include-layer")]
    include_layers: Vec<String>,
}

struct WarnCounter {
    counter: Arc<AtomicUsize>,
}

impl<S> Layer<S> for WarnCounter
where
    S: tracing::Subscriber,
{
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        if *event.metadata().level() == tracing::Level::WARN {
            self.counter.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn install_tracing(counter: Arc<AtomicUsize>) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_writer(io::stderr);
    let count_layer = WarnCounter { counter }.with_filter(filter);
    let _ = tracing_subscriber::registry()
        .with(fmt_layer)
        .with(count_layer)
        .try_init();
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let warn_count = Arc::new(AtomicUsize::new(0));
    install_tracing(warn_count.clone());

    let xml = fs::read_to_string(&cli.input).with_context(|| format!("reading {}", cli.input.display()))?;
    let import = parse_sld(&xml).with_context(|| format!("parsing {}", cli.input.display()))?;

    for w in &import.warnings {
        warn!(kind = w.kind, path = %w.element_path, "{}", w.message);
    }

    let unsupported = has_unsupported(&import);

    let opts = FlattenOptions {
        include_layers: cli.include_layers.clone(),
    };
    let package = cli.package.unwrap_or_else(|| {
        let stem = cli.input.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        package_name_from(stem)
    });
    let cue = render(&import, &package, &opts);

    match &cli.output {
        Some(p) => fs::write(p, &cue).with_context(|| format!("writing {}", p.display()))?,
        None => {
            let mut stdout = io::stdout().lock();
            stdout.write_all(cue.as_bytes())?;
        }
    }

    if cli.strict && warn_count.load(Ordering::Relaxed) > 0 {
        std::process::exit(2);
    }
    if cli.fail_on_unsupported && unsupported {
        std::process::exit(3);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
