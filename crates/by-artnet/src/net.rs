//! Native Art-Net networking: receiver (with ArtPoll replies and ArtSync),
//! scanner and sender.

use crate::packet::{ARTNET_PORT, ArtDmx, ArtNetPacket, ArtPoll, ArtPollReply, ArtSync, NodeInfo};
use by_core::UniverseId;
use by_dmx::{DEFAULT_PRIORITY, DmxStore, SourceId, monotonic_now};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Poll interval of the receive loop (how fast `stop` is noticed).
const RECV_TIMEOUT: Duration = Duration::from_millis(100);
/// After this long without ArtSync, the receiver falls back to immediate
/// output (Art-Net 4 spec: 4 seconds).
const SYNC_TIMEOUT: Duration = Duration::from_secs(4);

/// Create a UDP socket with SO_REUSEADDR (and SO_REUSEPORT on unix) and
/// broadcast enabled, bound to `addr`.
pub(crate) fn bind_reusable(addr: SocketAddrV4) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
    socket.set_reuse_port(true)?;
    socket.set_broadcast(true)?;
    socket.bind(&SocketAddr::V4(addr).into())?;
    Ok(socket.into())
}

/// Local IPv4 address the OS would use to reach `peer`.
fn local_ip_towards(peer: IpAddr) -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((peer, ARTNET_PORT)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// Configuration of an [`ArtNetReceiver`].
#[derive(Debug, Clone)]
pub struct ReceiverConfig {
    /// Local IP to bind to (default `0.0.0.0`).
    pub bind_ip: Ipv4Addr,
    /// UDP port (default 6454; use 0 for an ephemeral port in tests).
    pub port: u16,
    /// Node description used in ArtPollReply.
    pub node: NodeInfo,
    /// Answer ArtPoll with ArtPollReply.
    pub reply_to_poll: bool,
    /// IP reported in ArtPollReply. `None`: the bind IP, or if that is
    /// unspecified, the local address routing towards the poller.
    pub reply_ip: Option<Ipv4Addr>,
    /// Honor ArtSync: buffer ArtDmx until the next ArtSync while syncs keep
    /// arriving.
    pub honor_sync: bool,
    /// Priority under which Art-Net data is merged in the [`DmxStore`].
    pub priority: u8,
    /// Only accept data for these universes (`None`: accept all).
    pub universe_filter: Option<Vec<UniverseId>>,
}

impl Default for ReceiverConfig {
    fn default() -> Self {
        Self {
            bind_ip: Ipv4Addr::UNSPECIFIED,
            port: ARTNET_PORT,
            node: NodeInfo::default(),
            reply_to_poll: true,
            reply_ip: None,
            honor_sync: true,
            priority: DEFAULT_PRIORITY,
            universe_filter: None,
        }
    }
}

/// Counters of an [`ArtNetReceiver`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReceiverStats {
    pub packets: u64,
    pub dmx: u64,
    pub polls: u64,
    pub syncs: u64,
    pub errors: u64,
}

#[derive(Default)]
struct AtomicStats {
    packets: AtomicU64,
    dmx: AtomicU64,
    polls: AtomicU64,
    syncs: AtomicU64,
    errors: AtomicU64,
}

impl AtomicStats {
    fn snapshot(&self) -> ReceiverStats {
        ReceiverStats {
            packets: self.packets.load(Ordering::Relaxed),
            dmx: self.dmx.load(Ordering::Relaxed),
            polls: self.polls.load(Ordering::Relaxed),
            syncs: self.syncs.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
        }
    }
}

fn inc(c: &AtomicU64) {
    c.fetch_add(1, Ordering::Relaxed);
}

/// Background Art-Net receiver feeding a [`DmxStore`].
///
/// Stops when [`stop`](Self::stop) is called or the handle is dropped.
pub struct ArtNetReceiver {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    local_addr: SocketAddr,
    node: Arc<Mutex<NodeInfo>>,
    stats: Arc<AtomicStats>,
}

impl ArtNetReceiver {
    /// Bind the socket and start the receive thread.
    pub fn start(config: ReceiverConfig, store: DmxStore) -> io::Result<Self> {
        let socket = bind_reusable(SocketAddrV4::new(config.bind_ip, config.port))?;
        socket.set_read_timeout(Some(RECV_TIMEOUT))?;
        let local_addr = socket.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let node = Arc::new(Mutex::new(config.node.clone()));
        let stats = Arc::new(AtomicStats::default());
        let mut worker = Worker {
            socket,
            store,
            config,
            node: node.clone(),
            stats: stats.clone(),
            last_sync: None,
            pending: HashMap::new(),
            last_expire: Instant::now(),
        };
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("artnet-rx".into())
            .spawn(move || worker.run(&stop2))?;
        tracing::info!("Art-Net receiver listening on {local_addr}");
        Ok(Self {
            stop,
            thread: Some(thread),
            local_addr,
            node,
            stats,
        })
    }

