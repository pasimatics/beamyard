//! Generator output: meshes split by material, plus connectors.

use glam::{Affine3A, Vec3};

use crate::{
    catalog::{Connector, MaterialHint},
    mesh::MeshData,
};

/// Level-of-detail options for generators.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshOptions {
    /// Radial segments for round tubes (chords, pipes, legs). Clamped to >= 3.
    /// Multiples of 4 keep axis-aligned bounds exact.
    pub segments: u32,
}

impl Default for MeshOptions {
    fn default() -> Self {
        Self { segments: 12 }
    }
}

impl MeshOptions {
    /// Cheap preview detail.
    pub fn low() -> Self {
        Self { segments: 8 }
    }

    /// Smooth detail for close-ups.
    pub fn high() -> Self {
        Self { segments: 16 }
    }

    /// Segments for small details (braces, chains): roughly two thirds,
    /// rounded to a multiple of 4.
    pub(crate) fn small(&self) -> u32 {
        ((self.segments * 2 / 3 + 2) / 4 * 4).max(4)
    }
}

/// A mesh with one material.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshPart {
    pub material: MaterialHint,
    pub mesh: MeshData,
}

/// The complete output of a generator.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Geometry {
    /// One part per material, in first-use order.
    pub parts: Vec<MeshPart>,
    pub connectors: Vec<Connector>,
}

impl Geometry {
    /// Adds a mesh to the part with `material` (creating it if needed).
    pub fn add(&mut self, material: MaterialHint, mesh: &MeshData) {
        self.add_transformed(material, mesh, Affine3A::IDENTITY);
    }

    /// Adds a transformed mesh to the part with `material`.
    pub fn add_transformed(&mut self, material: MaterialHint, mesh: &MeshData, t: Affine3A) {
        let part = match self.parts.iter().position(|p| p.material == material) {
            Some(i) => &mut self.parts[i],
            None => {
                self.parts.push(MeshPart {
                    material,
                    mesh: MeshData::new(),
                });
                self.parts.last_mut().expect("just pushed")
            }
        };
        part.mesh.merge(mesh, t);
    }

    /// Adds a connector.
    pub fn connector(&mut self, name: &str, position: Vec3, direction: Vec3) {
        self.connectors
            .push(Connector::new(name, position, direction));
    }

    /// Appends another geometry transformed by `t` (connectors are transformed
    /// too, names get `prefix` prepended).
    pub fn merge(&mut self, other: &Geometry, t: Affine3A, prefix: &str) {
        for p in &other.parts {
            self.add_transformed(p.material, &p.mesh, t);
        }
        for c in &other.connectors {
            self.connector(
                &format!("{prefix}{}", c.name),
                t.transform_point3(c.position),
                t.transform_vector3(c.direction),
            );
        }
    }

    /// All parts merged into one mesh.
    pub fn merged(&self) -> MeshData {
        let mut m = MeshData::new();
        for p in &self.parts {
            m.append(&p.mesh);
        }
        m
    }
}
