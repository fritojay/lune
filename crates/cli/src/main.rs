use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// Developer tools for the library.
#[derive(Parser, Debug)]
#[command(name = "lune-cli", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Create a fake library for UI benchmarks (needs the `synthetic` feature)
    GenLibrary {
        /// A new or empty database
        db: PathBuf,
        #[arg(long)]
        tracks: usize,
    },
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    run(Cli::parse())
}

fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command {
        Command::GenLibrary { db, tracks } => gen_library(db, tracks),
    }
}

#[cfg(feature = "synthetic")]
fn gen_library(db: PathBuf, tracks: usize) -> anyhow::Result<()> {
    use anyhow::Context;

    // Holds the library lock the app takes, so this never writes under a
    // running app.
    let _lock = lune_core::lock_library(&db)?;
    let mut library =
        lune_core::Library::open(&db).with_context(|| format!("opening {}", db.display()))?;
    let started = std::time::Instant::now();
    lune_test::synthetic::generate(&mut library, tracks)?;
    let stats = library.stats()?;
    println!(
        "wrote {} tracks in {} albums to {} in {:.2?}",
        stats.tracks,
        stats.albums,
        db.display(),
        started.elapsed()
    );
    let started = std::time::Instant::now();
    let list = library.track_list()?;
    println!(
        "loading the track list ({} rows) took {:.2?}",
        list.len(),
        started.elapsed()
    );
    Ok(())
}

#[cfg(not(feature = "synthetic"))]
fn gen_library(_db: PathBuf, _tracks: usize) -> anyhow::Result<()> {
    anyhow::bail!("gen-library needs a build with `--features synthetic`");
}

#[cfg(test)]
#[path = "tests/main_test.rs"]
mod tests;

#[cfg(test)]
#[cfg(feature = "synthetic")]
#[path = "tests/test_util.rs"]
mod test_util;
