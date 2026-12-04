//! Procedural 3D models of the generic fixtures.
//!
//! Every model is built in its geometry's local GDTF frame (meters, Z-up,
//! beam along −Z) around the geometry origin, so it can be written as-is
//! to `models/gltf/<file>.glb`; the packer then sets the `Model`'s
//! Length / Width / Height to the mesh's bounding box size.
//!
//! The look is deliberately plain and generic: rounded boxes, barrels,
//! lens rings and vents — no resemblance to any manufacturer's product.

use by_library::MeshData;
use by_library::primitives::{Caps, box_centered, cuboid, cylinder, frustum, sphere, torus, tube};
use glam::{Affine3A, Vec3};
use std::f32::consts::TAU;

/// A material slot of a model (linear colour, metallic, roughness).
#[derive(Clone, Copy)]
pub struct Mat {
    pub color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
}

/// Matte black housing.
pub const BODY: Mat = Mat {
    color: [0.035, 0.035, 0.038, 1.0],
    metallic: 0.1,
    roughness: 0.55,
};
/// Dark grey trim / brackets.
pub const TRIM: Mat = Mat {
    color: [0.13, 0.13, 0.135, 1.0],
    metallic: 0.6,
    roughness: 0.4,
};
/// Near-black vents.
pub const VENT: Mat = Mat {
    color: [0.006, 0.006, 0.007, 1.0],
    metallic: 0.0,
    roughness: 0.9,
};
/// Front glass / lenses.
pub const GLASS: Mat = Mat {
    color: [0.03, 0.035, 0.045, 1.0],
    metallic: 0.9,
    roughness: 0.06,
};
/// Polished reflector.
pub const REFLECTOR: Mat = Mat {
    color: [0.75, 0.74, 0.7, 1.0],
    metallic: 1.0,
    roughness: 0.18,
};
/// Frosted diffuser / lamp.
pub const FROST: Mat = Mat {
    color: [0.55, 0.55, 0.52, 1.0],
    metallic: 0.0,
    roughness: 0.35,
};
/// Small display.
pub const DISPLAY: Mat = Mat {
    color: [0.01, 0.02, 0.04, 1.0],
    metallic: 0.3,
    roughness: 0.15,
};

/// A model: meshes grouped by material.
#[derive(Default)]
pub struct Model {
    pub parts: Vec<(Mat, MeshData)>,
}

impl Model {
    fn add(&mut self, mat: Mat, mesh: MeshData) {
        if let Some((_, m)) = self
            .parts
            .iter_mut()
            .find(|(k, _)| k.color == mat.color && k.metallic == mat.metallic)
        {
            m.append(&mesh);
        } else {
            self.parts.push((mat, mesh));
        }
    }

    /// Bounding box size and the glb bytes.
    pub fn to_glb(&self) -> (Vec3, Vec<u8>) {
        let mut all = MeshData::new();
        for (_, m) in &self.parts {
            all.append(m);
        }
        let (lo, hi) = all.bounds();
        let meshes: Vec<by_gdtf::glb::GlbMesh<'_>> = self
            .parts
            .iter()
            .map(|(mat, m)| by_gdtf::glb::GlbMesh {
                positions: &m.positions,
                normals: &m.normals,
                indices: &m.indices,
                color: Some(mat.color),
                metallic_roughness: Some([mat.metallic, mat.roughness]),
            })
            .collect();
        let glb = by_gdtf::glb::write_glb(&meshes, "Beamyard generic fixtures")
            .expect("valid generated mesh");
        (hi - lo, glb)
    }
}

/// Flip a mesh inside out (for reflector bowls seen from inside).
fn inverted(mut m: MeshData) -> MeshData {
    for n in &mut m.normals {
        *n = [-n[0], -n[1], -n[2]];
    }
    for t in m.indices.as_chunks_mut::<3>().0 {
        t.swap(1, 2);
    }
    m
}

