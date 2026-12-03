//! Parametric truss generator (ladder / triangle / square box truss) and
//! ground-support parts.
//!
//! Local frame of a straight truss: it runs along **+X from `x = 0` to
//! `x = length`**, its cross-section is centered on the X axis (Y = side,
//! Z = up). Connectors `"start"` (at the origin, pointing −X) and `"end"`
//! (pointing +X) mark the coupling planes. Arcs start the same way and bend
//! towards +Y. Junctions (corners, T-pieces, cubes) are centered on the
//! origin with one connector per arm.
//!
//! All names are generic; `width` is the outer chord-to-chord dimension
//! (e.g. 0.29 m for a "F34-style" 4-chord truss).

use glam::{Affine3A, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    catalog::MaterialHint,
    geometry::{Geometry, MeshOptions},
    primitives::{Caps, box_centered, cone, cylinder, frustum, torus, tube},
};

/// Length of the conical coupler block at each chord end.
pub const END_BLOCK: f32 = 0.06;
/// Maximum arc angle per chord segment when sweeping curved truss.
const ARC_STEP_DEG: f32 = 7.5;

fn default_chord() -> f32 {
    0.05
}
fn default_brace() -> f32 {
    0.018
}

/// Cross-section type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrussProfile {
    /// Two chords, one above the other (upright ladder).
    Ladder,
    /// Three chords, apex up.
    Triangle,
    /// Four chords (box truss).
    Square,
}

impl TrussProfile {
    /// Number of main chords.
    pub fn chords(self) -> usize {
        match self {
            TrussProfile::Ladder => 2,
            TrussProfile::Triangle => 3,
            TrussProfile::Square => 4,
        }
    }
}

/// Arm direction of a junction (corner, T, cube).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrussArm {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl TrussArm {
    /// All six directions.
    pub const ALL: [TrussArm; 6] = [
        TrussArm::PosX,
        TrussArm::NegX,
        TrussArm::PosY,
        TrussArm::NegY,
        TrussArm::PosZ,
        TrussArm::NegZ,
    ];

    /// Unit direction.
    pub fn dir(self) -> Vec3 {
        match self {
            TrussArm::PosX => Vec3::X,
            TrussArm::NegX => Vec3::NEG_X,
            TrussArm::PosY => Vec3::Y,
            TrussArm::NegY => Vec3::NEG_Y,
            TrussArm::PosZ => Vec3::Z,
            TrussArm::NegZ => Vec3::NEG_Z,
        }
    }

    /// Connector name (`"+x"`, `"-z"`, ...).
    pub fn name(self) -> &'static str {
        match self {
            TrussArm::PosX => "+x",
            TrussArm::NegX => "-x",
            TrussArm::PosY => "+y",
            TrussArm::NegY => "-y",
            TrussArm::PosZ => "+z",
            TrussArm::NegZ => "-z",
        }
    }

    /// Cross-section axes (side, up) for a truss arm running along this direction.
    fn section_axes(self) -> (Vec3, Vec3) {
        match self {
            TrussArm::PosX | TrussArm::NegX => (Vec3::Y, Vec3::Z),
            TrussArm::PosY | TrussArm::NegY => (Vec3::X, Vec3::Z),
            TrussArm::PosZ | TrussArm::NegZ => (Vec3::Y, Vec3::X),
        }
    }
}

/// Shape of a truss piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TrussShape {
    /// Straight segment along +X.
    Straight { length: f32 },
    /// Circle segment in the XY plane, starting along +X and bending towards
    /// +Y. `radius` is measured to the truss center line.
    Arc { radius: f32, angle_deg: f32 },
    /// Box-corner node (cube of `width`) with the given open arms. With
    /// `arm_length > 0` a straight stub is added on each arm.
    Junction {
        arms: Vec<TrussArm>,
        #[serde(default)]
        arm_length: f32,
    },
}

/// Parameters of a truss piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrussSpec {
    pub profile: TrussProfile,
    /// Outer width of the cross-section in meters (outside of chords).
    pub width: f32,
    /// Main chord tube diameter (m).
    #[serde(default = "default_chord")]
    pub chord_diameter: f32,
    /// Bracing tube diameter (m).
    #[serde(default = "default_brace")]
    pub brace_diameter: f32,
    pub shape: TrussShape,
}