    /// Address the receiver is bound to.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Replace the node description used for future ArtPollReplies.
    pub fn set_node_info(&self, node: NodeInfo) {
        *self.node.lock().unwrap_or_else(|e| e.into_inner()) = node;
    }

    /// Current counters.
    pub fn stats(&self) -> ReceiverStats {
        self.stats.snapshot()
    }

    /// Stop the thread and wait for it to finish.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for ArtNetReceiver {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    socket: UdpSocket,
    store: DmxStore,
    config: ReceiverConfig,
    node: Arc<Mutex<NodeInfo>>,
    stats: Arc<AtomicStats>,
    last_sync: Option<Instant>,
    pending: HashMap<(SourceId, UniverseId), Vec<u8>>,
    last_expire: Instant,
}

impl Worker {
    fn run(&mut self, stop: &AtomicBool) {
        let mut buf = [0u8; 1500];
        while !stop.load(Ordering::Relaxed) {
            match self.socket.recv_from(&mut buf) {
                Ok((n, from)) => {
                    inc(&self.stats.packets);
                    self.handle(&buf[..n], from);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => {
                    inc(&self.stats.errors);
                    tracing::warn!("Art-Net recv error: {e}");
                    std::thread::sleep(RECV_TIMEOUT);
                }
            }
            if self.last_expire.elapsed() >= RECV_TIMEOUT {
                self.last_expire = Instant::now();
                self.store.expire(monotonic_now());
            }
        }
    }

    fn sync_active(&self) -> bool {
        self.config.honor_sync && self.last_sync.is_some_and(|t| t.elapsed() < SYNC_TIMEOUT)
    }

    fn handle(&mut self, bytes: &[u8], from: SocketAddr) {
        let packet = match ArtNetPacket::decode(bytes) {
            Ok(p) => p,
            Err(e) => {
                inc(&self.stats.errors);
                tracing::trace!("ignoring packet from {from}: {e}");
                return;
            }
        };
        match packet {
            ArtNetPacket::Dmx(dmx) => {
                inc(&self.stats.dmx);
                if let Some(filter) = &self.config.universe_filter
                    && !filter.contains(&dmx.universe)
                {
                    return;
                }
                let source = SourceId::ArtNet(from.ip());
                if self.sync_active() {
                    self.pending
                        .insert((source, dmx.universe), dmx.data.to_vec());
                } else {
                    self.store
                        .submit(source, dmx.universe, dmx.data, self.config.priority);
                }
            }
            ArtNetPacket::Sync(_) => {
                inc(&self.stats.syncs);
                if self.config.honor_sync {
                    self.last_sync = Some(Instant::now());
                    for ((source, universe), data) in self.pending.drain() {
                        self.store
                            .submit(source, universe, &data, self.config.priority);
                    }
                }
            }
            ArtNetPacket::Poll(poll) => {
                inc(&self.stats.polls);
                if self.config.reply_to_poll {
                    self.reply_to_poll(&poll, from);
                }
            }
            ArtNetPacket::Address(a) => {
                tracing::debug!("ArtAddress from {from} ignored: {a:?}");
            }
            other => {
                tracing::trace!("unhandled Art-Net packet from {from}: {other:?}");
            }
        }
    }

    fn reply_to_poll(&self, poll: &ArtPoll, from: SocketAddr) {
        let ip = self
            .config
            .reply_ip
            .or_else(|| (!self.config.bind_ip.is_unspecified()).then_some(self.config.bind_ip))
            .or_else(|| local_ip_towards(from.ip()))
            .unwrap_or(Ipv4Addr::UNSPECIFIED);
        let node = self.node.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let report = format!(
            "#0001 [{:04}] Beamyard ok",
            self.stats.polls.load(Ordering::Relaxed) % 10000
        );
        for page in node.poll_replies(ip, &report) {
            // Targeted mode: skip pages without a matching port (keep the
            // port-less page so the node is still visible).
            if page.num_ports > 0 && !page.output_universes().iter().any(|u| poll.targets(*u)) {
                continue;
            }
            // Reply to the poller's address (Art-Net 4 unicast reply). Real
            // controllers send from port 6454, so this is port 6454 then.
            if let Err(e) = self.socket.send_to(&page.encode(), from) {
                tracing::warn!("failed to send ArtPollReply to {from}: {e}");
            }
        }
    }
}

/// A node found by [`ArtNetScanner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredNode {
    /// Address the reply came from.
    pub from: SocketAddr,
    /// All reply pages (one per BindIndex), sorted by BindIndex.
    pub pages: Vec<ArtPollReply>,
}