/// A box with chamfered vertical edges (8-sided prism along Z).
fn chamfer_box(min: Vec3, max: Vec3, chamfer: f32) -> MeshData {
    let c = (min + max) * 0.5;
    let h = (max - min) * 0.5;
    let k = chamfer.min(h.x * 0.9).min(h.y * 0.9);
    let pts = [
        Vec3::new(h.x, -h.y + k, 0.0),
        Vec3::new(h.x, h.y - k, 0.0),
        Vec3::new(h.x - k, h.y, 0.0),
        Vec3::new(-h.x + k, h.y, 0.0),
        Vec3::new(-h.x, h.y - k, 0.0),
        Vec3::new(-h.x, -h.y + k, 0.0),
        Vec3::new(-h.x + k, -h.y, 0.0),
        Vec3::new(h.x - k, -h.y, 0.0),
    ];
    prism(&pts, c.z - h.z, c.z + h.z, Vec3::new(c.x, c.y, 0.0))
}

/// Convex prism from a CCW polygon (XY) between `z0` and `z1`, flat-shaded.
fn prism(poly: &[Vec3], z0: f32, z1: f32, offset: Vec3) -> MeshData {
    let mut m = MeshData::new();
    let n = poly.len();
    for i in 0..n {
        let a = poly[i] + offset;
        let b = poly[(i + 1) % n] + offset;
        let normal = (b - a).cross(Vec3::Z).normalize();
        let v = [
            m.push_vertex(a.with_z(z0), normal, [0.0, 0.0]),
            m.push_vertex(b.with_z(z0), normal, [1.0, 0.0]),
            m.push_vertex(b.with_z(z1), normal, [1.0, 1.0]),
            m.push_vertex(a.with_z(z1), normal, [0.0, 1.0]),
        ];
        m.push_triangle(v[0], v[1], v[2]);
        m.push_triangle(v[0], v[2], v[3]);
    }
    for (z, normal) in [(z1, Vec3::Z), (z0, -Vec3::Z)] {
        let first = m.positions.len() as u32;
        for p in poly {
            m.push_vertex((*p + offset).with_z(z), normal, [0.0, 0.0]);
        }
        for i in 1..n as u32 - 1 {
            if normal.z > 0.0 {
                m.push_triangle(first, first + i, first + i + 1);
            } else {
                m.push_triangle(first, first + i + 1, first + i);
            }
        }
    }
    m
}

/// Parallel vent slats on a face: thin dark boxes.
fn slats(center: Vec3, step: Vec3, count: usize, size: Vec3) -> MeshData {
    let mut m = MeshData::new();
    for i in 0..count {
        let off = (i as f32 - (count as f32 - 1.0) * 0.5) * step;
        m.append(&box_centered(center + off, size));
    }
    m
}

/// Centers of a hexagonal lens array of `rings` rings.
fn hex_grid(rings: i32, pitch: f32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for q in -rings..=rings {
        for r in -rings..=rings {
            let s = -q - r;
            if q.abs().max(r.abs()).max(s.abs()) > rings {
                continue;
            }
            let x = pitch * (q as f32 + r as f32 * 0.5);
            let y = pitch * (r as f32 * 3f32.sqrt() * 0.5);
            out.push((x, y));
        }
    }
    out
}

/// A flattened lens dome facing −Z, sitting on the plane `z`.
fn lens_dome(x: f32, y: f32, z: f32, r: f32, depth: f32) -> MeshData {
    sphere(Vec3::ZERO, 1.0, 14, 6).transformed(Affine3A::from_scale_rotation_translation(
        Vec3::new(r, r, depth),
        glam::Quat::IDENTITY,
        Vec3::new(x, y, z),
    ))
}

