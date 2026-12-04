//! High-level stage building operations.
//!
//! Every operation is pure: it reads the [`Scene`] and the library
//! [`Catalog`] and returns a [`BuildOutput`] whose `command` is a
//! [`SceneCommand::Batch`]. Object ids are generated up front, so callers
//! (editor, MCP server) can report them before or after executing the batch
//! through [`by_core::History`]. Nothing here touches the file system or
//! threads, so the crate works on `wasm32-unknown-unknown`.
//!
//! Conventions: meters, degrees, Z-up, audience at −Y (stage front faces
//! −Y). Object transforms are **world** transforms; `parent` only groups
//! objects (moving a group means moving its descendants too, see
//! [`layout::translate`]).
//!
//! Modules:
//! - [`truss`]: truss spans and rectangles (with ground support or hoists)
//! - [`stage`]: deck tiling, stairs, railings
//! - [`fixtures`]: hanging fixtures on truss
//! - [`patch`]: DMX auto-patch
//! - [`validate`]: rig checks (patch overlaps, weights, below floor)
//! - [`layout`]: move/rotate/align/distribute/grid helpers
//! - [`mvr_import`]: MVR → scene conversion

pub mod fixtures;
pub mod layout;
pub mod mvr_import;
pub mod patch;
pub mod stage;
pub mod truss;
pub mod validate;

use by_core::{ObjectId, ObjectKind, Scene, SceneCommand, SceneObject, Transform};
use glam::{EulerRot, Quat, Vec3};
use serde::{Deserialize, Serialize};

pub use by_library::Catalog;
pub use fixtures::{Aim, FixtureOrientation, HangFixtures, HangLayout, hang_fixtures};
pub use patch::{AutoPatch, auto_patch, parse_address};
pub use stage::{StageOptions, StairsSide, stage};
pub use truss::{HangMode, TrussFamily, TrussRectangle, fill_lengths, truss_rectangle, truss_span};
pub use validate::{FixtureInfo, Severity, ValidationIssue, ValidationReport, validate};

/// Errors of builder operations.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum BuildError {
    #[error("unknown truss family {0:?} (try e.g. \"f34\")")]
    UnknownFamily(String),
    #[error("library item {0:?} not found")]
    UnknownItem(String),
    #[error("object {0:?} not found")]
    NotFound(ObjectId),
    #[error("{0}")]
    Invalid(String),
}

/// One object created by an operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreatedObject {
    pub id: ObjectId,
    pub name: String,
    /// Library item id / fixture type, or `"group"`.
    pub what: String,
}

/// Result of a builder operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildOutput {
    /// A [`SceneCommand::Batch`] to execute (as one undo step).
    pub command: SceneCommand,
    /// Top-level group created by the operation, if any.
    pub group: Option<ObjectId>,
    /// All objects the batch adds, in order.
    pub created: Vec<CreatedObject>,
    /// One-line human summary.
    pub summary: String,
    /// Non-fatal problems (leftover gaps, missing parts, ...).
    pub warnings: Vec<String>,
}

/// Accumulates commands of one operation.
#[derive(Debug, Default)]
pub(crate) struct BatchBuilder {
    pub commands: Vec<SceneCommand>,
    pub created: Vec<CreatedObject>,
    pub warnings: Vec<String>,
}

impl BatchBuilder {
    pub fn add(
        &mut self,
        name: impl Into<String>,
        kind: ObjectKind,
        transform: Transform,
        parent: Option<ObjectId>,
    ) -> ObjectId {
        let id = ObjectId::new();
        let name = name.into();
        let what = match &kind {
            ObjectKind::Fixture { fixture_type, .. } => fixture_type.clone(),
            ObjectKind::LibraryItem { item } => item.clone(),
            ObjectKind::Group => "group".into(),
            ObjectKind::Mesh { resource } => resource.clone(),
        };
        self.created.push(CreatedObject {
            id,
            name: name.clone(),
            what,
        });
        self.commands.push(SceneCommand::Add {
            object: SceneObject {
                id,
                name,
                kind,
                transform,
                parent,
            },
        });
        id
    }

    pub fn item(
        &mut self,
        name: impl Into<String>,
        item: &str,
        transform: Transform,
        parent: Option<ObjectId>,
    ) -> ObjectId {
        self.add(
            name,
            ObjectKind::LibraryItem { item: item.into() },
            transform,
            parent,
        )
    }

    pub fn finish(self, label: &str, group: Option<ObjectId>, summary: String) -> BuildOutput {
        BuildOutput {
            command: SceneCommand::Batch {
                label: label.into(),
                commands: self.commands,
            },
            group,
            created: self.created,
            summary,
            warnings: self.warnings,
        }
    }
}

/// A transform from translation and rotation.
pub fn transform(translation: Vec3, rotation: Quat) -> Transform {
    Transform {
        translation,
        rotation,
        scale: Vec3::ONE,
    }
}

/// Rotation from Euler angles in degrees `[x, y, z]`, applied as
/// `Rz · Ry · Rx` (roll about X, then pitch about Y, then yaw about Z).
pub fn rotation_from_deg(deg: Vec3) -> Quat {
    Quat::from_euler(
        EulerRot::ZYX,
        deg.z.to_radians(),
        deg.y.to_radians(),
        deg.x.to_radians(),
    )
}

/// Inverse of [`rotation_from_deg`].
pub fn rotation_to_deg(q: Quat) -> Vec3 {
    let (z, y, x) = q.to_euler(EulerRot::ZYX);
    let r = |v: f32| {
        let d = v.to_degrees();
        let d = (d * 1000.0).round() / 1000.0;
        if d == -0.0 { 0.0 } else { d }
    };
    Vec3::new(r(x), r(y), r(z))
}

/// `id` and all its descendants (depth first, `id` first).
pub fn with_descendants(scene: &Scene, id: ObjectId) -> Vec<ObjectId> {
    let mut out = vec![id];
    let mut i = 0;
    while i < out.len() {
        let cur = out[i];
        out.extend(
            scene
                .objects
                .iter()
                .filter(|o| o.parent == Some(cur))
                .map(|o| o.id),
        );
        i += 1;
    }
    out
}

/// Formats meters without trailing zeros (`3`, `2.5`, `0.29`).
pub(crate) fn fmt_m(v: f32) -> String {
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euler_roundtrip() {
        let d = Vec3::new(10.0, -20.0, 90.0);
        let q = rotation_from_deg(d);
        assert!((rotation_to_deg(q) - d).length() < 1e-2);
        // Yaw 90° maps +X to +Y.
        assert!((rotation_from_deg(Vec3::new(0.0, 0.0, 90.0)) * Vec3::X - Vec3::Y).length() < 1e-5);
    }

    #[test]
    fn descendants() {
        let mut s = Scene::default();
        let a = s.add("a", ObjectKind::Group, Transform::default());
        let b = s.add("b", ObjectKind::Group, Transform::default());
        let c = s.add("c", ObjectKind::Group, Transform::default());
        s.get_mut(b).unwrap().parent = Some(a);
        s.get_mut(c).unwrap().parent = Some(b);
        assert_eq!(with_descendants(&s, a), vec![a, b, c]);
        assert_eq!(fmt_m(3.0), "3");
        assert_eq!(fmt_m(0.290), "0.29");
    }
}
