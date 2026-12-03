//! Art-Net 4: packet codec, receiver, ArtPoll replies, ArtSync, ArtAddress,
//! RDM (virtual responders via `by-rdm`), scanner and sender.
//!
//! The [`packet`] module is a pure codec and compiles for wasm. Everything
//! that touches sockets or threads lives in [`net`] and is native-only.

pub mod packet;
pub mod rdm;

#[cfg(not(target_arch = "wasm32"))]
pub mod net;

pub use packet::{
    ARTNET_PORT, ArtAddress, ArtDmx, ArtNetError, ArtNetPacket, ArtPoll, ArtPollReply, ArtRdm,
    ArtSync, ArtTodControl, ArtTodData, ArtTodRequest, NodeInfo, OpCode, POLL_REPLY_LEN,
    PROTOCOL_VERSION,
};

pub use rdm::RdmHandler;

#[cfg(not(target_arch = "wasm32"))]
pub use net::{
    ArtNetReceiver, ArtNetScanner, ArtNetSender, DiscoveredNode, ReceiverConfig, ReceiverStats,
};