/// A local frame along a truss path.
#[derive(Debug, Clone, Copy)]
struct Frame {
    origin: Vec3,
    tangent: Vec3,
    side: Vec3,
    up: Vec3,
}

impl Frame {
    fn point(&self, offset: Vec2) -> Vec3 {
        self.origin + self.side * offset.x + self.up * offset.y
    }
}

#[derive(Debug, Clone, Copy)]
enum Path {
    Line {
        origin: Vec3,
        tangent: Vec3,
        side: Vec3,
        up: Vec3,
        length: f32,
    },
    Arc {
        radius: f32,
        angle: f32,
    },
}

impl Path {
    fn straight(length: f32) -> Path {
        Path::Line {
            origin: Vec3::ZERO,
            tangent: Vec3::X,
            side: Vec3::Y,
            up: Vec3::Z,
            length,
        }
    }

    fn length(&self) -> f32 {
        match *self {
            Path::Line { length, .. } => length,
            Path::Arc { radius, angle } => radius * angle,
        }
    }

    fn at(&self, s: f32) -> Frame {
        match *self {
            Path::Line {
                origin,
                tangent,
                side,
                up,
                ..
            } => Frame {
                origin: origin + tangent * s,
                tangent,
                side,
                up,
            },
            Path::Arc { radius, .. } => {
                let a = s / radius;
                let (sin, cos) = a.sin_cos();
                Frame {
                    origin: Vec3::new(radius * sin, radius * (1.0 - cos), 0.0),
                    tangent: Vec3::new(cos, sin, 0.0),
                    side: Vec3::new(-sin, cos, 0.0),
                    up: Vec3::Z,
                }
            }
        }
    }

    /// Number of straight pieces used to approximate a chord.
    fn pieces(&self) -> usize {
        match *self {
            Path::Line { .. } => 1,
            Path::Arc { angle, .. } => (angle.to_degrees() / ARC_STEP_DEG).ceil().max(1.0) as usize,
        }
    }
}

impl TrussSpec {
    fn chord_radius(&self) -> f32 {
        self.chord_diameter * 0.5
    }

    /// Center-to-center chord spacing.
    pub fn chord_spacing(&self) -> f32 {
        (self.width - self.chord_diameter).max(0.01)
    }

    /// Chord center offsets in the (side, up) plane, in cyclic order.
    fn chord_offsets(&self) -> Vec<Vec2> {
        let c = self.chord_spacing();
        match self.profile {
            TrussProfile::Ladder => vec![Vec2::new(0.0, -c / 2.0), Vec2::new(0.0, c / 2.0)],
            TrussProfile::Triangle => {
                let h = c * 3f32.sqrt() / 2.0;
                vec![
                    Vec2::new(-c / 2.0, -h / 2.0),
                    Vec2::new(c / 2.0, -h / 2.0),
                    Vec2::new(0.0, h / 2.0),
                ]
            }
            TrussProfile::Square => vec![
                Vec2::new(-c / 2.0, -c / 2.0),
                Vec2::new(c / 2.0, -c / 2.0),
                Vec2::new(c / 2.0, c / 2.0),
                Vec2::new(-c / 2.0, c / 2.0),
            ],
        }
    }

    /// Pairs of chord indices forming a braced face.
    fn faces(&self) -> Vec<(usize, usize)> {
        let n = self.profile.chords();
        if n == 2 {
            vec![(0, 1)]
        } else {
            (0..n).map(|i| (i, (i + 1) % n)).collect()
        }
    }

    /// Length along the center line (straight and arc shapes).
    pub fn length(&self) -> f32 {
        match &self.shape {
            TrussShape::Straight { length } => *length,
            TrussShape::Arc { radius, angle_deg } => radius * angle_deg.to_radians(),
            TrussShape::Junction { arm_length, .. } => self.width + 2.0 * arm_length,
        }
    }

