//! Scene graph: everything placed on the virtual stage.

use crate::dmx::DmxAddress;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ObjectId(pub Uuid);

impl ObjectId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for ObjectId {
    fn default() -> Self {
        Self::new()
    }
}

/// World transform. Meters, Z-up, right-handed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }
}

impl Transform {
    pub fn from_translation(translation: Vec3) -> Self {
        Self {
            translation,
            ..Default::default()
        }
    }
}

/// What a scene object is. Library items are referenced by id
/// (see `by-library`), fixtures by GDTF fixture type + mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ObjectKind {
    Fixture {
        /// Library id of the GDTF fixture type, e.g. `"generic/moving-spot"`.
        fixture_type: String,
        /// Name of the GDTF DMX mode.
        mode: String,
        /// `None` = unpatched.
        address: Option<DmxAddress>,
        /// User-facing fixture id (like a console's FID).
        fid: Option<u32>,
    },
    /// Any static library item (truss segment, deck, prop, ...).
    LibraryItem {
        /// Library id, e.g. `"truss/f34/2000"`.
        item: String,
    },
    /// Grouping node without geometry.
    Group,
    /// A custom mesh from the project's resources (e.g. an imported MVR
    /// `Geometry3D`), see [`crate::project::Project::resources`]. The mesh
    /// is in the object's local frame; the object's transform places it.
    Mesh {
        /// Key into the project resources, e.g. `"mvr/stage.glb"`.
        resource: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneObject {
    pub id: ObjectId,
    pub name: String,
    pub kind: ObjectKind,
    pub transform: Transform,
    pub parent: Option<ObjectId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub objects: Vec<SceneObject>,
}

impl Scene {
    pub fn add(
        &mut self,
        name: impl Into<String>,
        kind: ObjectKind,
        transform: Transform,
    ) -> ObjectId {
        let id = ObjectId::new();
        self.objects.push(SceneObject {
            id,
            name: name.into(),
            kind,
            transform,
            parent: None,
        });
        id
    }

    pub fn get(&self, id: ObjectId) -> Option<&SceneObject> {
        self.objects.iter().find(|o| o.id == id)
    }

    pub fn fixtures(&self) -> impl Iterator<Item = &SceneObject> {
        self.objects
            .iter()
            .filter(|o| matches!(o.kind, ObjectKind::Fixture { .. }))
    }
}
