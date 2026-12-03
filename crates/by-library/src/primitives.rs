//! Primitive mesh builders (box, cylinder/tube, cone, sphere, torus, quad).
//!
//! Every builder returns a self-contained [`MeshData`] in meters with
//! outward-facing normals and counter-clockwise front faces. Combine them with
//! [`MeshData::merge`] / [`MeshData::append`].

use std::f32::consts::TAU;

use glam::{Affine3A, Quat, Vec3};

use crate::mesh::MeshData;

/// Minimum radial segment count used by the round primitives.
pub const MIN_SEGMENTS: u32 = 3;

/// Returns two unit vectors `(u, v)` perpendicular to `axis` with `u × v = axis`.
pub fn basis(axis: Vec3) -> (Vec3, Vec3) {
    let axis = axis.normalize_or(Vec3::Z);
    let helper = if axis.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let u = helper.cross(axis).normalize();
    let v = axis.cross(u);
    (u, v)
}

/// A planar quad `p0 → p1 → p2 → p3` (counter-clockwise seen from the front).
/// UVs go `(0,0) (1,0) (1,1) (0,1)` unless given via [`quad_uv`].
pub fn quad(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3) -> MeshData {
    quad_uv(
        [p0, p1, p2, p3],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    )
}

/// A planar quad with explicit UVs.
pub fn quad_uv(p: [Vec3; 4], uv: [[f32; 2]; 4]) -> MeshData {
    let mut m = MeshData::new();
    let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or(Vec3::Z);
    let i: Vec<u32> = (0..4).map(|k| m.push_vertex(p[k], n, uv[k])).collect();
    m.push_triangle(i[0], i[1], i[2]);
    m.push_triangle(i[0], i[2], i[3]);
    m
}

/// An axis-aligned box spanning `min..max` (24 vertices, flat shaded).
pub fn cuboid(min: Vec3, max: Vec3) -> MeshData {
    let mut m = MeshData::new();
    let c = (min + max) * 0.5;
    let h = (max - min) * 0.5;
    // (normal, t1, t2) with t1 × t2 = normal.
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X),
    ];
    for (n, t1, t2) in faces {
        let fc = c + n * h;
        let e1 = t1 * h;
        let e2 = t2 * h;
        let corners = [
            (fc - e1 - e2, [0.0, 0.0]),
            (fc + e1 - e2, [1.0, 0.0]),
            (fc + e1 + e2, [1.0, 1.0]),
            (fc - e1 + e2, [0.0, 1.0]),
        ];
        let i: Vec<u32> = corners
            .iter()
            .map(|(p, uv)| m.push_vertex(*p, n, *uv))
            .collect();
        m.push_triangle(i[0], i[1], i[2]);
        m.push_triangle(i[0], i[2], i[3]);
    }
    m
}

/// A flat-shaded hexahedron from 8 corners: `c[0..4]` is the bottom face and
/// `c[4..8]` the top face, both ordered (−x,−y), (+x,−y), (+x,+y), (−x,+y)
/// as for an axis-aligned box. Useful for wedges and slanted bodies.
pub fn hexahedron(c: [Vec3; 8]) -> MeshData {
    let mut m = MeshData::new();
    for f in [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
        [1, 2, 6, 5],
    ] {
        m.append(&quad(c[f[0]], c[f[1]], c[f[2]], c[f[3]]));
    }
    m
}

/// A box of the given `size` centered on `center`.
pub fn box_centered(center: Vec3, size: Vec3) -> MeshData {
    cuboid(center - size * 0.5, center + size * 0.5)
}

/// A box of `size` centered on `center` and rotated by `rotation`.
pub fn oriented_box(center: Vec3, size: Vec3, rotation: Quat) -> MeshData {
    box_centered(Vec3::ZERO, size)
        .transformed(Affine3A::from_rotation_translation(rotation, center))
}

/// A square-section bar from `a` to `b` with edge length `thickness`.
pub fn bar(a: Vec3, b: Vec3, thickness: f32) -> MeshData {
    let axis = b - a;
    let len = axis.length();
    let rot = Quat::from_rotation_arc(Vec3::Z, axis.normalize_or(Vec3::Z));
    oriented_box(
        (a + b) * 0.5,
        Vec3::new(thickness, thickness, len.max(1e-6)),
        rot,
    )
}

/// Which ends of a frustum/cylinder get a flat cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub start: bool,
    pub end: bool,
}

impl Caps {
    pub const BOTH: Caps = Caps {
        start: true,
        end: true,
    };
    pub const NONE: Caps = Caps {
        start: false,
        end: false,
    };
}

