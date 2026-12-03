//! `by send`: test pattern generator.

use crate::pattern::Pattern;
use by_artnet::{ARTNET_PORT, ArtNetSender};
use by_core::{UNIVERSE_SIZE, UniverseId};
use by_sacn::{SACN_PORT, SacnSender};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Proto {
    Artnet,
    Sacn,
}

#[derive(clap::Args)]
pub struct Args {
    #[arg(long, value_enum, default_value_t = Proto::Artnet)]
    protocol: Proto,
    /// Universe (0-based UniverseId; sACN universe = N + 1). Repeatable.
    #[arg(long, short, default_values_t = [0u16])]
    universe: Vec<u16>,
    /// Target IP. Art-Net default: 255.255.255.255; sACN default:
    /// multicast 239.255.x.y.
    #[arg(long)]
    target: Option<Ipv4Addr>,
    /// Target port (default 6454 / 5568).
    #[arg(long)]
    port: Option<u16>,
    #[arg(long, value_enum, default_value_t = Pattern::Chase)]
    pattern: Pattern,
    /// Frames per second.
    #[arg(long, default_value_t = 30.0)]
    fps: f64,
    /// sACN priority.
    #[arg(long, default_value_t = 100)]
    priority: u8,
    /// Stop after this many seconds (default: run until interrupted).
    #[arg(long)]
    duration: Option<f64>,
    /// Local IP to send from.
    #[arg(long, default_value = "0.0.0.0")]
    bind: Ipv4Addr,
}

enum Tx {
    Art(ArtNetSender, SocketAddr),
    Sacn(SacnSender, Option<SocketAddr>),
}

pub fn run(args: Args) -> anyhow::Result<()> {
    anyhow::ensure!(args.fps > 0.0 && args.fps <= 1000.0, "fps out of range");
    let bind = SocketAddrV4::new(args.bind, 0);
    let mut tx = match args.protocol {
        Proto::Artnet => {
            let target = SocketAddr::from((
                args.target.unwrap_or(Ipv4Addr::BROADCAST),
                args.port.unwrap_or(ARTNET_PORT),
            ));
            Tx::Art(ArtNetSender::new(bind)?, target)
        }
        Proto::Sacn => {
            let mut s = SacnSender::with_random_cid(bind, "Beamyard by send")?;
            s.port = args.port.unwrap_or(SACN_PORT);
            let target = args.target.map(|ip| SocketAddr::from((ip, s.port)));
            Tx::Sacn(s, target)
        }
    };
    let universes: Vec<UniverseId> = args.universe.iter().map(|&u| UniverseId(u)).collect();
    eprintln!(
        "sending {:?} via {:?} to universes {:?} at {} fps (Ctrl+C to stop)",
        args.pattern, args.protocol, args.universe, args.fps
    );
    let period = Duration::from_secs_f64(1.0 / args.fps);
    let start = Instant::now();
    let mut next = start;
    let mut frame = 0u64;
    let mut buf = [0u8; UNIVERSE_SIZE];
    loop {
        if args
            .duration
            .is_some_and(|d| start.elapsed().as_secs_f64() >= d)
        {
            break;
        }
        args.pattern.render(frame, &mut buf);
        for &u in &universes {
            match &mut tx {
                Tx::Art(s, target) => s.send_dmx(*target, u, &buf)?,
                Tx::Sacn(s, target) => s.send(u, &buf, args.priority, *target)?,
            }
        }
        frame += 1;
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    if let Tx::Sacn(s, target) = &mut tx {
        for &u in &universes {
            s.terminate(u, *target)?;
        }
    }
    eprintln!("sent {frame} frames");
    Ok(())
}