/// Base of a moving head: chamfered box hanging below the mount point
/// (top at z = 0), with a display, handles and side vents.
fn moving_head_base(l: f32, w: f32, h: f32) -> Model {
    let mut m = Model::default();
    m.add(
        BODY,
        chamfer_box(
            Vec3::new(-l / 2.0, -w / 2.0, -h),
            Vec3::new(l / 2.0, w / 2.0, -0.012),
            0.05,
        ),
    );
    // Top mounting plate.
    m.add(
        TRIM,
        chamfer_box(
            Vec3::new(-l / 2.0 + 0.03, -w / 2.0 + 0.03, -0.012),
            Vec3::new(l / 2.0 - 0.03, w / 2.0 - 0.03, 0.0),
            0.04,
        ),
    );
    // Display on the front (−Y) face.
    m.add(
        DISPLAY,
        cuboid(
            Vec3::new(-0.06, -w / 2.0 - 0.003, -h * 0.7),
            Vec3::new(0.02, -w / 2.0 + 0.01, -h * 0.35),
        ),
    );
    for i in 0..4 {
        let x = 0.05 + i as f32 * 0.025;
        m.add(
            TRIM,
            cylinder(
                Vec3::new(x, -w / 2.0 - 0.004, -h * 0.55),
                Vec3::new(x, -w / 2.0 + 0.01, -h * 0.55),
                0.007,
                10,
            ),
        );
    }
    // Carrying handles on the X sides.
    for sx in [-1.0f32, 1.0] {
        let x = sx * (l / 2.0 + 0.012);
        m.add(
            TRIM,
            cuboid(
                Vec3::new(x - 0.008, -w * 0.3, -h * 0.75),
                Vec3::new(x + 0.008, w * 0.3, -h * 0.62),
            ),
        );
        for sy in [-1.0f32, 1.0] {
            m.add(
                TRIM,
                cuboid(
                    Vec3::new(sx * l / 2.0 - 0.005, sy * w * 0.3 - 0.01, -h * 0.75),
                    Vec3::new(x + sx * 0.0, sy * w * 0.3 + 0.01, -h * 0.62),
                ),
            );
        }
    }
    // Vents on the back (+Y).
    m.add(
        VENT,
        slats(
            Vec3::new(0.0, w / 2.0 + 0.001, -h * 0.5),
            Vec3::new(0.03, 0.0, 0.0),
            9,
            Vec3::new(0.012, 0.006, h * 0.5),
        ),
    );
    m
}

/// U-shaped yoke: bridge at the pan bearing (top at z = 0), arms down to
/// the tilt axis at `tilt_z`, rounded ends. `gap` is the inner width.
fn yoke(gap: f32, arm_t: f32, depth: f32, tilt_z: f32) -> Model {
    let mut m = Model::default();
    let xo = gap / 2.0 + arm_t;
    let bridge_h = 0.05;
    // Pan bearing.
    m.add(
        TRIM,
        cylinder(Vec3::new(0.0, 0.0, -0.012), Vec3::ZERO, 0.075, 32),
    );
    m.add(
        BODY,
        chamfer_box(
            Vec3::new(-xo, -depth / 2.0, -bridge_h - 0.012),
            Vec3::new(xo, depth / 2.0, -0.012),
            0.02,
        ),
    );
    let r_end = depth / 2.0;
    for sx in [-1.0f32, 1.0] {
        let xi = sx * gap / 2.0;
        let xe = sx * xo;
        let (x0, x1) = if sx < 0.0 { (xe, xi) } else { (xi, xe) };
        m.add(
            BODY,
            cuboid(
                Vec3::new(x0, -depth / 2.0, tilt_z),
                Vec3::new(x1, depth / 2.0, -bridge_h - 0.012),
            ),
        );
        // Rounded arm end around the tilt axis.
        m.add(
            BODY,
            cylinder(
                Vec3::new(x0, 0.0, tilt_z),
                Vec3::new(x1, 0.0, tilt_z),
                r_end,
                32,
            ),
        );
        // Tilt motor cover outside.
        m.add(
            TRIM,
            cylinder(
                Vec3::new(xe, 0.0, tilt_z),
                Vec3::new(xe + sx * 0.012, 0.0, tilt_z),
                r_end * 0.7,
                24,
            ),
        );
        // Grip recess.
        m.add(
            VENT,
            cuboid(
                Vec3::new(xe + sx * 0.001 - 0.002, -depth * 0.25, tilt_z * 0.55),
                Vec3::new(xe + sx * 0.001 + 0.002, depth * 0.25, tilt_z * 0.35),
            ),
        );
    }
    m
}