/// A truncated cone from `a` (radius `ra`) to `b` (radius `rb`).
/// A radius of zero produces a pointed end (no cap there).
pub fn frustum(a: Vec3, b: Vec3, ra: f32, rb: f32, segments: u32, caps: Caps) -> MeshData {
    let mut m = MeshData::new();
    let seg = segments.max(MIN_SEGMENTS);
    let d = b - a;
    let h = d.length();
    if h <= f32::EPSILON || (ra <= 0.0 && rb <= 0.0) {
        return m;
    }
    if ra <= 0.0 {
        // Keep the pointed end at `b` so only one code path handles apexes.
        let swapped = Caps {
            start: caps.end,
            end: caps.start,
        };
        return frustum(b, a, rb, ra, segments, swapped);
    }
    let axis = d / h;
    let (u, v) = basis(axis);
    let dir = |k: f32| {
        let t = TAU * k / seg as f32;
        u * t.cos() + v * t.sin()
    };
    // Side.
    let base = m.vertex_count() as u32;
    for i in 0..=seg {
        let k = i as f32;
        let r = dir(k);
        let n = (r * h + axis * (ra - rb)).normalize();
        let uvx = k / seg as f32;
        if rb > 0.0 {
            m.push_vertex(a + r * ra, n, [uvx, 0.0]);
            m.push_vertex(b + r * rb, n, [uvx, 1.0]);
        } else {
            // Apex vertex uses the normal at the middle of the segment.
            let rm = dir(k + 0.5);
            let nm = (rm * h + axis * ra).normalize();
            m.push_vertex(a + r * ra, n, [uvx, 0.0]);
            m.push_vertex(b, nm, [uvx, 1.0]);
        }
    }
    for i in 0..seg {
        let a0 = base + 2 * i;
        let b0 = a0 + 1;
        let a1 = a0 + 2;
        let b1 = a0 + 3;
        if rb > 0.0 {
            m.push_triangle(a0, a1, b1);
            m.push_triangle(a0, b1, b0);
        } else {
            m.push_triangle(a0, a1, b0);
        }
    }
    // Caps.
    let mut cap = |center: Vec3, r: f32, normal: Vec3, flip: bool| {
        let c = m.push_vertex(center, normal, [0.5, 0.5]);
        let first = m.vertex_count() as u32;
        for i in 0..seg {
            let t = TAU * i as f32 / seg as f32;
            let p = center + (u * t.cos() + v * t.sin()) * r;
            m.push_vertex(p, normal, [0.5 + 0.5 * t.cos(), 0.5 + 0.5 * t.sin()]);
        }
        for i in 0..seg {
            let p0 = first + i;
            let p1 = first + (i + 1) % seg;
            if flip {
                m.push_triangle(c, p1, p0);
            } else {
                m.push_triangle(c, p0, p1);
            }
        }
    };
    if caps.start && ra > 0.0 {
        cap(a, ra, -axis, true);
    }
    if caps.end && rb > 0.0 {
        cap(b, rb, axis, false);
    }
    m
}

/// A closed cylinder from `a` to `b`.
pub fn cylinder(a: Vec3, b: Vec3, radius: f32, segments: u32) -> MeshData {
    frustum(a, b, radius, radius, segments, Caps::BOTH)
}

/// An open tube (cylinder side only) from `a` to `b`; cheaper for tubes whose
/// ends are hidden by other geometry.
pub fn tube(a: Vec3, b: Vec3, radius: f32, segments: u32) -> MeshData {
    frustum(a, b, radius, radius, segments, Caps::NONE)
}

/// A cone with its base disc at `base` and its tip at `apex`.
pub fn cone(base: Vec3, apex: Vec3, radius: f32, segments: u32) -> MeshData {
    frustum(base, apex, radius, 0.0, segments, Caps::BOTH)
}

/// A UV sphere. `segments` around the Z axis, `rings` from pole to pole.
pub fn sphere(center: Vec3, radius: f32, segments: u32, rings: u32) -> MeshData {
    let mut m = MeshData::new();
    let seg = segments.max(MIN_SEGMENTS);
    let rings = rings.max(2);
    for j in 0..=rings {
        let phi = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * j as f32 / rings as f32;
        for i in 0..=seg {
            let t = TAU * i as f32 / seg as f32;
            let n = Vec3::new(phi.cos() * t.cos(), phi.cos() * t.sin(), phi.sin());
            m.push_vertex(
                center + n * radius,
                n,
                [i as f32 / seg as f32, j as f32 / rings as f32],
            );
        }
    }
    let row = seg + 1;
    for j in 0..rings {
        for i in 0..seg {
            let a0 = j * row + i;
            let a1 = a0 + 1;
            let b0 = a0 + row;
            let b1 = b0 + 1;
            if j != 0 {
                m.push_triangle(a0, a1, b1);
            }
            if j != rings - 1 {
                m.push_triangle(a0, b1, b0);
            }
        }
    }
    m
}

