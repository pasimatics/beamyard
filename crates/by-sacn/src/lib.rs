//! sACN / E1.31: packet codec, multicast/unicast receiver with priority
//! merging (via [`by_dmx::DmxStore`]) and a sender for tests and tools.
//!
//! sACN universes are 1-based on the wire; they map onto
//! `UniverseId(n - 1)` (see [`packet::universe_id`]).
//!
//! The [`packet`] module is a pure codec and compiles for wasm; [`net`] is
//! native-only.

pub mod packet;

#[cfg(not(target_arch = "wasm32"))]
pub mod net;

pub use packet::{
    DataPacket, DiscoveryPacket, SACN_PORT, SacnError, SacnPacket, SyncPacket, sacn_universe,
    universe_id,
};

#[cfg(not(target_arch = "wasm32"))]
pub use net::{
    DiscoveredSource, ReceiverConfig, ReceiverStats, START_CODE_DMX, START_CODE_PER_SLOT_PRIORITY,
    SacnReceiver, SacnSender, multicast_addr, multicast_addr_for,
};
