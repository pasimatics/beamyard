//! `by-bridge`: receives Art-Net and sACN, answers ArtPoll as
//! "Beamyard Bridge", and forwards DMX to browsers via WebSocket (`/dmx`)
//! while serving the web build over HTTP.

use by_artnet::{ARTNET_PORT, ArtNetReceiver, NodeInfo};
use by_core::UniverseId;
use by_dmx::DmxStore;
use by_sacn::{SACN_PORT, SacnReceiver};
use clap::Parser;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "by-bridge", version, about)]
struct Args {
    /// Local IP for the DMX receivers.
    #[arg(long, default_value = "0.0.0.0")]
    bind: Ipv4Addr,
    /// Address for the HTTP/WebSocket server.
    #[arg(long, default_value = "0.0.0.0:8080")]
    http: SocketAddr,
    /// Directory with the web build.
    #[arg(long, default_value = "./web")]
    web_dir: PathBuf,
    /// Disable Art-Net.
    #[arg(long)]
    no_artnet: bool,
    /// Disable sACN.
    #[arg(long)]
    no_sacn: bool,
    #[arg(long, default_value_t = ARTNET_PORT)]
    artnet_port: u16,
    #[arg(long, default_value_t = SACN_PORT)]
    sacn_port: u16,
    /// Interface IP for sACN multicast joins.
    #[arg(long, default_value = "0.0.0.0")]
    interface: Ipv4Addr,
    /// Universes (0-based) announced in ArtPollReply and joined for sACN
    /// (sACN universe = N + 1). Repeatable. Default: 0..=15.
    #[arg(long, short)]
    universe: Vec<u16>,
    /// Ignore ArtSync and E1.31 universe synchronization (apply data
    /// immediately).
    #[arg(long)]
    no_sync: bool,
    /// Ignore sACN per-slot priorities (start code 0xDD).
    #[arg(long)]
    no_slot_priority: bool,
    /// Maximum WebSocket update rate in Hz.
    #[arg(long, default_value_t = by_bridge::DEFAULT_RATE_HZ)]
    rate: f64,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let args = Args::parse();
    let universes: Vec<UniverseId> = if args.universe.is_empty() {
        (0..16).map(UniverseId).collect()
    } else {
        args.universe.iter().map(|&u| UniverseId(u)).collect()
    };
    let store = DmxStore::new();

    let _artnet = if args.no_artnet {
        None
    } else {
        Some(ArtNetReceiver::start(
            by_artnet::ReceiverConfig {
                bind_ip: args.bind,
                port: args.artnet_port,
                node: NodeInfo {
                    short_name: "Beamyard Bridge".into(),
                    long_name: "Beamyard Bridge (Art-Net/sACN to WebSocket)".into(),
                    ports: universes.clone(),
                    ..Default::default()
                },
                honor_sync: !args.no_sync,
                ..Default::default()
            },
            store.clone(),
        )?)
    };
    let _sacn = if args.no_sacn {
        None
    } else {
        Some(SacnReceiver::start(
            by_sacn::ReceiverConfig {
                bind_ip: args.bind,
                port: args.sacn_port,
                interface: args.interface,
                universes: universes.clone(),
                synchronization: !args.no_sync,
                per_slot_priority: !args.no_slot_priority,
                ..Default::default()
            },
            store.clone(),
        )?)
    };

    if !args.web_dir.is_dir() {
        tracing::warn!("web dir {} does not exist", args.web_dir.display());
    }
    let (state, _task) = by_bridge::start(store, args.rate);
    let app = by_bridge::router(state, &args.web_dir);
    let listener = tokio::net::TcpListener::bind(args.http).await?;
    tracing::info!(
        "HTTP on http://{}  (WebSocket /dmx, web dir {})",
        listener.local_addr()?,
        args.web_dir.display()
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("shutting down");
        })
        .await?;
    Ok(())
}
