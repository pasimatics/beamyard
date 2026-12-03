//! DMX universe store, merging and snapshots.
//!
//! [`DmxStore`] is the single place where incoming DMX (Art-Net, sACN, the
//! web bridge, local tools) is collected and merged. It is cheap to clone
//! (an `Arc` inside), `Send + Sync`, uses no threads and is wasm-compatible.
//!
//! # Merging
//! Every universe keeps the last frame per [`SourceId`]. The output of a
//! universe is computed as follows:
//! - only sources with the **highest priority** take part,
//! - if several sources share that priority, slots are merged **HTP**
//!   (highest takes precedence) per slot.
//!
//! Sources may additionally carry **per-slot priorities** (sACN start code
//! 0xDD, see [`DmxStore::set_slot_priorities`]). Then the rules above are
//! applied per slot, using the slot priority instead of the source
//! priority; a slot priority of 0 means "this source does not drive this
//! slot". Slots no source drives output 0.
//!
//! # Time
//! wasm has no `Instant`, so time is passed in explicitly as a [`Duration`]
//! on a monotonic clock chosen by the caller ([`DmxStore::submit_at`],
//! [`DmxStore::expire`]). On native targets [`monotonic_now`] provides a
//! process-wide clock that all receivers share; [`DmxStore::submit`] uses it.
//! On wasm, [`DmxStore::submit`] stamps with the latest time the store has
//! seen.
//!
//! Sources that have not sent for longer than the source timeout (default
//! 2.5 s, like sACN) are dropped by [`DmxStore::expire`]. When the last source
//! of a universe disappears the universe keeps its last output
//! ("hold last look").

pub mod wire;

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub use by_core::{UNIVERSE_SIZE, UniverseId};

/// Default source timeout (E1.31 "network data loss" timeout).
pub const DEFAULT_SOURCE_TIMEOUT: Duration = Duration::from_millis(2500);

/// Default priority for sources without a priority concept (Art-Net).
/// Matches the sACN default priority.
pub const DEFAULT_PRIORITY: u8 = 100;

/// Identifies a sender of DMX data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceId {
    /// Art-Net node/controller, identified by its IP address (as per the
    /// Art-Net merge rules).
    ArtNet(IpAddr),
    /// sACN source, identified by its 16-byte CID.
    Sacn([u8; 16]),
    /// Data received from the web bridge (browser side).
    Bridge,
    /// A local producer (tests, test pattern generators, the editor, ...).
    Local(u32),
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceId::ArtNet(ip) => write!(f, "artnet:{ip}"),
            SourceId::Sacn(cid) => {
                write!(f, "sacn:")?;
                for b in cid {
                    write!(f, "{b:02x}")?;
                }
                Ok(())
            }
            SourceId::Bridge => write!(f, "bridge"),
            SourceId::Local(n) => write!(f, "local:{n}"),
        }
    }
}

/// Information about one source of a universe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    pub id: SourceId,
    pub priority: u8,
    /// Time of the last frame from this source (store clock).
    pub last_seen: Duration,
    /// Number of frames received from this source.
    pub packet_count: u64,
    /// The source currently sends per-slot priorities.
    pub slot_priorities: bool,
}

/// Statistics of one universe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniverseStats {
    /// Total frames submitted for this universe.
    pub packet_count: u64,
    /// Source of the most recent frame.
    pub last_source: Option<SourceId>,
    /// Currently active (not expired) sources.
    pub sources: Vec<SourceInfo>,
    /// Store generation at which the merged output last changed.
    pub changed_at: u64,
}

struct SourceEntry {
    id: SourceId,
    priority: u8,
    last_seen: Duration,
    packet_count: u64,
    data: [u8; UNIVERSE_SIZE],
    /// `false` while only per-slot priorities were received.
    has_data: bool,
    /// Per-slot priorities and when they were last received.
    slot_priority: Option<(Box<[u8; UNIVERSE_SIZE]>, Duration)>,
}