    /// Generates the truss geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        match &self.shape {
            TrussShape::Straight { length } => {
                self.sweep(
                    &mut g,
                    &Path::straight(*length),
                    primary,
                    opts,
                    Some("start"),
                    "end",
                );
            }
            TrussShape::Arc { radius, angle_deg } => {
                let path = Path::Arc {
                    radius: radius.max(self.width),
                    angle: angle_deg.to_radians().clamp(1e-3, std::f32::consts::TAU),
                };
                self.sweep(&mut g, &path, primary, opts, Some("start"), "end");
            }
            TrussShape::Junction { arms, arm_length } => {
                self.junction(&mut g, arms, *arm_length, primary, opts);
            }
        }
        g
    }

    /// Sweeps the cross-section along `path`.
    fn sweep(
        &self,
        g: &mut Geometry,
        path: &Path,
        mat: MaterialHint,
        opts: &MeshOptions,
        start_name: Option<&str>,
        end_name: &str,
    ) {
        let len = path.length().max(1e-3);
        let r = self.chord_radius();
        let rb = self.brace_diameter * 0.5;
        let seg = opts.segments;
        let small = opts.small();
        let offsets = self.chord_offsets();
        let pieces = path.pieces();

        // Chords.
        for off in &offsets {
            for i in 0..pieces {
                let s0 = len * i as f32 / pieces as f32;
                let s1 = len * (i + 1) as f32 / pieces as f32;
                let a = path.at(s0).point(*off);
                let b = path.at(s1).point(*off);
                g.add(mat, &tube(a, b, r, seg));
            }
        }

        // Conical coupler blocks at both ends (flush with the chord outside).
        let block = END_BLOCK.min(len / 2.0);
        for (s, dir_sign) in [(0.0, 1.0), (len, -1.0)] {
            let f = path.at(s);
            for off in &offsets {
                let inward = Vec2::new(-off.x.signum(), -off.y.signum());
                let inward = Vec2::new(
                    if off.x.abs() < 1e-6 { 0.0 } else { inward.x },
                    if off.y.abs() < 1e-6 { 0.0 } else { inward.y },
                );
                let p = f.point(*off + inward * 0.2 * r);
                let t = f.tangent * dir_sign;
                let mid = p + t * block * 0.6;
                let tip = p + t * block;
                g.add(mat, &cylinder(p, mid, r * 1.2, seg));
                g.add(mat, &frustum(mid, tip, r * 1.2, r, seg, Caps::NONE));
            }
        }

        // End frames and zig-zag diagonals.
        let faces = self.faces();
        let s0 = block;
        let s1 = len - block;
        let frame_at = |g: &mut Geometry, s: f32| {
            let f = path.at(s);
            for &(i, j) in &faces {
                g.add(
                    mat,
                    &tube(f.point(offsets[i]), f.point(offsets[j]), rb, small),
                );
            }
        };
        frame_at(g, s0);
        if s1 - s0 > 0.05 {
            frame_at(g, s1);
            let pitch = self.chord_spacing().max(0.1);
            let panels = ((s1 - s0) / pitch).round().max(1.0) as usize;
            for p in 0..panels {
                let sa = s0 + (s1 - s0) * p as f32 / panels as f32;
                let sb = s0 + (s1 - s0) * (p + 1) as f32 / panels as f32;
                let (fa, fb) = (path.at(sa), path.at(sb));
                for (k, &(i, j)) in faces.iter().enumerate() {
                    let (from, to) = if (p + k).is_multiple_of(2) {
                        (i, j)
                    } else {
                        (j, i)
                    };
                    g.add(
                        mat,
                        &tube(fa.point(offsets[from]), fb.point(offsets[to]), rb, small),
                    );
                }
            }
        }

        let f0 = path.at(0.0);
        let f1 = path.at(len);
        if let Some(name) = start_name {
            g.connector(name, f0.origin, -f0.tangent);
        }
        g.connector(end_name, f1.origin, f1.tangent);
    }

    /// Cube node with open arms.
    fn junction(
        &self,
        g: &mut Geometry,
        arms: &[TrussArm],
        arm_length: f32,
        mat: MaterialHint,
        opts: &MeshOptions,
    ) {
        let w = self.width;
        let half = w / 2.0;
        let c = self.chord_spacing() / 2.0;
        let r = self.chord_radius();
        let rb = self.brace_diameter * 0.5;
        let seg = opts.segments;
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];

        // 12 edges, each spanning the full cube along its axis.
        for k in 0..3 {
            let (a, b, n) = (axes[(k + 1) % 3], axes[(k + 2) % 3], axes[k]);
            for (sa, sb) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let base = a * sa * c + b * sb * c;
                g.add(mat, &cylinder(base - n * half, base + n * half, r, seg));
            }
        }

        // Coupler blocks on open faces, diagonals on closed faces.
        for arm in TrussArm::ALL {
            let n = arm.dir();
            let (u, v) = arm.section_axes();
            if arms.contains(&arm) {
                for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let p = n * half + u * su * (c - 0.2 * r) + v * sv * (c - 0.2 * r);
                    let mid = p - n * END_BLOCK * 0.6;
                    g.add(mat, &cylinder(p, mid, r * 1.2, seg));
                    g.add(
                        mat,
                        &frustum(mid, p - n * END_BLOCK, r * 1.2, r, seg, Caps::NONE),
                    );
                }
                if arm_length > 1e-3 {
                    let path = Path::Line {
                        origin: n * half,
                        tangent: n,
                        side: u,
                        up: v,
                        length: arm_length,
                    };
                    self.sweep(g, &path, mat, opts, None, arm.name());
                } else {
                    g.connector(arm.name(), n * half, n);
                }
            } else {
                let p0 = n * c - u * c - v * c;
                let p1 = n * c + u * c + v * c;
                g.add(mat, &tube(p0, p1, rb, opts.small()));
            }
        }
    }
}

