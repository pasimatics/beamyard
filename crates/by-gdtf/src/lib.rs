//! GDTF (DIN SPEC 15800, GDTF 1.0–1.2) and MVR parser.
//!
//! - [`FixtureType::from_gdtf_bytes`] reads a `.gdtf` archive,
//!   [`FixtureType::from_description_xml`] a bare `description.xml`.
//! - [`mvr::MvrScene::from_bytes`] reads an `.mvr` archive,
//!   [`mvr_write::MvrWriter`] writes one (with [`glb::write_glb`] for
//!   embedded meshes).
//!
//! - [`model_mesh::ModelMesh`] reads model meshes (`.glb`, `.3ds`);
//!   [`FixtureType::model_mesh`] loads a GDTF model sized to its dimensions.
//!
//! Parsers take bytes (no file system access) and are WASM compatible.
//! Units: meters, degrees, Z-up right-handed. GDTF geometry positions are
//! returned as [`glam::Affine3A`] in meters; MVR matrices (millimeters) are
//! converted to meters.
//!
//! Parsing is lenient: unknown elements and attributes are ignored, missing
//! optional values get the defaults from the spec, and consistency problems
//! are collected in [`FixtureType::warnings`] instead of failing.

mod archive;
mod attributes;
mod dmx_mode;
mod fixture_type;
mod geometry;
pub mod glb;
pub mod model_mesh;
pub mod mvr;
pub mod mvr_write;
mod physical;
mod values;
mod wheels;
mod xml;

pub use archive::{read_zip, write_gdtf, write_zip};
pub use attributes::{
    ActivationGroup, Attribute, AttributeDefinitions, FeatureGroup, PhysicalUnit,
};
pub use dmx_mode::{
    ChannelFunction, ChannelSet, DmxChannel, DmxMode, LogicalChannel, Master, Relation, Snap,
};
pub use fixture_type::{ChannelInstance, FixtureType};
pub use geometry::{Beam, BeamType, Break, Geometry, GeometryInstance, GeometryKind};
pub use model_mesh::{ModelMesh, ModelMeshError};
pub use physical::{ColorSpace, Emitter, Filter, Model, PhysicalDescriptions, PrimitiveType};
pub use values::{ColorCie, DmxValue, parse_gdtf_matrix, parse_gdtf_rotation, parse_mvr_matrix};
pub use wheels::{PrismFacet, Wheel, WheelSlot};

/// Errors from GDTF/MVR parsing.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GdtfError {
    #[error("invalid zip archive: {0}")]
    Zip(String),
    #[error("archive does not contain {0}")]
    MissingFile(String),
    #[error("{0} is not valid UTF-8")]
    Utf8(String),
    #[error("XML syntax error at byte {position}: {message}")]
    Xml { position: u64, message: String },
    #[error("missing required element <{0}>")]
    MissingElement(String),
}

#[cfg(test)]
mod tests;
