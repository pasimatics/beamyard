//! RDM over Art-Net: virtual responders behind the receiver's ports
//! (pure logic, wasm-compatible; the socket side is in [`crate::net`]).
//!
//! - ArtTodRequest / ArtTodControl(AtcFlush) → ArtTodData pages with the
//!   UIDs of the responders patched to the requested port-address.
//! - ArtRdm (ArProcess) → the request is routed to the responders of that
//!   port-address; the response is returned as ArtRdm with the same
//!   Net/Address.
//!
//! [`RdmHandler`] is cheap to clone and shared between the app (which
//! updates the responder list when the patch changes and drains
//! [`RdmChange`] events) and the receiver thread.

use crate::packet::{ArtRdm, ArtTodData, NodeInfo};
use by_core::UniverseId;
use by_rdm::{RdmChange, RdmMessage, RdmReply, ResponderInfo, ResponderSet, Uid};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

/// RDM standard version in ArtTodData/ArtRdm (`0x01` = E1.20 2006+).
pub const RDM_VERSION: u8 = 0x01;
/// Maximum UIDs per ArtTodData packet.
pub const TOD_UIDS_PER_PACKET: usize = 200;
/// Maximum number of queued, undrained [`RdmChange`]s (oldest dropped).
pub const MAX_QUEUED_CHANGES: usize = 1024;

#[derive(Default)]
struct State {
    set: ResponderSet,
    changes: VecDeque<RdmChange>,
    /// Universes whose TOD changed since the receiver last looked.
    tod_dirty: Vec<UniverseId>,
}

/// Shared RDM responder state for an Art-Net receiver.
#[derive(Clone, Default)]
pub struct RdmHandler {
    inner: Arc<Mutex<State>>,
}

impl std::fmt::Debug for RdmHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdmHandler")
            .field("responders", &self.lock().set.len())
            .finish()
    }
}

