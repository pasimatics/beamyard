//! `by` – Beamyard command line tools.
//!
//! - `by monitor` – live DMX monitor (Art-Net and/or sACN)
//! - `by send` – test pattern generator
//! - `by scan` – ArtPoll discovery
//!
//! Universes are Beamyard `UniverseId`s (0-based, Art-Net port-address);
//! sACN universe = id + 1.

mod monitor;
mod pattern;
mod scan;
mod send;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "by", version, about = "Beamyard command line tools")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show incoming DMX (Art-Net and/or sACN) as a compact hex table.
    Monitor(monitor::Args),
    /// Send a test pattern via Art-Net or sACN.
    Send(send::Args),
    /// Discover Art-Net nodes with ArtPoll.
    Scan(scan::Args),
    // `gdtf-check` (GDTF validation) will be added here once by-gdtf
    // provides its API.
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Command::Monitor(a) => monitor::run(a),
        Command::Send(a) => send::run(a),
        Command::Scan(a) => scan::run(a),
    }
}
