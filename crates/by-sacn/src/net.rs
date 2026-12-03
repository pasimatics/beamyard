//! Native sACN networking: multicast/unicast receiver and sender.

use crate::packet::{DISCOVERY_UNIVERSE, MAX_PRIORITY};
use crate::packet::{
    DataPacket, DiscoveryPacket, OPT_FORCE_SYNC, OPT_STREAM_TERMINATED, SACN_PORT, SacnPacket,
    SyncPacket, sacn_universe, sequence_ok,
};
use by_core::UniverseId;
use by_dmx::{DmxStore, SourceId, monotonic_now};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::{BTreeSet, HashMap};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RECV_TIMEOUT: Duration = Duration::from_millis(100);
/// Discovered sources are forgotten after this long (E1.31: discovery is
/// sent every 10 s).
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(25);
/// Synchronization is considered lost after this long without a sync
/// packet (E1.31 network data loss timeout).
const SYNC_TIMEOUT: Duration = Duration::from_millis(2500);
/// DMX start code for levels.
pub const START_CODE_DMX: u8 = 0x00;
/// Start code of per-slot priority packets (E1.31 "per-address priority").
pub const START_CODE_PER_SLOT_PRIORITY: u8 = 0xDD;

/// Multicast group of a 1-based sACN universe: `239.255.hi.lo`.
pub fn multicast_addr(sacn_universe: u16) -> Ipv4Addr {
    let [hi, lo] = sacn_universe.to_be_bytes();
    Ipv4Addr::new(239, 255, hi, lo)
}

/// Multicast group of a 0-based universe id (`None` if out of sACN range).
pub fn multicast_addr_for(universe: UniverseId) -> Option<Ipv4Addr> {
    sacn_universe(universe).map(multicast_addr)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Configuration of a [`SacnReceiver`].
#[derive(Debug, Clone)]
pub struct ReceiverConfig {
    /// Local IP to bind to (default `0.0.0.0`; binding a specific unicast
    /// IP prevents multicast reception on Linux).
    pub bind_ip: Ipv4Addr,
    /// UDP port (default 5568; 0 = ephemeral, for tests).
    pub port: u16,
    /// Interface used for multicast joins (`0.0.0.0` = OS choice).
    pub interface: Ipv4Addr,
    /// Universes to join at start.
    pub universes: Vec<UniverseId>,
    /// Also join the universe discovery group and track sources.
    pub discovery: bool,
    /// Accept packets with the preview flag (default false).
    pub accept_preview: bool,
    /// Honour universe synchronization (default true): data packets with a
    /// non-zero sync address are held until a sync packet for that address
    /// arrives, while sync packets keep arriving (or always, when the
    /// source sets Force_Synchronization). The multicast group of a sync
    /// address is joined automatically.
    pub synchronization: bool,
    /// Honour per-slot priorities (start code 0xDD, default true).
    pub per_slot_priority: bool,
}

impl Default for ReceiverConfig {
    fn default() -> Self {
        Self {
            bind_ip: Ipv4Addr::UNSPECIFIED,
            port: SACN_PORT,
            interface: Ipv4Addr::UNSPECIFIED,
            universes: Vec::new(),
            discovery: true,
            accept_preview: false,
            synchronization: true,
            per_slot_priority: true,
        }
    }
}

/// A source announced via universe discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSource {
    pub cid: [u8; 16],
    pub name: String,
    pub from: SocketAddr,
    /// 0-based universes announced by the source.
    pub universes: Vec<UniverseId>,
}

/// Counters of a [`SacnReceiver`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReceiverStats {
    pub packets: u64,
    pub data: u64,
    pub out_of_sequence: u64,
    pub terminated: u64,
    pub ignored: u64,
    /// Synchronization packets received.
    pub syncs: u64,
    /// Per-slot priority (0xDD) packets applied.
    pub slot_priorities: u64,
    pub errors: u64,
}

#[derive(Default)]
struct AtomicStats {
    packets: AtomicU64,
    data: AtomicU64,
    out_of_sequence: AtomicU64,
    terminated: AtomicU64,
    ignored: AtomicU64,
    syncs: AtomicU64,
    slot_priorities: AtomicU64,
    errors: AtomicU64,
}

