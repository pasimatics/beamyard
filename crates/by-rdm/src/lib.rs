//! RDM (ANSI E1.20) for Beamyard: message codec and virtual responders.
//!
//! Every patched virtual fixture can be exposed as an RDM responder with a
//! stable UID in the ESTA prototype manufacturer range (`7FF0:xxxxxxxx`,
//! device id derived from the fixture's `ObjectId`). Controllers reach them
//! via RDM over Art-Net (see `by-artnet`), discover them (TOD), read
//! DEVICE_INFO, labels and personalities (GDTF modes), and can SET the
//! start address, personality, label and identify state. SETs are reported
//! as [`RdmChange`] events for the application to apply.
//!
//! - [`message`] – codec (checksum, UIDs, command classes, PIDs, NACKs,
//!   discovery responses).
//! - [`responder`] – [`ResponderInfo`] (plain description),
//!   [`VirtualResponder`], [`ResponderSet`].
//! - [`scene`] – build the responder list from a `by_core::Scene`, map
//!   changes back to `SceneCommand`s.
//!
//! Pure Rust, no I/O, wasm-compatible.

pub mod message;
pub mod responder;
pub mod scene;
pub mod uid;

pub use message::{
    CommandClass, NackReason, RdmError, RdmMessage, ResponseType, category, checksum,
    decode_discovery_response, encode_discovery_response, pid,
};
pub use responder::{
    DeviceInfo, Personality, RdmChange, RdmChangeKind, RdmOutcome, RdmReply, ResponderInfo,
    ResponderSet, VirtualResponder,
};
pub use scene::{
    FixtureTypeInfo, change_to_command, object_for_tag, responders_from_scene, tag_of,
};
pub use uid::{BEAMYARD_MANUFACTURER, Uid};
