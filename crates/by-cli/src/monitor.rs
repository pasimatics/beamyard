//! `by monitor`: live DMX monitor.

use by_artnet::{ARTNET_PORT, ArtNetReceiver, NodeInfo};
use by_core::{UNIVERSE_SIZE, UniverseId};
use by_dmx::DmxStore;
use by_sacn::{SACN_PORT, SacnReceiver};
use std::fmt::Write as _;
use std::net::Ipv4Addr;
use std::time::Duration;

#[derive(clap::Args)]
pub struct Args {
    /// Listen for Art-Net (default: both protocols if neither is given).
    #[arg(long)]
    artnet: bool,
    /// Listen for sACN.
    #[arg(long)]
    sacn: bool,
    /// Only show these universes (0-based; sACN universe = N + 1).
    /// Repeatable. sACN joins their multicast groups; without this flag
    /// sACN universes 1..=16 are joined.
    #[arg(long, short)]
    universe: Vec<u16>,
    /// Local IP to bind to.
    #[arg(long, default_value = "0.0.0.0")]
    bind: Ipv4Addr,
    /// Interface IP for sACN multicast joins.
    #[arg(long, default_value = "0.0.0.0")]
    interface: Ipv4Addr,
    #[arg(long, default_value_t = ARTNET_PORT)]
    artnet_port: u16,
    #[arg(long, default_value_t = SACN_PORT)]
    sacn_port: u16,
    /// Refresh rate in Hz.
    #[arg(long, default_value_t = 5.0)]
    rate: f64,
    /// Answer ArtPoll (the monitor is passive by default).
    #[arg(long)]
    reply_to_poll: bool,
}

pub fn run(args: Args) -> anyhow::Result<()> {
    let (artnet, sacn) = if !args.artnet && !args.sacn {
        (true, true)
    } else {
        (args.artnet, args.sacn)
    };
    let filter: Vec<UniverseId> = args.universe.iter().map(|&u| UniverseId(u)).collect();
    let store = DmxStore::new();

    let _art = if artnet {
        let rx = ArtNetReceiver::start(
            by_artnet::ReceiverConfig {
                bind_ip: args.bind,
                port: args.artnet_port,
                reply_to_poll: args.reply_to_poll,
                node: NodeInfo {
                    short_name: "Beamyard Monitor".into(),
                    long_name: "Beamyard DMX monitor".into(),
                    ports: filter.clone(),
                    ..Default::default()
                },
                ..Default::default()
            },
            store.clone(),
        )?;
        eprintln!("Art-Net: listening on {}", rx.local_addr());
        Some(rx)
    } else {
        None
    };
    let _sacn = if sacn {
        let join = if filter.is_empty() {
            (0..16).map(UniverseId).collect()
        } else {
            filter.clone()
        };
        let rx = SacnReceiver::start(
            by_sacn::ReceiverConfig {
                bind_ip: args.bind,
                port: args.sacn_port,
                interface: args.interface,
                universes: join,
                ..Default::default()
            },
            store.clone(),
        )?;
        eprintln!(
            "sACN: listening on {}, joined {:?}",
            rx.local_addr(),
            rx.joined().iter().map(|u| u.0 + 1).collect::<Vec<_>>()
        );
        Some(rx)
    } else {
        None
    };

    let period = Duration::from_secs_f64(1.0 / args.rate.clamp(0.1, 50.0));
    let mut generation = 0;
    let mut buf = [0u8; UNIVERSE_SIZE];
    loop {
        std::thread::sleep(period);
        let (changed, g) = store.changed_since(generation);
        generation = g;
        for u in changed {
            if !filter.is_empty() && !filter.contains(&u) {
                continue;
            }
            if store.read_into(u, &mut buf) {
                let stats = store.stats(u);
                print!("{}", render(u, &buf, stats.as_ref()));
            }
        }
    }
}

/// Render a universe as a 16 x 32 hex table with a header line.
fn render(
    u: UniverseId,
    data: &[u8; UNIVERSE_SIZE],
    stats: Option<&by_dmx::UniverseStats>,
) -> String {
    let mut s = String::new();
    let (net, sub, uni) = u.artnet_parts();
    let _ = write!(
        s,
        "== universe {} (art {net}:{sub}:{uni}, sACN {})",
        u.0,
        u.0 as u32 + 1
    );
    if let Some(st) = stats {
        let srcs: Vec<String> = st
            .sources
            .iter()
            .map(|src| format!("{}@{}", src.id, src.priority))
            .collect();
        let _ = write!(
            s,
            "  packets {}  sources [{}]",
            st.packet_count,
            srcs.join(", ")
        );
    }
    s.push('\n');
    for (row, chunk) in data.chunks(32).enumerate() {
        let _ = write!(s, "{:>3}:", row * 32 + 1);
        for (i, v) in chunk.iter().enumerate() {
            if i % 8 == 0 {
                s.push(' ');
            }
            if *v == 0 {
                s.push_str(" ..");
            } else {
                let _ = write!(s, " {v:02x}");
            }
        }
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_table() {
        let mut d = [0u8; 512];
        d[0] = 0xff;
        d[33] = 0x10;
        let out = render(UniverseId(17), &d, None);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 17);
        assert!(lines[0].contains("art 0:1:1"));
        assert!(lines[1].starts_with("  1:  ff .."));
        assert!(lines[2].starts_with(" 33:  .. 10"));
    }
}