impl SourceEntry {
    fn new(id: SourceId, priority: u8, now: Duration) -> Self {
        Self {
            id,
            priority,
            last_seen: now,
            packet_count: 0,
            data: [0; UNIVERSE_SIZE],
            has_data: false,
            slot_priority: None,
        }
    }
}

struct UniverseState {
    output: [u8; UNIVERSE_SIZE],
    sources: Vec<SourceEntry>,
    packet_count: u64,
    last_source: Option<SourceId>,
    changed_at: u64,
}

impl UniverseState {
    fn new() -> Self {
        Self {
            output: [0; UNIVERSE_SIZE],
            sources: Vec::new(),
            packet_count: 0,
            last_source: None,
            changed_at: 0,
        }
    }

    /// Recompute the merged output. Returns `true` if it changed.
    fn remerge(&mut self) -> bool {
        let Some(max_prio) = self
            .sources
            .iter()
            .filter(|s| s.has_data)
            .map(|s| s.priority)
            .max()
        else {
            // No sources left: hold last look.
            return false;
        };
        if self
            .sources
            .iter()
            .any(|s| s.has_data && s.slot_priority.is_some())
        {
            return self.remerge_per_slot();
        }
        let mut out = [0u8; UNIVERSE_SIZE];
        let mut first = true;
        for s in self
            .sources
            .iter()
            .filter(|s| s.has_data && s.priority == max_prio)
        {
            if first {
                out = s.data;
                first = false;
            } else {
                for (o, v) in out.iter_mut().zip(s.data.iter()) {
                    *o = (*o).max(*v);
                }
            }
        }
        if out != self.output {
            self.output = out;
            true
        } else {
            false
        }
    }

    /// Per-slot merge when at least one source sends slot priorities.
    fn remerge_per_slot(&mut self) -> bool {
        let mut out = [0u8; UNIVERSE_SIZE];
        for (i, o) in out.iter_mut().enumerate() {
            let mut best: Option<(u8, u8)> = None; // (priority, value)
            for s in self.sources.iter().filter(|s| s.has_data) {
                let p = match &s.slot_priority {
                    Some((sp, _)) if sp[i] == 0 => continue,
                    Some((sp, _)) => sp[i],
                    None => s.priority,
                };
                let v = s.data[i];
                best = match best {
                    Some((bp, bv)) if bp > p || (bp == p && bv >= v) => Some((bp, bv)),
                    _ => Some((p, v)),
                };
            }
            *o = best.map_or(0, |(_, v)| v);
        }
        if out != self.output {
            self.output = out;
            true
        } else {
            false
        }
    }
}

struct Inner {
    universes: BTreeMap<UniverseId, UniverseState>,
    generation: u64,
    clock: Duration,
    timeout: Duration,
}

impl Inner {
    fn bump(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }
}

/// Thread-safe, cheaply clonable store of merged DMX universes.
#[derive(Clone)]
pub struct DmxStore {
    inner: Arc<Mutex<Inner>>,
}

impl Default for DmxStore {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for DmxStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.lock();
        f.debug_struct("DmxStore")
            .field("universes", &inner.universes.len())
            .field("generation", &inner.generation)
            .finish()
    }
}

impl DmxStore {
    /// Create an empty store with the default source timeout.
    pub fn new() -> Self {
        Self::with_source_timeout(DEFAULT_SOURCE_TIMEOUT)
    }

