//! `by scan`: ArtPoll discovery.

use by_artnet::{ARTNET_PORT, ArtNetScanner};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

#[derive(clap::Args)]
pub struct Args {
    /// Where to send the ArtPoll (broadcast or a node IP).
    #[arg(long, default_value = "255.255.255.255")]
    target: Ipv4Addr,
    /// Destination port of the ArtPoll.
    #[arg(long, default_value_t = ARTNET_PORT)]
    target_port: u16,
    /// Local IP to bind to.
    #[arg(long, default_value = "0.0.0.0")]
    bind: Ipv4Addr,
    /// Local port (6454 catches nodes that reply to the Art-Net port
    /// instead of the source port; falls back to an ephemeral port).
    #[arg(long, default_value_t = ARTNET_PORT)]
    port: u16,
    /// How long to wait for replies, in milliseconds.
    #[arg(long, default_value_t = 1500)]
    timeout: u64,
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let scanner = ArtNetScanner::new(SocketAddrV4::new(args.bind, args.port))
        .or_else(|_| ArtNetScanner::new(SocketAddrV4::new(args.bind, 0)))?;
    let target = SocketAddr::from((args.target, args.target_port));
    eprintln!("ArtPoll -> {target} from {} ...", scanner.local_addr()?);
    let nodes = scanner.scan(target, Duration::from_millis(args.timeout))?;
    if nodes.is_empty() {
        println!("no Art-Net nodes found");
        return Ok(());
    }
    println!(
        "{:<16} {:<18} {:<6} {:<32} universes",
        "ip", "short name", "pages", "long name"
    );
    for n in &nodes {
        let unis: Vec<String> = n
            .output_universes()
            .iter()
            .map(|u| u.0.to_string())
            .collect();
        println!(
            "{:<16} {:<18} {:<6} {:<32} {}",
            n.ip().to_string(),
            n.short_name(),
            n.pages.len(),
            n.long_name(),
            unis.join(",")
        );
    }
    Ok(())
}
