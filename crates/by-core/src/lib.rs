//! Beamyard core data model.
//!
//! Conventions (see `docs/adr/0003-coordinates-and-units.md`):
//! - lengths in **meters**, angles in **degrees** unless stated otherwise
//! - **Z-up, right-handed** world space (same as MVR/GDTF)
//! - DMX universes are 0-based (Art-Net 15-bit port address), channels 1..=512

pub mod command;
pub mod control;
pub mod dmx;
pub mod project;
pub mod scene;

pub use command::{CommandError, History, SceneCommand};
pub use dmx::{DmxAddress, UNIVERSE_SIZE, UniverseId};
pub use scene::{ObjectId, ObjectKind, Scene, SceneObject, Transform};