fn inc(c: &AtomicU64) {
    c.fetch_add(1, Ordering::Relaxed);
}

struct Shared {
    socket: UdpSocket,
    interface: Ipv4Addr,
    joined: Mutex<BTreeSet<Ipv4Addr>>,
    discovered: Mutex<HashMap<[u8; 16], (DiscoveredSource, Instant)>>,
    stats: AtomicStats,
}

impl Shared {
    fn join_group(&self, group: Ipv4Addr) -> io::Result<()> {
        let mut joined = lock(&self.joined);
        if joined.contains(&group) {
            return Ok(());
        }
        self.socket.join_multicast_v4(&group, &self.interface)?;
        joined.insert(group);
        Ok(())
    }
}

/// Background sACN receiver feeding a [`DmxStore`].
///
/// Receives unicast for any universe and multicast for joined universes.
/// Stops when [`stop`](Self::stop) is called or the handle is dropped.
pub struct SacnReceiver {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    local_addr: SocketAddr,
}

impl SacnReceiver {
    /// Bind the socket, join the configured universes and start the thread.
    /// Failing multicast joins are logged, not fatal (unicast still works).
    pub fn start(config: ReceiverConfig, store: DmxStore) -> io::Result<Self> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        socket.set_reuse_address(true)?;
        #[cfg(all(unix, not(any(target_os = "solaris", target_os = "illumos"))))]
        socket.set_reuse_port(true)?;
        socket.bind(&SocketAddr::V4(SocketAddrV4::new(config.bind_ip, config.port)).into())?;
        let socket: UdpSocket = socket.into();
        socket.set_read_timeout(Some(RECV_TIMEOUT))?;
        let local_addr = socket.local_addr()?;
        let shared = Arc::new(Shared {
            socket,
            interface: config.interface,
            joined: Mutex::new(BTreeSet::new()),
            discovered: Mutex::new(HashMap::new()),
            stats: AtomicStats::default(),
        });
        let mut rx = Self {
            shared: shared.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            local_addr,
        };
        for u in &config.universes {
            if let Err(e) = rx.join(*u) {
                tracing::warn!("sACN: joining multicast for {u} failed: {e}");
            }
        }
        if config.discovery
            && let Err(e) = rx.join_group(multicast_addr(DISCOVERY_UNIVERSE))
        {
            tracing::warn!("sACN: joining discovery group failed: {e}");
        }
        let mut worker = Worker {
            shared,
            store,
            accept_preview: config.accept_preview,
            synchronization: config.synchronization,
            per_slot_priority: config.per_slot_priority,
            sequences: HashMap::new(),
            last_sync: HashMap::new(),
            pending: HashMap::new(),
            last_expire: Instant::now(),
        };
        let stop = rx.stop.clone();
        let thread = std::thread::Builder::new()
            .name("sacn-rx".into())
            .spawn(move || worker.run(&stop))?;
        tracing::info!("sACN receiver listening on {local_addr}");
        rx.thread = Some(thread);
        Ok(rx)
    }

    /// Address the receiver is bound to.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    fn join_group(&self, group: Ipv4Addr) -> io::Result<()> {
        self.shared.join_group(group)
    }

    /// Join the multicast group of a universe (idempotent).
    pub fn join(&self, universe: UniverseId) -> io::Result<()> {
        let group = multicast_addr_for(universe).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "universe out of sACN range")
        })?;
        self.join_group(group)
    }

    /// Leave the multicast group of a universe (idempotent).
    pub fn leave(&self, universe: UniverseId) -> io::Result<()> {
        let Some(group) = multicast_addr_for(universe) else {
            return Ok(());
        };
        let mut joined = lock(&self.shared.joined);
        if joined.remove(&group) {
            self.shared
                .socket
                .leave_multicast_v4(&group, &self.shared.interface)?;
        }
        Ok(())
    }

    /// Currently joined universes.
    pub fn joined(&self) -> Vec<UniverseId> {
        lock(&self.shared.joined)
            .iter()
            .filter_map(|g| {
                let o = g.octets();
                crate::packet::universe_id(u16::from_be_bytes([o[2], o[3]]))
                    .filter(|_| u16::from_be_bytes([o[2], o[3]]) != DISCOVERY_UNIVERSE)
            })
            .collect()
    }

    /// Sources seen via universe discovery in the last 25 s.
    pub fn discovered_sources(&self) -> Vec<DiscoveredSource> {
        let mut map = lock(&self.shared.discovered);
        map.retain(|_, (_, t)| t.elapsed() < DISCOVERY_TIMEOUT);
        map.values().map(|(s, _)| s.clone()).collect()
    }

    /// Current counters.
    pub fn stats(&self) -> ReceiverStats {
        let s = &self.shared.stats;
        ReceiverStats {
            packets: s.packets.load(Ordering::Relaxed),
            data: s.data.load(Ordering::Relaxed),
            out_of_sequence: s.out_of_sequence.load(Ordering::Relaxed),
            terminated: s.terminated.load(Ordering::Relaxed),
            ignored: s.ignored.load(Ordering::Relaxed),
            syncs: s.syncs.load(Ordering::Relaxed),
            slot_priorities: s.slot_priorities.load(Ordering::Relaxed),
            errors: s.errors.load(Ordering::Relaxed),
        }
    }

    /// Stop the thread and wait for it.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for SacnReceiver {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A data frame held back until its sync packet arrives.
