//! Asset library and parametric geometry generators.
//!
//! The library is a [`Catalog`] of [`LibraryItem`]s (truss, stage decks,
//! rigging, video, atmosphere, props). Every item is described by generator
//! parameters ([`ItemParams`]) and produces its geometry on demand as plain
//! [`MeshData`] plus snapping [`Connector`]s. Generation is pure (no I/O),
//! so the crate works on `wasm32-unknown-unknown`.
//!
//! Conventions: meters, **Z-up, right-handed**, counter-clockwise front
//! faces. Floor-standing items have their origin at floor level in the
//! center of their footprint and face the audience at −Y; linear items
//! (truss, pipes, railings) run along +X from the origin.
//!
//! ```
//! use by_library::Catalog;
//! let catalog = Catalog::builtin();
//! let truss = catalog.get("truss/f34/2000").unwrap();
//! let mesh = truss.mesh();
//! let (min, max) = mesh.bounds();
//! assert!((max.x - min.x - 2.0).abs() < 1e-4);
//! assert_eq!(truss.connectors().len(), 2);
//! ```

pub mod atmosphere;
mod builtin;
pub mod catalog;
pub mod geometry;
pub mod mesh;
pub mod primitives;
pub mod props;
pub mod rigging;
pub mod stage;
pub mod truss;
pub mod video;

pub use builtin::TRUSS_LENGTHS_MM;
pub use catalog::{
    Catalog, CatalogError, Category, Connector, ItemParams, LibraryItem, MaterialHint,
};
pub use geometry::{Geometry, MeshOptions, MeshPart};
pub use mesh::{MeshData, MeshError};
pub use truss::{TrussArm, TrussProfile, TrussShape, TrussSpec};

/// The built-in catalog in RON form, as shipped in `assets/library/catalog.ron`.
pub const CATALOG_RON: &str = include_str!("../../../assets/library/catalog.ron");