/// Head of the moving spot: barrel along Z, tilt hubs on ±X, back cap with
/// vents, front bezel with a deep lens at z = `front`.
fn spot_head(hub_x: f32, r: f32, back: f32, front: f32) -> Model {
    let mut m = Model::default();
    let seg = 40;
    m.add(
        BODY,
        frustum(
            Vec3::new(0.0, 0.0, back),
            Vec3::new(0.0, 0.0, back * 0.55),
            r * 0.62,
            r * 0.92,
            seg,
            Caps {
                start: true,
                end: false,
            },
        ),
    );
    m.add(
        BODY,
        tube(
            Vec3::new(0.0, 0.0, back * 0.55),
            Vec3::new(0.0, 0.0, front * 0.7),
            r,
            seg,
        ),
    );
    m.add(
        BODY,
        frustum(
            Vec3::new(0.0, 0.0, front * 0.7),
            Vec3::new(0.0, 0.0, front + 0.012),
            r * 0.98,
            r * 1.04,
            seg,
            Caps::NONE,
        ),
    );
    // Cooling rings around the rear of the barrel.
    for i in 0..4 {
        let z = back * 0.5 - i as f32 * 0.022;
        m.add(
            VENT,
            torus(
                Vec3::new(0.0, 0.0, z),
                Vec3::Z,
                r + 0.002,
                0.006,
                TAU,
                seg,
                6,
            ),
        );
    }
    // Tilt hubs.
    for sx in [-1.0f32, 1.0] {
        m.add(
            TRIM,
            cylinder(
                Vec3::new(sx * (r - 0.01), 0.0, 0.0),
                Vec3::new(sx * hub_x, 0.0, 0.0),
                0.05,
                24,
            ),
        );
    }
    // Front bezel ring and lens.
    let fz = front + 0.012;
    m.add(
        TRIM,
        torus(
            Vec3::new(0.0, 0.0, fz),
            Vec3::Z,
            r * 0.98,
            0.012,
            TAU,
            seg,
            10,
        ),
    );
    m.add(
        BODY,
        frustum(
            Vec3::new(0.0, 0.0, fz + 0.002),
            Vec3::new(0.0, 0.0, front + 0.004),
            r * 1.0,
            r * 0.72,
            seg,
            Caps::NONE,
        )
        .pipe(inverted),
    );
    m.add(GLASS, lens_dome(0.0, 0.0, front + 0.004, r * 0.74, 0.006));
    m
}

/// Head of the moving wash: short wide barrel, rounded back, front plate
/// with a hexagonal array of lens domes.
fn wash_head(hub_x: f32, r: f32, back: f32, front: f32) -> Model {
    let mut m = Model::default();
    let seg = 40;
    // Rounded back: half sphere flattened.
    m.add(
        BODY,
        sphere(Vec3::ZERO, 1.0, seg, 16).transformed(Affine3A::from_scale_rotation_translation(
            Vec3::new(r, r, back - back * 0.3),
            glam::Quat::IDENTITY,
            Vec3::new(0.0, 0.0, back * 0.3),
        )),
    );
    m.add(
        BODY,
        tube(
            Vec3::new(0.0, 0.0, back * 0.3),
            Vec3::new(0.0, 0.0, front + 0.01),
            r,
            seg,
        ),
    );
    m.add(
        TRIM,
        torus(
            Vec3::new(0.0, 0.0, front + 0.01),
            Vec3::Z,
            r - 0.004,
            0.01,
            TAU,
            seg,
            10,
        ),
    );
    m.add(
        VENT,
        cylinder(
            Vec3::new(0.0, 0.0, front + 0.012),
            Vec3::new(0.0, 0.0, front + 0.004),
            r - 0.01,
            seg,
        ),
    );
    for (x, y) in hex_grid(2, r * 0.36) {
        m.add(GLASS, lens_dome(x, y, front + 0.004, r * 0.15, 0.012));
    }
    for i in 0..3 {
        let z = back * 0.2 - i as f32 * 0.02;
        m.add(
            VENT,
            torus(
                Vec3::new(0.0, 0.0, z),
                Vec3::Z,
                r + 0.002,
                0.005,
                TAU,
                seg,
                6,
            ),
        );
    }
    for sx in [-1.0f32, 1.0] {
        m.add(
            TRIM,
            cylinder(
                Vec3::new(sx * (r - 0.01), 0.0, 0.0),
                Vec3::new(sx * hub_x, 0.0, 0.0),
                0.05,
                24,
            ),
        );
    }
    m
}