struct PendingFrame {
    universe: UniverseId,
    data: Vec<u8>,
    priority: u8,
}

struct Worker {
    shared: Arc<Shared>,
    store: DmxStore,
    accept_preview: bool,
    synchronization: bool,
    per_slot_priority: bool,
    /// Last sequence number per (CID, universe).
    sequences: HashMap<([u8; 16], u16), (u8, Instant)>,
    /// Last sync packet per sync address.
    last_sync: HashMap<u16, Instant>,
    /// Held frames per sync address, keyed by (CID, sACN universe).
    pending: HashMap<u16, HashMap<([u8; 16], u16), PendingFrame>>,
    last_expire: Instant,
}

impl Worker {
    fn run(&mut self, stop: &AtomicBool) {
        let mut buf = [0u8; 1500];
        while !stop.load(Ordering::Relaxed) {
            match self.shared.socket.recv_from(&mut buf) {
                Ok((n, from)) => {
                    inc(&self.shared.stats.packets);
                    self.handle(&buf[..n], from);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => {
                    inc(&self.shared.stats.errors);
                    tracing::warn!("sACN recv error: {e}");
                    std::thread::sleep(RECV_TIMEOUT);
                }
            }
            if self.last_expire.elapsed() >= RECV_TIMEOUT {
                self.last_expire = Instant::now();
                self.store.expire(monotonic_now());
                // Forget sequence state of silent sources.
                self.sequences
                    .retain(|_, (_, t)| t.elapsed() < Duration::from_secs(10));
                self.last_sync.retain(|_, t| t.elapsed() < SYNC_TIMEOUT * 4);
            }
        }
    }

    fn handle(&mut self, bytes: &[u8], from: SocketAddr) {
        let packet = match SacnPacket::decode(bytes) {
            Ok(p) => p,
            Err(e) => {
                inc(&self.shared.stats.errors);
                tracing::trace!("ignoring sACN packet from {from}: {e}");
                return;
            }
        };
        match packet {
            SacnPacket::Data(p) => self.handle_data(&p),
            SacnPacket::Discovery(d) => {
                let src = DiscoveredSource {
                    cid: d.cid,
                    name: d.source_name,
                    from,
                    universes: d
                        .universes
                        .iter()
                        .filter_map(|u| crate::packet::universe_id(*u))
                        .collect(),
                };
                let mut map = lock(&self.shared.discovered);
                match map.get_mut(&d.cid) {
                    // Multi-page discovery: merge pages.
                    Some((existing, t)) if d.page > 0 => {
                        for u in src.universes {
                            if !existing.universes.contains(&u) {
                                existing.universes.push(u);
                            }
                        }
                        *t = Instant::now();
                    }
                    _ => {
                        map.insert(d.cid, (src, Instant::now()));
                    }
                }
            }
            SacnPacket::Sync(sync) => self.handle_sync(&sync),
        }
    }

    fn handle_data(&mut self, p: &DataPacket<'_>) {
        inc(&self.shared.stats.data);
        let Some(universe) = p.universe_id() else {
            inc(&self.shared.stats.ignored);
            return;
        };
        let key = (p.cid, p.universe);
        if let Some((last, _)) = self.sequences.get(&key)
            && !sequence_ok(*last, p.sequence)
        {
            inc(&self.shared.stats.out_of_sequence);
            return;
        }
        self.sequences.insert(key, (p.sequence, Instant::now()));
        let source = SourceId::Sacn(p.cid);
        if p.options & OPT_STREAM_TERMINATED != 0 {
            inc(&self.shared.stats.terminated);
            self.sequences.remove(&key);
            for frames in self.pending.values_mut() {
                frames.remove(&key);
            }
            self.store.remove_source(source, universe);
            return;
        }
        if p.preview() && !self.accept_preview {
            inc(&self.shared.stats.ignored);
            return;
        }
        match p.start_code {
            START_CODE_DMX => {}
            START_CODE_PER_SLOT_PRIORITY if self.per_slot_priority => {
                inc(&self.shared.stats.slot_priorities);
                self.store
                    .set_slot_priorities(source, universe, Some(p.data));
                return;
            }
            _ => {
                inc(&self.shared.stats.ignored);
                return;
            }
        }
        let priority = p.priority.min(MAX_PRIORITY);
        if self.synchronization && p.sync_address != 0 {
            let addr = p.sync_address;
            if let Err(e) = self.shared.join_group(multicast_addr(addr)) {
                tracing::debug!("sACN: joining sync universe {addr} failed: {e}");
            }
            let active = self
                .last_sync
                .get(&addr)
                .is_some_and(|t| t.elapsed() < SYNC_TIMEOUT);
            if active || p.options & OPT_FORCE_SYNC != 0 {
                self.pending.entry(addr).or_default().insert(
                    key,
                    PendingFrame {
                        universe,
                        data: p.data.to_vec(),
                        priority,
                    },
                );
                return;
            }
        }
        self.store.submit(source, universe, p.data, priority);
    }

    fn handle_sync(&mut self, sync: &SyncPacket) {
        inc(&self.shared.stats.syncs);
        if !self.synchronization || sync.sync_address == 0 {
            return;
        }
        self.last_sync.insert(sync.sync_address, Instant::now());
        if let Some(frames) = self.pending.remove(&sync.sync_address) {
            for ((cid, _), f) in frames {
                self.store
                    .submit(SourceId::Sacn(cid), f.universe, &f.data, f.priority);
            }
        }
    }
}

/// Sends sACN data (test tools, pattern generators).
pub struct SacnSender {
    socket: UdpSocket,
    cid: [u8; 16],
    name: String,
    sequence: HashMap<u16, u8>,
    sync_sequence: HashMap<u16, u8>,
    /// Destination port (default 5568).
    pub port: u16,
}

impl SacnSender {
    /// Bind to `bind` (port 0 for ephemeral). Multicast loopback is enabled
    /// so local receivers see the data.
    pub fn new(bind: SocketAddrV4, cid: [u8; 16], name: &str) -> io::Result<Self> {
        let socket = UdpSocket::bind(bind)?;
        socket.set_multicast_loop_v4(true)?;
        socket.set_multicast_ttl_v4(8)?;
        if !bind.ip().is_unspecified() {
            // Send multicast out of the bound interface.
            let s = socket2::SockRef::from(&socket);
            s.set_multicast_if_v4(bind.ip())?;
        }
        Ok(Self {
            socket,
            cid,
            name: name.to_string(),
            sequence: HashMap::new(),
            sync_sequence: HashMap::new(),
            port: SACN_PORT,
        })
    }