    /// Create an empty store with a custom source timeout.
    pub fn with_source_timeout(timeout: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                universes: BTreeMap::new(),
                generation: 0,
                clock: Duration::ZERO,
                timeout,
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while holding the lock cannot leave the data in an
        // inconsistent state that matters for DMX, so recover from poison.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Change the source timeout used by [`DmxStore::expire`].
    pub fn set_source_timeout(&self, timeout: Duration) {
        self.lock().timeout = timeout;
    }

    /// Submit a frame, stamped with the current time.
    ///
    /// On native targets the time is [`monotonic_now`]; on wasm it is the
    /// latest time the store has seen via [`submit_at`](Self::submit_at) or
    /// [`expire`](Self::expire).
    ///
    /// `data` may be shorter than 512 slots; the remaining slots of this
    /// source are 0. Longer data is truncated.
    pub fn submit(&self, source: SourceId, universe: UniverseId, data: &[u8], priority: u8) {
        #[cfg(not(target_arch = "wasm32"))]
        let now = monotonic_now();
        #[cfg(target_arch = "wasm32")]
        let now = self.lock().clock;
        self.submit_at(source, universe, data, priority, now);
    }

    /// Submit a frame stamped with `now` (store clock).
    pub fn submit_at(
        &self,
        source: SourceId,
        universe: UniverseId,
        data: &[u8],
        priority: u8,
        now: Duration,
    ) {
        let mut inner = self.lock();
        inner.clock = inner.clock.max(now);
        let is_new_universe = !inner.universes.contains_key(&universe);
        let next_gen = inner.generation + 1;
        let state = inner
            .universes
            .entry(universe)
            .or_insert_with(UniverseState::new);
        state.packet_count += 1;
        state.last_source = Some(source);

        let n = data.len().min(UNIVERSE_SIZE);
        let entry = match state.sources.iter().position(|s| s.id == source) {
            Some(i) => &mut state.sources[i],
            None => {
                state.sources.push(SourceEntry::new(source, priority, now));
                state.sources.last_mut().expect("just pushed")
            }
        };
        entry.has_data = true;
        entry.priority = priority;
        entry.last_seen = entry.last_seen.max(now);
        entry.packet_count += 1;
        entry.data[..n].copy_from_slice(&data[..n]);
        entry.data[n..].fill(0);

        let changed = state.remerge() || is_new_universe;
        if changed {
            state.changed_at = next_gen;
            inner.bump();
        }
    }

    /// Set (or with `None` clear) the per-slot priorities of a source
    /// (sACN start code 0xDD), stamped with `now` (store clock). Values are
    /// clamped to 200; missing slots are 0 ("not driven by this source").
    /// Per-slot priorities expire like sources: when none arrive for the
    /// source timeout, the source falls back to its universe priority.
    ///
    /// If the source has not sent data yet, the priorities are kept until
    /// it does (the source does not take part in the merge before).
    pub fn set_slot_priorities_at(
        &self,
        source: SourceId,
        universe: UniverseId,
        priorities: Option<&[u8]>,
        now: Duration,
    ) {
        let mut inner = self.lock();
        inner.clock = inner.clock.max(now);
        let next_gen = inner.generation + 1;
        let state = inner
            .universes
            .entry(universe)
            .or_insert_with(UniverseState::new);
        let entry = match state.sources.iter().position(|s| s.id == source) {
            Some(i) => &mut state.sources[i],
            None if priorities.is_none() => return,
            None => {
                state
                    .sources
                    .push(SourceEntry::new(source, DEFAULT_PRIORITY, now));
                state.sources.last_mut().expect("just pushed")
            }
        };
        entry.slot_priority = priorities.map(|p| {
            let mut a = Box::new([0u8; UNIVERSE_SIZE]);
            for (d, s) in a.iter_mut().zip(p) {
                *d = (*s).min(200);
            }
            (a, now)
        });
        if state.remerge() {
            state.changed_at = next_gen;
            inner.bump();
        }
    }

    /// [`set_slot_priorities_at`](Self::set_slot_priorities_at) with the
    /// current time (see [`submit`](Self::submit)).
    pub fn set_slot_priorities(
        &self,
        source: SourceId,
        universe: UniverseId,
        priorities: Option<&[u8]>,
    ) {
        #[cfg(not(target_arch = "wasm32"))]
        let now = monotonic_now();
        #[cfg(target_arch = "wasm32")]
        let now = self.lock().clock;
        self.set_slot_priorities_at(source, universe, priorities, now);
    }

    /// Remove a source from a universe (e.g. sACN stream terminated).
    /// Returns `true` if the source was present.
    pub fn remove_source(&self, source: SourceId, universe: UniverseId) -> bool {
        let mut inner = self.lock();
        let next_gen = inner.generation + 1;
        let Some(state) = inner.universes.get_mut(&universe) else {
            return false;
        };
        let before = state.sources.len();
        state.sources.retain(|s| s.id != source);
        if state.sources.len() == before {
            return false;
        }
        if state.remerge() {
            state.changed_at = next_gen;
            inner.bump();
        }
        true
    }

    /// Drop all sources that have not sent for longer than the source
    /// timeout, measured at `now`. Returns the number of sources removed.
    pub fn expire(&self, now: Duration) -> usize {
        let mut inner = self.lock();
        inner.clock = inner.clock.max(now);
        let timeout = inner.timeout;
        let mut removed = 0;
        let mut changed = Vec::new();
        for (uid, state) in inner.universes.iter_mut() {
            let before = state.sources.len();
            state
                .sources
                .retain(|s| now.saturating_sub(s.last_seen) <= timeout);
            let n = before - state.sources.len();
            let mut stale_priorities = false;
            for s in &mut state.sources {
                if s.slot_priority
                    .as_ref()
                    .is_some_and(|(_, t)| now.saturating_sub(*t) > timeout)
                {
                    s.slot_priority = None;
                    stale_priorities = true;
                }
            }
            if n > 0 || stale_priorities {
                removed += n;
                if state.remerge() {
                    changed.push(*uid);
                }
            }
        }
        if !changed.is_empty() {
            let g = inner.bump();
            for uid in changed {
                if let Some(s) = inner.universes.get_mut(&uid) {
                    s.changed_at = g;
                }
            }
        }
        removed
    }

    /// Remove a universe completely. Returns `true` if it existed.
    pub fn remove_universe(&self, universe: UniverseId) -> bool {
        let mut inner = self.lock();
        let existed = inner.universes.remove(&universe).is_some();
        if existed {
            inner.bump();
        }
        existed
    }

    /// Copy of the merged output of a universe.
    pub fn snapshot(&self, universe: UniverseId) -> Option<[u8; UNIVERSE_SIZE]> {
        self.lock().universes.get(&universe).map(|s| s.output)
    }

    /// Copy the merged output of a universe into `out`. Returns `false` (and
    /// leaves `out` untouched) if the universe is unknown.
    pub fn read_into(&self, universe: UniverseId, out: &mut [u8; UNIVERSE_SIZE]) -> bool {
        match self.lock().universes.get(&universe) {
            Some(s) => {
                out.copy_from_slice(&s.output);
                true
            }
            None => false,
        }
    }

    /// All known universes, sorted.
    pub fn universes(&self) -> Vec<UniverseId> {
        self.lock().universes.keys().copied().collect()
    }

    /// Generation counter; bumps whenever any merged output changes or a
    /// universe appears/disappears.
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// Universes whose merged output changed after generation `since`,
    /// together with the current generation (pass it as `since` next time).
    pub fn changed_since(&self, since: u64) -> (Vec<UniverseId>, u64) {
        let inner = self.lock();
        let list = inner
            .universes
            .iter()
            .filter(|(_, s)| s.changed_at > since)
            .map(|(u, _)| *u)
            .collect();
        (list, inner.generation)
    }

    /// Statistics of a universe.
    pub fn stats(&self, universe: UniverseId) -> Option<UniverseStats> {
        self.lock().universes.get(&universe).map(|s| UniverseStats {
            packet_count: s.packet_count,
            last_source: s.last_source,
            changed_at: s.changed_at,
            sources: s
                .sources
                .iter()
                .map(|e| SourceInfo {
                    id: e.id,
                    priority: e.priority,
                    last_seen: e.last_seen,
                    packet_count: e.packet_count,
                    slot_priorities: e.slot_priority.is_some(),
                })
                .collect(),
        })
    }

    /// Latest time the store has seen (max of all `now` values passed in).
    pub fn clock(&self) -> Duration {
        self.lock().clock
    }
}

/// Process-wide monotonic clock (time since first call). Native only; all
/// native receivers use this so their timestamps are comparable.
#[cfg(not(target_arch = "wasm32"))]
pub fn monotonic_now() -> Duration {
    use std::sync::OnceLock;
    use std::time::Instant;
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: SourceId = SourceId::Local(1);
    const B: SourceId = SourceId::Local(2);
    const U: UniverseId = UniverseId(0);

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    #[test]
    fn short_data_zero_fills() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[1, 2, 3], 100, secs(0.0));
        let snap = s.snapshot(U).unwrap();
        assert_eq!(&snap[..4], &[1, 2, 3, 0]);
        s.submit_at(A, U, &[9], 100, secs(0.1));
        let snap = s.snapshot(U).unwrap();
        assert_eq!(&snap[..3], &[9, 0, 0]);
        assert!(s.snapshot(UniverseId(1)).is_none());
    }

    #[test]
    fn htp_on_equal_priority() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[10, 200, 0], 100, secs(0.0));
        s.submit_at(B, U, &[50, 100, 7], 100, secs(0.0));
        assert_eq!(&s.snapshot(U).unwrap()[..3], &[50, 200, 7]);
    }

    #[test]
    fn highest_priority_wins() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[255, 255], 100, secs(0.0));
        s.submit_at(B, U, &[1, 2], 150, secs(0.0));
        assert_eq!(&s.snapshot(U).unwrap()[..2], &[1, 2]);
        // B drops priority -> HTP with A again... A at 100, B at 50 -> A wins
        s.submit_at(B, U, &[1, 2], 50, secs(0.1));
        assert_eq!(&s.snapshot(U).unwrap()[..2], &[255, 255]);
    }

    #[test]
    fn expire_drops_old_sources_and_holds_last_look() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[10], 100, secs(0.0));
        s.submit_at(B, U, &[20], 200, secs(2.0));
        assert_eq!(s.snapshot(U).unwrap()[0], 20);
        assert_eq!(s.expire(secs(2.4)), 0);
        // B expires (last seen 2.0 + 2.5 < 4.6), A already expired at 2.6
        assert_eq!(s.expire(secs(4.6)), 2);
        // Hold last look.
        assert_eq!(s.snapshot(U).unwrap()[0], 20);
        assert!(s.stats(U).unwrap().sources.is_empty());
    }

    #[test]
    fn expire_falls_back_to_lower_priority() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[10], 100, secs(0.0));
        s.submit_at(B, U, &[20], 200, secs(0.0));
        s.submit_at(A, U, &[11], 100, secs(2.0));
        s.expire(secs(3.0));
        assert_eq!(s.snapshot(U).unwrap()[0], 11);
    }

    #[test]
    fn remove_source_remerges() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[10], 100, secs(0.0));
        s.submit_at(B, U, &[20], 200, secs(0.0));
        assert!(s.remove_source(B, U));
        assert!(!s.remove_source(B, U));
        assert_eq!(s.snapshot(U).unwrap()[0], 10);
    }

    #[test]
    fn generation_and_changed_since() {
        let s = DmxStore::new();
        let g0 = s.generation();
        s.submit_at(A, U, &[1], 100, secs(0.0));
        let g1 = s.generation();
        assert!(g1 > g0);
        // Same data -> no change.
        s.submit_at(A, U, &[1], 100, secs(0.1));
        assert_eq!(s.generation(), g1);
        s.submit_at(A, UniverseId(5), &[0], 100, secs(0.1));
        let (changed, g2) = s.changed_since(g1);
        assert_eq!(changed, vec![UniverseId(5)]);
        let (all, _) = s.changed_since(0);
        assert_eq!(all, vec![U, UniverseId(5)]);
        assert_eq!(s.changed_since(g2).0, vec![]);
        assert_eq!(s.universes(), vec![U, UniverseId(5)]);
    }

    #[test]
    fn stats_and_read_into() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[1], 100, secs(0.0));
        s.submit_at(B, U, &[2], 100, secs(0.0));
        s.submit_at(B, U, &[3], 100, secs(0.0));
        let st = s.stats(U).unwrap();
        assert_eq!(st.packet_count, 3);
        assert_eq!(st.last_source, Some(B));
        assert_eq!(st.sources.len(), 2);
        let mut buf = [0u8; 512];
        assert!(s.read_into(U, &mut buf));
        assert_eq!(buf[0], 3);
        assert!(!s.read_into(UniverseId(9), &mut buf));
    }

    #[test]
    fn clone_shares_state_and_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<DmxStore>();
        let s = DmxStore::new();
        let c = s.clone();
        c.submit(A, U, &[42], 100);
        assert_eq!(s.snapshot(U).unwrap()[0], 42);
    }

    #[test]
    fn source_display() {
        assert_eq!(SourceId::Local(3).to_string(), "local:3");
        assert_eq!(
            SourceId::ArtNet("10.0.0.1".parse().unwrap()).to_string(),
            "artnet:10.0.0.1"
        );
    }

    #[test]
    fn per_slot_priority() {
        let s = DmxStore::new();
        s.submit_at(A, U, &[10, 10, 10], 100, secs(0.0));
        s.submit_at(B, U, &[50, 50, 50], 100, secs(0.0));
        assert_eq!(&s.snapshot(U).unwrap()[..3], &[50, 50, 50]);
        // A: slot 1 at 150 (wins), slot 2 at 100 (HTP with B), slot 3
        // not driven.
        s.set_slot_priorities_at(A, U, Some(&[150, 100, 0]), secs(0.1));
        assert_eq!(&s.snapshot(U).unwrap()[..3], &[10, 50, 50]);
        assert!(s.stats(U).unwrap().sources[0].slot_priorities);
        // B: only drives slot 3 (and slot 2 at low priority).
        s.set_slot_priorities_at(B, U, Some(&[0, 1, 255]), secs(0.1));
        assert_eq!(&s.snapshot(U).unwrap()[..3], &[10, 10, 50]);
        // Slot 4: nobody drives it.
        assert_eq!(s.snapshot(U).unwrap()[3], 0);
        // Clearing falls back to universe priorities.
        s.set_slot_priorities_at(A, U, None, secs(0.2));
        s.set_slot_priorities_at(B, U, None, secs(0.2));
        assert_eq!(&s.snapshot(U).unwrap()[..3], &[50, 50, 50]);
    }

    #[test]
    fn slot_priorities_before_data_and_expiry() {
        let s = DmxStore::new();
        // Priorities first: the source does not merge without data.
        s.set_slot_priorities_at(A, U, Some(&[200]), secs(0.0));
        s.submit_at(B, U, &[7], 100, secs(0.0));
        assert_eq!(s.snapshot(U).unwrap()[0], 7);
        s.submit_at(A, U, &[3], 100, secs(0.1));
        assert_eq!(s.snapshot(U).unwrap()[0], 3);
        // Data keeps coming, 0xDD stops -> priorities expire.
        s.submit_at(A, U, &[3], 100, secs(2.0));
        s.submit_at(B, U, &[7], 100, secs(2.0));
        s.submit_at(A, U, &[3], 100, secs(2.8));
        s.submit_at(B, U, &[7], 100, secs(2.8));
        s.expire(secs(2.9));
        assert_eq!(s.snapshot(U).unwrap()[0], 7);
        assert!(!s.stats(U).unwrap().sources[0].slot_priorities);
    }
}
