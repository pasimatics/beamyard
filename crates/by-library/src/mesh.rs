//! Plain triangle mesh data, independent of any renderer.

use glam::{Affine3A, Vec3};

/// An indexed triangle list.
///
/// Units are meters, Z-up, right-handed. Front faces are wound
/// counter-clockwise (seen from outside). All attribute vectors have the
/// same length (one entry per vertex).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// Problems found by [`MeshData::validate`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum MeshError {
    #[error("attribute lengths differ: {positions} positions, {normals} normals, {uvs} uvs")]
    AttributeLength {
        positions: usize,
        normals: usize,
        uvs: usize,
    },
    #[error("index count {0} is not a multiple of 3")]
    IndexCount(usize),
    #[error("index {index} out of range (vertex count {vertices})")]
    IndexOutOfRange { index: u32, vertices: usize },
    #[error("non-finite value at vertex {0}")]
    NonFinite(usize),
    #[error("normal at vertex {0} is not unit length")]
    NormalLength(usize),
}

impl MeshData {
    /// An empty mesh.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of vertices.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// `true` if the mesh has no triangles.
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// Appends one vertex and returns its index.
    pub fn push_vertex(&mut self, position: Vec3, normal: Vec3, uv: [f32; 2]) -> u32 {
        let i = self.positions.len() as u32;
        self.positions.push(position.to_array());
        self.normals.push(normal.normalize_or(Vec3::Z).to_array());
        self.uvs.push(uv);
        i
    }

    /// Appends a triangle (CCW front face).
    pub fn push_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.indices.extend_from_slice(&[a, b, c]);
    }

    /// Appends `other`, transformed by `transform`.
    ///
    /// Normals are transformed with the inverse transpose and re-normalized;
    /// mirroring transforms (negative determinant) flip the winding so that
    /// front faces stay counter-clockwise.
    pub fn merge(&mut self, other: &MeshData, transform: Affine3A) {
        let base = self.positions.len() as u32;
        let normal_matrix = transform.matrix3.inverse().transpose();
        self.positions.extend(
            other
                .positions
                .iter()
                .map(|p| transform.transform_point3(Vec3::from_array(*p)).to_array()),
        );
        self.normals.extend(other.normals.iter().map(|n| {
            (normal_matrix * Vec3::from(*n))
                .normalize_or(Vec3::Z)
                .to_array()
        }));
        self.uvs.extend_from_slice(&other.uvs);
        let flip = transform.matrix3.determinant() < 0.0;
        self.indices.reserve(other.indices.len());
        for tri in other.indices.as_chunks::<3>().0 {
            if flip {
                self.indices
                    .extend_from_slice(&[base + tri[0], base + tri[2], base + tri[1]]);
            } else {
                self.indices
                    .extend_from_slice(&[base + tri[0], base + tri[1], base + tri[2]]);
            }
        }
    }

    /// Appends `other` without transforming it.
    pub fn append(&mut self, other: &MeshData) {
        self.merge(other, Affine3A::IDENTITY);
    }

    /// Returns a transformed copy.
    pub fn transformed(&self, transform: Affine3A) -> MeshData {
        let mut m = MeshData::new();
        m.merge(self, transform);
        m
    }

    /// Axis-aligned bounds `(min, max)`. Returns `(ZERO, ZERO)` for an empty mesh.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        if self.positions.is_empty() {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        self.positions.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(lo, hi), p| {
                let p = Vec3::from(*p);
                (lo.min(p), hi.max(p))
            },
        )
    }

    /// Size of the axis-aligned bounds.
    pub fn size(&self) -> Vec3 {
        let (lo, hi) = self.bounds();
        hi - lo
    }

    /// Checks structural validity: equal attribute lengths, indices in range,
    /// finite values and unit-length normals.
    pub fn validate(&self) -> Result<(), MeshError> {
        let n = self.positions.len();
        if self.normals.len() != n || self.uvs.len() != n {
            return Err(MeshError::AttributeLength {
                positions: n,
                normals: self.normals.len(),
                uvs: self.uvs.len(),
            });
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(MeshError::IndexCount(self.indices.len()));
        }
        if let Some(&index) = self.indices.iter().find(|&&i| i as usize >= n) {
            return Err(MeshError::IndexOutOfRange { index, vertices: n });
        }
        for i in 0..n {
            let finite = self.positions[i].iter().all(|v| v.is_finite())
                && self.normals[i].iter().all(|v| v.is_finite())
                && self.uvs[i].iter().all(|v| v.is_finite());
            if !finite {
                return Err(MeshError::NonFinite(i));
            }
            let len = Vec3::from(self.normals[i]).length();
            if (len - 1.0).abs() > 1e-3 {
                return Err(MeshError::NormalLength(i));
            }
        }
        Ok(())
    }

    /// Writes the mesh as Wavefront OBJ text (for debugging / export).
    pub fn to_obj(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for p in &self.positions {
            let _ = writeln!(s, "v {} {} {}", p[0], p[1], p[2]);
        }
        for n in &self.normals {
            let _ = writeln!(s, "vn {} {} {}", n[0], n[1], n[2]);
        }
        for t in &self.uvs {
            let _ = writeln!(s, "vt {} {}", t[0], t[1]);
        }
        for tri in self.indices.as_chunks::<3>().0 {
            let (a, b, c) = (tri[0] + 1, tri[1] + 1, tri[2] + 1);
            let _ = writeln!(s, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn tri() -> MeshData {
        let mut m = MeshData::new();
        let a = m.push_vertex(Vec3::ZERO, Vec3::Z, [0.0, 0.0]);
        let b = m.push_vertex(Vec3::X, Vec3::Z, [1.0, 0.0]);
        let c = m.push_vertex(Vec3::Y, Vec3::Z, [0.0, 1.0]);
        m.push_triangle(a, b, c);
        m
    }

    #[test]
    fn merge_offsets_indices_and_transforms() {
        let mut m = tri();
        m.merge(
            &tri(),
            Affine3A::from_rotation_translation(
                Quat::from_rotation_x(std::f32::consts::PI),
                Vec3::Z,
            ),
        );
        assert_eq!(m.indices[3..], [3, 4, 5]);
        assert!((Vec3::from(m.normals[3]) - Vec3::NEG_Z).length() < 1e-5);
        assert!((Vec3::from(m.positions[5]) - Vec3::new(0.0, -1.0, 1.0)).length() < 1e-5);
        m.validate().unwrap();
    }

    #[test]
    fn mirror_flips_winding() {
        let mut m = MeshData::new();
        m.merge(&tri(), Affine3A::from_scale(Vec3::new(1.0, 1.0, -1.0)));
        assert_eq!(m.indices, [0, 2, 1]);
        assert!((Vec3::from(m.normals[0]) - Vec3::NEG_Z).length() < 1e-5);
    }

    #[test]
    fn bounds_and_validate() {
        let m = tri();
        assert_eq!(m.bounds(), (Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0)));
        let mut bad = m.clone();
        bad.indices.push(7);
        assert!(bad.validate().is_err());
        assert_eq!(MeshData::new().bounds(), (Vec3::ZERO, Vec3::ZERO));
    }
}