impl DiscoveredNode {
    /// IP reported by the node.
    pub fn ip(&self) -> Ipv4Addr {
        self.pages.first().map_or(Ipv4Addr::UNSPECIFIED, |p| p.ip)
    }

    pub fn short_name(&self) -> &str {
        self.pages.first().map_or("", |p| &p.short_name)
    }

    pub fn long_name(&self) -> &str {
        self.pages.first().map_or("", |p| &p.long_name)
    }

    /// All output universes over all pages.
    pub fn output_universes(&self) -> Vec<UniverseId> {
        let mut v: Vec<_> = self
            .pages
            .iter()
            .flat_map(|p| p.output_universes())
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

/// Discovers Art-Net nodes with ArtPoll.
pub struct ArtNetScanner {
    socket: UdpSocket,
}

impl ArtNetScanner {
    /// Bind to `bind` (use port 0 for an ephemeral port; nodes that answer
    /// to port 6454 instead of the source port then won't be seen, so bind
    /// 6454 when nothing else on this machine uses it).
    pub fn new(bind: SocketAddrV4) -> io::Result<Self> {
        let socket = bind_reusable(bind)?;
        Ok(Self { socket })
    }

    /// Local address of the scanner socket.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Send an ArtPoll to `target` (e.g. `255.255.255.255:6454` or a
    /// directed broadcast) and collect replies for `wait`.
    pub fn scan(&self, target: SocketAddr, wait: Duration) -> io::Result<Vec<DiscoveredNode>> {
        let poll = ArtPoll {
            flags: 0,
            ..Default::default()
        };
        self.socket.send_to(&poll.encode(), target)?;
        let deadline = Instant::now() + wait;
        let mut nodes: Vec<DiscoveredNode> = Vec::new();
        let mut buf = [0u8; 1500];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            self.socket
                .set_read_timeout(Some(remaining.max(Duration::from_millis(1))))?;
            let (n, from) = match self.socket.recv_from(&mut buf) {
                Ok(r) => r,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(e) => return Err(e),
            };
            let Ok(ArtNetPacket::PollReply(reply)) = ArtNetPacket::decode(&buf[..n]) else {
                continue;
            };
            let key_ip = if reply.ip.is_unspecified() {
                from.ip()
            } else {
                IpAddr::V4(reply.ip)
            };
            match nodes.iter_mut().find(|n| {
                n.pages.first().map(|p| {
                    if p.ip.is_unspecified() {
                        n.from.ip()
                    } else {
                        IpAddr::V4(p.ip)
                    }
                }) == Some(key_ip)
                    && n.pages.first().map(|p| p.mac) == Some(reply.mac)
            }) {
                Some(node) => {
                    if !node.pages.iter().any(|p| p.bind_index == reply.bind_index) {
                        node.pages.push(*reply);
                        node.pages.sort_by_key(|p| p.bind_index);
                    }
                }
                None => nodes.push(DiscoveredNode {
                    from,
                    pages: vec![*reply],
                }),
            }
        }
        Ok(nodes)
    }
}

/// Sends Art-Net packets (test tools, pattern generators).
pub struct ArtNetSender {
    socket: UdpSocket,
    sequence: HashMap<UniverseId, u8>,
}

impl ArtNetSender {
    /// Bind to `bind` (port 0 for ephemeral). Broadcast is enabled.
    pub fn new(bind: SocketAddrV4) -> io::Result<Self> {
        let socket = UdpSocket::bind(bind)?;
        socket.set_broadcast(true)?;
        Ok(Self {
            socket,
            sequence: HashMap::new(),
        })
    }

    /// The underlying socket.
    pub fn socket(&self) -> &UdpSocket {
        &self.socket
    }

    /// Send an ArtDmx with an automatically incremented sequence number
    /// (1..=255).
    pub fn send_dmx(
        &mut self,
        target: SocketAddr,
        universe: UniverseId,
        data: &[u8],
    ) -> io::Result<()> {
        let seq = self.sequence.entry(universe).or_insert(0);
        *seq = if *seq == 255 { 1 } else { *seq + 1 };
        let packet = ArtDmx {
            sequence: *seq,
            physical: 0,
            universe,
            data,
        };
        self.socket.send_to(&packet.encode(), target).map(|_| ())
    }

    /// Send an ArtSync.
    pub fn send_sync(&self, target: SocketAddr) -> io::Result<()> {
        self.socket.send_to(&ArtSync.encode(), target).map(|_| ())
    }

    /// Send an ArtPoll.
    pub fn send_poll(&self, target: SocketAddr) -> io::Result<()> {
        self.socket
            .send_to(&ArtPoll::default().encode(), target)
            .map(|_| ())
    }
}