    /// Create with a random CID.
    pub fn with_random_cid(bind: SocketAddrV4, name: &str) -> io::Result<Self> {
        Self::new(bind, *uuid::Uuid::new_v4().as_bytes(), name)
    }

    pub fn cid(&self) -> [u8; 16] {
        self.cid
    }

    fn next_seq(&mut self, u: u16) -> u8 {
        let s = self.sequence.entry(u).or_insert(0);
        *s = s.wrapping_add(1);
        *s
    }

    fn dest(&self, universe: u16, target: Option<SocketAddr>) -> SocketAddr {
        target.unwrap_or_else(|| {
            SocketAddr::V4(SocketAddrV4::new(multicast_addr(universe), self.port))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn send_raw(
        &mut self,
        universe: UniverseId,
        data: &[u8],
        priority: u8,
        options: u8,
        start_code: u8,
        sync_address: u16,
        target: Option<SocketAddr>,
    ) -> io::Result<()> {
        let u = sacn_universe(universe).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "universe out of sACN range")
        })?;
        let packet = DataPacket {
            cid: self.cid,
            source_name: self.name.clone(),
            priority,
            sync_address,
            sequence: self.next_seq(u),
            options,
            universe: u,
            start_code,
            data,
        };
        let dest = self.dest(u, target);
        self.socket.send_to(&packet.encode(), dest).map(|_| ())
    }