/// Ground-support part type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GroundSupportPart {
    /// Square floor plate with coupler stubs; tower stands on `"top"`.
    BasePlate { size: f32, thickness: f32 },
    /// Vertical square truss section from `z = 0` to `height`.
    Tower { height: f32 },
    /// Sleeve block sliding on a tower, centered on the origin, with side
    /// connectors for horizontal truss and a hoist eye on top.
    Sleeve { height: f32 },
}

/// Parameters of a ground-support part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroundSupportSpec {
    /// Outer width of the (square) tower truss.
    pub truss_width: f32,
    pub part: GroundSupportPart,
}

impl GroundSupportSpec {
    fn tower_truss(&self, height: f32) -> TrussSpec {
        TrussSpec {
            profile: TrussProfile::Square,
            width: self.truss_width,
            chord_diameter: default_chord(),
            brace_diameter: default_brace(),
            shape: TrussShape::Straight { length: height },
        }
    }

    /// Generates the part geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let w = self.truss_width;
        let seg = opts.segments;
        match self.part {
            GroundSupportPart::BasePlate { size, thickness } => {
                g.add(
                    primary,
                    &box_centered(
                        Vec3::new(0.0, 0.0, thickness / 2.0),
                        Vec3::new(size, size, thickness),
                    ),
                );
                let c = (w - default_chord()) / 2.0;
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let p = Vec3::new(sx * c, sy * c, thickness);
                    g.add(
                        MaterialHint::Steel,
                        &cone(p, p + Vec3::Z * 0.05, default_chord() * 0.4, seg),
                    );
                }
                g.connector("top", Vec3::new(0.0, 0.0, thickness), Vec3::Z);
                g.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
            }
            GroundSupportPart::Tower { height } => {
                let truss = self.tower_truss(height).build(primary, opts);
                // +X (truss axis) → +Z.
                let rot = Affine3A::from_quat(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));
                let mut t = Geometry::default();
                t.merge(&truss, rot, "");
                for c in &mut t.connectors {
                    c.name = match c.name.as_str() {
                        "start" => "bottom".into(),
                        _ => "top".into(),
                    };
                }
                g = t;
            }
            GroundSupportPart::Sleeve { height } => {
                let clearance = 0.02;
                let plate = 0.012;
                let outer = w + 2.0 * (clearance + plate);
                let inner_half = w / 2.0 + clearance;
                for arm in [
                    TrussArm::PosX,
                    TrussArm::NegX,
                    TrussArm::PosY,
                    TrussArm::NegY,
                ] {
                    let n = arm.dir();
                    let (u, _) = arm.section_axes();
                    let center = n * (inner_half + plate / 2.0);
                    let size = n.abs() * plate + u.abs() * outer + Vec3::Z * height;
                    g.add(primary, &box_centered(center, size));
                    g.connector(arm.name(), n * outer / 2.0, n);
                }
                // Hoist eye on top.
                let eye_r = 0.03;
                g.add(
                    MaterialHint::Steel,
                    &torus(
                        Vec3::new(0.0, 0.0, height / 2.0 + eye_r),
                        Vec3::Y,
                        eye_r,
                        0.008,
                        std::f32::consts::TAU,
                        seg,
                        6,
                    ),
                );
                g.connector("top", Vec3::new(0.0, 0.0, height / 2.0), Vec3::Z);
                g.connector("bottom", Vec3::new(0.0, 0.0, -height / 2.0), Vec3::NEG_Z);
                g.connector(
                    "hoist",
                    Vec3::new(0.0, 0.0, height / 2.0 + 2.0 * eye_r + 0.008),
                    Vec3::Z,
                );
            }
        }
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(profile: TrussProfile, shape: TrussShape) -> TrussSpec {
        TrussSpec {
            profile,
            width: 0.29,
            chord_diameter: 0.05,
            brace_diameter: 0.018,
            shape,
        }
    }

    fn close(a: Vec3, b: Vec3, tol: f32) -> bool {
        (a - b).abs().max_element() <= tol
    }

    #[test]
    fn straight_square_dimensions() {
        let s = spec(TrussProfile::Square, TrussShape::Straight { length: 2.0 });
        let g = s.build(MaterialHint::Aluminium, &MeshOptions::default());
        let m = g.merged();
        m.validate().unwrap();
        let (lo, hi) = m.bounds();
        assert!(close(lo, Vec3::new(0.0, -0.145, -0.145), 1e-3), "{lo}");
        assert!(close(hi, Vec3::new(2.0, 0.145, 0.145), 1e-3), "{hi}");
        assert_eq!(g.connectors.len(), 2);
        assert_eq!(g.connectors[0].position, Vec3::ZERO);
        assert_eq!(g.connectors[0].direction, Vec3::NEG_X);
        assert!(close(
            g.connectors[1].position,
            Vec3::new(2.0, 0.0, 0.0),
            1e-5
        ));
        assert!(m.triangle_count() < 4000, "{}", m.triangle_count());
    }

    #[test]
    fn ladder_and_triangle() {
        for p in [TrussProfile::Ladder, TrussProfile::Triangle] {
            let m = spec(p, TrussShape::Straight { length: 1.0 })
                .build(MaterialHint::Aluminium, &MeshOptions::default())
                .merged();
            m.validate().unwrap();
            let size = m.size();
            assert!((size.x - 1.0).abs() < 1e-4);
            assert!(size.y <= 0.291 && size.z <= 0.291, "{size}");
        }
    }

    #[test]
    fn arc_ends() {
        let s = spec(
            TrussProfile::Square,
            TrussShape::Arc {
                radius: 3.0,
                angle_deg: 90.0,
            },
        );
        let g = s.build(MaterialHint::Aluminium, &MeshOptions::default());
        g.merged().validate().unwrap();
        let end = &g.connectors[1];
        assert!(
            close(end.position, Vec3::new(3.0, 3.0, 0.0), 1e-4),
            "{}",
            end.position
        );
        assert!(close(end.direction, Vec3::Y, 1e-5));
    }

    #[test]
    fn cube_and_corner() {
        let cube = spec(
            TrussProfile::Square,
            TrussShape::Junction {
                arms: TrussArm::ALL.to_vec(),
                arm_length: 0.0,
            },
        )
        .build(MaterialHint::Aluminium, &MeshOptions::default());
        let m = cube.merged();
        m.validate().unwrap();
        assert!(close(m.size(), Vec3::splat(0.29), 1e-3), "{}", m.size());
        assert_eq!(cube.connectors.len(), 6);

        let corner = spec(
            TrussProfile::Square,
            TrussShape::Junction {
                arms: vec![TrussArm::NegX, TrussArm::PosY],
                arm_length: 0.5,
            },
        )
        .build(MaterialHint::Aluminium, &MeshOptions::default());
        assert_eq!(corner.connectors.len(), 2);
        let py = corner.connectors.iter().find(|c| c.name == "+y").unwrap();
        assert!(close(py.position, Vec3::new(0.0, 0.645, 0.0), 1e-4));
        assert!(close(py.direction, Vec3::Y, 1e-5));
    }

    #[test]
    fn tower_is_vertical() {
        let g = GroundSupportSpec {
            truss_width: 0.29,
            part: GroundSupportPart::Tower { height: 3.0 },
        }
        .build(MaterialHint::Aluminium, &MeshOptions::default());
        let (lo, hi) = g.merged().bounds();
        assert!(lo.z.abs() < 1e-4 && (hi.z - 3.0).abs() < 1e-4);
        let top = g.connectors.iter().find(|c| c.name == "top").unwrap();
        assert!(close(top.direction, Vec3::Z, 1e-5));
    }
}