/// A static omega bracket above a body: straps on ±X from the pivot at
/// z = 0 up to a top bar at `top`, with a clamp plate.
fn bracket(m: &mut Model, half_x: f32, top: f32, strap_w: f32) {
    let t = 0.008;
    for sx in [-1.0f32, 1.0] {
        let x = sx * (half_x + t / 2.0);
        m.add(
            TRIM,
            cuboid(
                Vec3::new(x - t / 2.0, -strap_w / 2.0, -0.03),
                Vec3::new(x + t / 2.0, strap_w / 2.0, top),
            ),
        );
        m.add(
            TRIM,
            cylinder(
                Vec3::new(sx * half_x, 0.0, 0.0),
                Vec3::new(sx * (half_x + t + 0.012), 0.0, 0.0),
                0.022,
                20,
            ),
        );
    }
    m.add(
        TRIM,
        cuboid(
            Vec3::new(-half_x - t, -strap_w / 2.0, top - t),
            Vec3::new(half_x + t, strap_w / 2.0, top),
        ),
    );
    m.add(
        TRIM,
        cuboid(
            Vec3::new(-0.03, -0.03, top),
            Vec3::new(0.03, 0.03, top + 0.01),
        ),
    );
}

/// LED par can: barrel centred on the origin, front at z = `front`.
fn par_body(r: f32, back: f32, front: f32) -> Model {
    let mut m = Model::default();
    let seg = 40;
    m.add(
        BODY,
        frustum(
            Vec3::new(0.0, 0.0, back),
            Vec3::new(0.0, 0.0, back - 0.03),
            r * 0.75,
            r,
            seg,
            Caps {
                start: true,
                end: false,
            },
        ),
    );
    m.add(
        BODY,
        tube(
            Vec3::new(0.0, 0.0, back - 0.03),
            Vec3::new(0.0, 0.0, front + 0.012),
            r,
            seg,
        ),
    );
    for i in 0..5 {
        let z = back - 0.045 - i as f32 * 0.018;
        m.add(
            VENT,
            torus(
                Vec3::new(0.0, 0.0, z),
                Vec3::Z,
                r + 0.001,
                0.004,
                TAU,
                seg,
                6,
            ),
        );
    }
    m.add(
        TRIM,
        torus(
            Vec3::new(0.0, 0.0, front + 0.01),
            Vec3::Z,
            r,
            0.01,
            TAU,
            seg,
            10,
        ),
    );
    m.add(
        VENT,
        cylinder(
            Vec3::new(0.0, 0.0, front + 0.01),
            Vec3::new(0.0, 0.0, front + 0.004),
            r - 0.004,
            seg,
        ),
    );
    for (x, y) in hex_grid(2, r * 0.33) {
        m.add(GLASS, lens_dome(x, y, front + 0.004, r * 0.13, 0.01));
    }
    bracket(&mut m, r, back + 0.03, 0.04);
    m
}

/// Blinder housing: flat box with the cells' openings facing −Z.
fn blinder_body(l: f32, w: f32) -> Model {
    let mut m = Model::default();
    m.add(
        BODY,
        chamfer_box(
            Vec3::new(-l / 2.0, -w / 2.0, -0.01),
            Vec3::new(l / 2.0, w / 2.0, 0.07),
            0.02,
        ),
    );
    // Rear cooling fins.
    m.add(
        VENT,
        slats(
            Vec3::new(0.0, 0.0, 0.08),
            Vec3::new(0.03, 0.0, 0.0),
            13,
            Vec3::new(0.008, w * 0.8, 0.02),
        ),
    );
    bracket(&mut m, l / 2.0, 0.14, 0.05);
    m
}