    /// Send a data packet. `target = None` sends to the universe's
    /// multicast group.
    pub fn send(
        &mut self,
        universe: UniverseId,
        data: &[u8],
        priority: u8,
        target: Option<SocketAddr>,
    ) -> io::Result<()> {
        self.send_raw(universe, data, priority, 0, START_CODE_DMX, 0, target)
    }

    /// Send a data packet that receivers hold until a sync packet for the
    /// 1-based `sync_universe` arrives (see [`send_sync`](Self::send_sync)).
    pub fn send_synchronized(
        &mut self,
        universe: UniverseId,
        data: &[u8],
        priority: u8,
        sync_universe: u16,
        target: Option<SocketAddr>,
    ) -> io::Result<()> {
        self.send_raw(
            universe,
            data,
            priority,
            0,
            START_CODE_DMX,
            sync_universe,
            target,
        )
    }

    /// Send a synchronization packet for the 1-based `sync_universe`
    /// (`target = None`: its multicast group).
    pub fn send_sync(&mut self, sync_universe: u16, target: Option<SocketAddr>) -> io::Result<()> {
        // Sync packets have their own sequence per sync address.
        let seq = self.sync_sequence.entry(sync_universe).or_insert(0);
        *seq = seq.wrapping_add(1);
        let seq = *seq;
        let packet = SyncPacket {
            cid: self.cid,
            sequence: seq,
            sync_address: sync_universe,
        };
        let dest = self.dest(sync_universe, target);
        self.socket.send_to(&packet.encode(), dest).map(|_| ())
    }

    /// Send per-slot priorities (start code 0xDD, 0 = slot not driven,
    /// 1..=200).
    pub fn send_slot_priorities(
        &mut self,
        universe: UniverseId,
        priorities: &[u8],
        target: Option<SocketAddr>,
    ) -> io::Result<()> {
        self.send_raw(
            universe,
            priorities,
            100,
            0,
            START_CODE_PER_SLOT_PRIORITY,
            0,
            target,
        )
    }

    /// Send stream-terminated packets (3 times, as per the spec).
    pub fn terminate(
        &mut self,
        universe: UniverseId,
        target: Option<SocketAddr>,
    ) -> io::Result<()> {
        for _ in 0..3 {
            self.send_raw(
                universe,
                &[],
                100,
                OPT_STREAM_TERMINATED,
                START_CODE_DMX,
                0,
                target,
            )?;
        }
        Ok(())
    }

    /// Send universe discovery pages.
    pub fn send_discovery(
        &self,
        universes: &[UniverseId],
        target: Option<SocketAddr>,
    ) -> io::Result<()> {
        let list: Vec<u16> = universes.iter().filter_map(|u| sacn_universe(*u)).collect();
        let dest = self.dest(DISCOVERY_UNIVERSE, target);
        for page in DiscoveryPacket::pages(self.cid, &self.name, &list) {
            self.socket.send_to(&page.encode(), dest)?;
        }
        Ok(())
    }
}