/// A (partial) torus around `axis` through `center`.
///
/// `major` is the ring radius, `minor` the tube radius; the ring sweeps
/// `arc` radians starting at the first [`basis`] vector of `axis`.
/// Partial tori are left open at both ends.
pub fn torus(
    center: Vec3,
    axis: Vec3,
    major: f32,
    minor: f32,
    arc: f32,
    segments: u32,
    tube_segments: u32,
) -> MeshData {
    let mut m = MeshData::new();
    let seg = segments.max(MIN_SEGMENTS);
    let tseg = tube_segments.max(MIN_SEGMENTS);
    let axis = axis.normalize_or(Vec3::Z);
    let (u, v) = basis(axis);
    for i in 0..=seg {
        let a = arc * i as f32 / seg as f32;
        let d = u * a.cos() + v * a.sin();
        let c = center + d * major;
        for j in 0..=tseg {
            let b = TAU * j as f32 / tseg as f32;
            let n = d * b.cos() + axis * b.sin();
            m.push_vertex(
                c + n * minor,
                n,
                [i as f32 / seg as f32, j as f32 / tseg as f32],
            );
        }
    }
    let row = tseg + 1;
    for i in 0..seg {
        for j in 0..tseg {
            let p00 = i * row + j;
            let p10 = p00 + row;
            let p11 = p10 + 1;
            let p01 = p00 + 1;
            m.push_triangle(p00, p10, p11);
            m.push_triangle(p00, p11, p01);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::MeshData;

    /// Every triangle's winding normal must agree with its vertex normals.
    pub(crate) fn assert_outward(m: &MeshData) {
        m.validate().unwrap();
        for tri in m.indices.as_chunks::<3>().0 {
            let p: Vec<Vec3> = tri
                .iter()
                .map(|&i| Vec3::from(m.positions[i as usize]))
                .collect();
            let face = (p[1] - p[0]).cross(p[2] - p[0]);
            if face.length() < 1e-9 {
                continue;
            }
            let avg: Vec3 = tri.iter().map(|&i| Vec3::from(m.normals[i as usize])).sum();
            assert!(face.dot(avg) > 0.0, "inward triangle {tri:?}");
        }
    }

    fn approx(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-4
    }

    #[test]
    fn cuboid_is_valid() {
        let m = cuboid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0));
        assert_outward(&m);
        assert_eq!(m.triangle_count(), 12);
        assert_eq!(m.bounds(), (Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)));
    }

    #[test]
    fn cylinder_and_cone_are_valid() {
        let m = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 2.0), 0.5, 12);
        assert_outward(&m);
        let (lo, hi) = m.bounds();
        assert!(approx(lo, Vec3::new(-0.5, -0.5, 0.0)));
        assert!(approx(hi, Vec3::new(0.5, 0.5, 2.0)));
        let diag = cylinder(Vec3::ONE, Vec3::new(2.0, -1.0, 0.5), 0.1, 8);
        assert_outward(&diag);
        let c = cone(Vec3::ZERO, Vec3::X, 0.3, 10);
        assert_outward(&c);
        let f = frustum(Vec3::ZERO, Vec3::NEG_Y, 0.2, 0.4, 9, Caps::BOTH);
        assert_outward(&f);
        // Downward axis uses the other helper vector.
        assert_outward(&cylinder(Vec3::Z, Vec3::ZERO, 0.1, 8));
    }

    #[test]
    fn sphere_and_torus_are_valid() {
        let s = sphere(Vec3::Z, 0.5, 12, 8);
        assert_outward(&s);
        let (lo, hi) = s.bounds();
        assert!(approx(lo, Vec3::new(-0.5, -0.5, 0.5)));
        assert!(approx(hi, Vec3::new(0.5, 0.5, 1.5)));
        assert_outward(&torus(Vec3::ZERO, Vec3::X, 0.1, 0.02, TAU, 12, 6));
        assert_outward(&torus(Vec3::ZERO, Vec3::Y, 0.1, 0.02, 3.0, 8, 6));
    }

    #[test]
    fn hexahedron_wedge() {
        let v = Vec3::new;
        let w = hexahedron([
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(1.0, 1.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(0.0, 0.0, 0.1),
            v(1.0, 0.0, 0.1),
            v(1.0, 1.0, 0.5),
            v(0.0, 1.0, 0.5),
        ]);
        assert_outward(&w);
        assert_eq!(w.bounds(), (Vec3::ZERO, v(1.0, 1.0, 0.5)));
    }

    #[test]
    fn bar_and_quad() {
        let b = bar(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 0.1);
        assert_outward(&b);
        assert!(approx(b.size(), Vec3::new(0.1, 0.1, 1.0)));
        let q = quad(Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y);
        assert_eq!(Vec3::from(q.normals[0]), Vec3::Z);
        // Scaled sphere keeps unit normals.
        let e = sphere(Vec3::ZERO, 1.0, 8, 6)
            .transformed(Affine3A::from_scale(Vec3::new(0.2, 0.3, 1.0)));
        assert_outward(&e);
    }
}