/// One blinder cell: reflector cup with a lamp, front at z = `front`.
fn blinder_cell(r: f32, front: f32) -> Model {
    let mut m = Model::default();
    let seg = 32;
    let back = 0.03;
    m.add(
        BODY,
        frustum(
            Vec3::new(0.0, 0.0, back),
            Vec3::new(0.0, 0.0, front),
            r * 0.6,
            r,
            seg,
            Caps {
                start: true,
                end: false,
            },
        ),
    );
    m.add(
        REFLECTOR,
        inverted(frustum(
            Vec3::new(0.0, 0.0, back - 0.004),
            Vec3::new(0.0, 0.0, front + 0.002),
            r * 0.55,
            r * 0.95,
            seg,
            Caps {
                start: true,
                end: false,
            },
        )),
    );
    m.add(
        FROST,
        sphere(Vec3::new(0.0, 0.0, back - 0.035), 0.022, 16, 8),
    );
    m.add(
        TRIM,
        torus(
            Vec3::new(0.0, 0.0, front),
            Vec3::Z,
            r * 0.97,
            0.008,
            TAU,
            seg,
            8,
        ),
    );
    m
}

/// Strobe panel: wide flat housing with a frosted window facing −Z.
fn strobe_body(l: f32, w: f32, back: f32, front: f32) -> Model {
    let mut m = Model::default();
    m.add(
        BODY,
        chamfer_box(
            Vec3::new(-l / 2.0, -w / 2.0, front + 0.008),
            Vec3::new(l / 2.0, w / 2.0, back),
            0.015,
        ),
    );
    m.add(
        TRIM,
        cuboid(
            Vec3::new(-l / 2.0 + 0.01, -w / 2.0 + 0.008, front),
            Vec3::new(l / 2.0 - 0.01, w / 2.0 - 0.008, front + 0.008),
        ),
    );
    m.add(
        FROST,
        cuboid(
            Vec3::new(-l / 2.0 + 0.03, -w / 2.0 + 0.018, front - 0.002),
            Vec3::new(l / 2.0 - 0.03, w / 2.0 - 0.018, front + 0.004),
        ),
    );
    m.add(
        VENT,
        slats(
            Vec3::new(0.0, w / 2.0 + 0.001, (back + front) * 0.5),
            Vec3::new(0.025, 0.0, 0.0),
            13,
            Vec3::new(0.01, 0.004, (back - front) * 0.5),
        ),
    );
    bracket(&mut m, l / 2.0, back + 0.04, 0.05);
    m
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl Pipe for MeshData {}

/// `(fixture dir, model name, file stem, model)` for every generated model.
pub fn all() -> Vec<(&'static str, &'static str, &'static str, Model)> {
    vec![
        // Spot: yoke axis at −0.12 below the mount, head 0.32 lower, beam
        // 0.2 below the tilt axis.
        (
            "generic-moving-spot",
            "Base",
            "generic_spot_base",
            moving_head_base(0.45, 0.35, 0.13),
        ),
        (
            "generic-moving-spot",
            "Yoke",
            "generic_spot_yoke",
            yoke(0.3, 0.05, 0.14, -0.32),
        ),
        (
            "generic-moving-spot",
            "Head",
            "generic_spot_head",
            spot_head(0.15, 0.115, 0.17, -0.2),
        ),
        // Wash: head 0.3 below the yoke axis, beam 0.17 below the tilt axis.
        (
            "generic-moving-wash",
            "Base",
            "generic_wash_base",
            moving_head_base(0.42, 0.32, 0.13),
        ),
        (
            "generic-moving-wash",
            "Yoke",
            "generic_wash_yoke",
            yoke(0.34, 0.05, 0.14, -0.3),
        ),
        (
            "generic-moving-wash",
            "Head",
            "generic_wash_head",
            wash_head(0.17, 0.155, 0.14, -0.17),
        ),
        (
            "generic-led-par",
            "Body",
            "generic_par_body",
            par_body(0.1, 0.08, -0.1),
        ),
        (
            "generic-blinder",
            "Body",
            "generic_blinder_body",
            blinder_body(0.5, 0.25),
        ),
        (
            "generic-blinder",
            "Cell",
            "generic_blinder_cell",
            blinder_cell(0.105, -0.06),
        ),
        (
            "generic-strobe",
            "Body",
            "generic_strobe_body",
            strobe_body(0.4, 0.12, 0.09, -0.08),
        ),
    ]
}