impl RdmHandler {
    pub fn new(list: Vec<ResponderInfo>) -> Self {
        let h = Self::default();
        h.set_responders(list);
        h
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replace the responder list (call whenever the patch changes).
    /// Universes whose TOD changed are announced to subscribed controllers
    /// by the receiver.
    pub fn set_responders(&self, list: Vec<ResponderInfo>) {
        let mut st = self.lock();
        let before = tods(&st.set);
        st.set.set(list);
        let after = tods(&st.set);
        let mut dirty: Vec<UniverseId> = before
            .keys()
            .chain(after.keys())
            .filter(|u| before.get(u) != after.get(u))
            .copied()
            .collect();
        dirty.sort();
        dirty.dedup();
        for u in dirty {
            if !st.tod_dirty.contains(&u) {
                st.tod_dirty.push(u);
            }
        }
    }

    /// Drain the changes requested via RDM SET since the last call.
    pub fn take_changes(&self) -> Vec<RdmChange> {
        self.lock().changes.drain(..).collect()
    }

    /// Current table of devices of a universe.
    pub fn tod(&self, universe: UniverseId) -> Vec<Uid> {
        self.lock().set.tod(universe)
    }

    /// Universes with at least one responder.
    pub fn universes(&self) -> Vec<UniverseId> {
        self.lock().set.universes()
    }

    /// Run `f` on the responder set (inspection, tests, direct requests).
    pub fn with_responders<R>(&self, f: impl FnOnce(&mut ResponderSet) -> R) -> R {
        f(&mut self.lock().set)
    }

    /// Universes whose TOD changed since the last call (consumed by the
    /// receiver to send unsolicited ArtTodData).
    pub fn take_tod_dirty(&self) -> Vec<UniverseId> {
        std::mem::take(&mut self.lock().tod_dirty)
    }

    /// Whether the node should answer TOD requests for `universe`: it is
    /// one of the node's ports or has responders.
    pub fn serves(&self, node: &NodeInfo, universe: UniverseId) -> bool {
        node.ports.contains(&universe) || !self.lock().set.tod(universe).is_empty()
    }

    /// ArtTodData packets (≤ 200 UIDs each, `block_count` = packet index)
    /// for `universe`, addressed with the port's BindIndex/port number from
    /// `node` (BindIndex 1, port 1 if the universe is not a node port).
    pub fn tod_data(&self, node: &NodeInfo, universe: UniverseId) -> Vec<ArtTodData> {
        let uids = self.tod(universe);
        let (bind_index, port) = node.port_of(universe).unwrap_or((1, 1));
        let total = uids.len().min(u16::MAX as usize) as u16;
        let chunks: Vec<&[Uid]> = if uids.is_empty() {
            vec![&[]]
        } else {
            uids.chunks(TOD_UIDS_PER_PACKET).collect()
        };
        chunks
            .into_iter()
            .enumerate()
            .map(|(i, chunk)| ArtTodData {
                rdm_version: RDM_VERSION,
                port,
                bind_index,
                net: (universe.0 >> 8) as u8 & 0x7F,
                command_response: 0x00, // TodFull
                address: (universe.0 & 0xFF) as u8,
                uid_total: total,
                block_count: i.min(255) as u8,
                uids: chunk.iter().map(|u| u.to_bytes()).collect(),
            })
            .collect()
    }

    /// Handle an ArtRdm request. Returns the ArtRdm response (if the
    /// request was addressed to exactly one of our responders on that
    /// port-address); SET changes are queued for [`take_changes`].
    ///
    /// [`take_changes`]: Self::take_changes
    pub fn handle_art_rdm(&self, req: &ArtRdm) -> Option<ArtRdm> {
        if req.command != 0x00 {
            return None; // only ArProcess is defined
        }
        let msg = match RdmMessage::decode(&req.rdm) {
            Ok(m) => m,
            Err(e) => {
                tracing::debug!("invalid RDM in ArtRdm: {e}");
                return None;
            }
        };
        let mut st = self.lock();
        let out = st.set.handle(Some(req.universe()), &msg);
        for c in out.changes {
            if st.changes.len() >= MAX_QUEUED_CHANGES {
                st.changes.pop_front();
            }
            st.changes.push_back(c);
        }
        drop(st);
        // Discovery responses are not carried by ArtRdm (the node does
        // discovery itself and reports the TOD).
        out.replies.into_iter().find_map(|r| match r {
            RdmReply::Message(m) => Some(ArtRdm {
                rdm_version: RDM_VERSION,
                fifo_avail: 0,
                fifo_max: 0,
                net: req.net,
                command: 0x00,
                address: req.address,
                rdm: m.encode_without_start_code(),
            }),
            RdmReply::DiscoveryResponse(_) => None,
        })
    }
}

fn tods(set: &ResponderSet) -> BTreeMap<UniverseId, Vec<Uid>> {
    let mut map: BTreeMap<UniverseId, Vec<Uid>> = BTreeMap::new();
    for r in set.iter() {
        if let Some(u) = r.info.universe() {
            map.entry(u).or_default().push(r.info.uid);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::DmxAddress;
    use by_rdm::{CommandClass, DeviceInfo, Personality, RdmChangeKind, pid};

    fn info(dev: u32, universe: u16) -> ResponderInfo {
        ResponderInfo {
            personalities: vec![Personality::new("Mode", 12)],
            personality: 1,
            address: Some(DmxAddress::new(universe, 1).unwrap()),
            ..ResponderInfo::new(Uid::new(0x7FF0, dev), "Fixture")
        }
    }

    #[test]
    fn tod_paging() {
        let list: Vec<_> = (0..450).map(|i| info(i, 0x105)).collect();
        let h = RdmHandler::new(list);
        let node = NodeInfo {
            ports: vec![UniverseId(0x104), UniverseId(0x105)],
            ..Default::default()
        };
        let pages = h.tod_data(&node, UniverseId(0x105));
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0].uids.len(), 200);
        assert_eq!(pages[2].uids.len(), 50);
        assert!(pages.iter().all(|p| p.uid_total == 450));
        assert_eq!(pages[2].block_count, 2);
        assert_eq!((pages[0].net, pages[0].address), (1, 5));
        assert_eq!((pages[0].bind_index, pages[0].port), (1, 2));
        assert_eq!(pages[0].universe(), UniverseId(0x105));
        let empty = h.tod_data(&node, UniverseId(0x104));
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].uid_total, 0);
        assert!(h.serves(&node, UniverseId(0x104)));
        assert!(!h.serves(&node, UniverseId(7)));
    }

    #[test]
    fn art_rdm_roundtrip_and_changes() {
        let h = RdmHandler::new(vec![info(1, 3)]);
        let ctrl = Uid::new(0x4142, 1);
        let req = |cc, p, data| ArtRdm {
            rdm_version: 1,
            net: 0,
            address: 3,
            rdm: RdmMessage::request(Uid::new(0x7FF0, 1), ctrl, 5, cc, p, data)
                .encode_without_start_code(),
            ..Default::default()
        };
        let resp = h
            .handle_art_rdm(&req(CommandClass::Get, pid::DEVICE_INFO, vec![]))
            .unwrap();
        assert_eq!(resp.universe(), UniverseId(3));
        let m = RdmMessage::decode(&resp.rdm).unwrap();
        assert_eq!(m.dest, ctrl);
        assert_eq!(DeviceInfo::parse(&m.data).unwrap().footprint, 12);
        // Wrong universe: nothing.
        let mut other = req(CommandClass::Get, pid::DEVICE_INFO, vec![]);
        other.address = 4;
        assert!(h.handle_art_rdm(&other).is_none());
        // SET -> change queued.
        h.handle_art_rdm(&req(CommandClass::Set, pid::DMX_START_ADDRESS, vec![0, 42]))
            .unwrap();
        let ch = h.take_changes();
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].kind, RdmChangeKind::StartAddress(42));
        assert!(h.take_changes().is_empty());
    }

    #[test]
    fn tod_dirty_tracking() {
        let h = RdmHandler::new(vec![info(1, 0)]);
        assert_eq!(h.take_tod_dirty(), vec![UniverseId(0)]);
        h.set_responders(vec![info(1, 0)]);
        assert!(h.take_tod_dirty().is_empty());
        h.set_responders(vec![info(1, 2), info(2, 0)]);
        assert_eq!(h.take_tod_dirty(), vec![UniverseId(0), UniverseId(2)]);
    }
}
