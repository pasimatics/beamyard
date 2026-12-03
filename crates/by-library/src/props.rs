//! Props: mannequin, lighting desk, speakers, line arrays, generic boxes.
//!
//! Floor-standing props have their origin at floor level in the center of
//! their footprint and face −Y.

use glam::{Affine3A, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::{
    catalog::MaterialHint,
    geometry::{Geometry, MeshOptions},
    primitives::{
        Caps, bar, box_centered, cuboid, cylinder, frustum, hexahedron, oriented_box, sphere,
    },
};

fn default_person_height() -> f32 {
    1.8
}

/// A simple human mannequin built from primitives, standing on the floor
/// and facing −Y.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MannequinSpec {
    #[serde(default = "default_person_height")]
    pub height: f32,
}

impl MannequinSpec {
    /// Generates the mannequin (modeled at 1.8 m, then scaled uniformly).
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let seg = opts.segments.max(8);
        let rings = (seg / 2).max(4);
        let mut g = Geometry::default();
        let m = primary;
        let v = Vec3::new;
        for sx in [-1.0f32, 1.0] {
            let x = sx * 0.1;
            // Foot, leg, arm, hand.
            g.add(m, &box_centered(v(x, -0.04, 0.03), v(0.1, 0.26, 0.06)));
            g.add(
                m,
                &frustum(
                    v(x, 0.0, 0.06),
                    v(x, 0.0, 0.92),
                    0.05,
                    0.08,
                    seg,
                    Caps::BOTH,
                ),
            );
            let shoulder = v(sx * 0.21, 0.0, 1.42);
            let wrist = v(sx * 0.25, 0.0, 0.8);
            g.add(m, &frustum(shoulder, wrist, 0.045, 0.035, seg, Caps::BOTH));
            g.add(m, &sphere(shoulder, 0.05, seg, rings));
            g.add(m, &sphere(wrist - Vec3::Z * 0.04, 0.045, seg, rings));
        }
        // Pelvis and torso (elliptical cross-section via non-uniform scale).
        let flat =
            |c: Vec3, s: Vec3| Affine3A::from_scale_rotation_translation(s, Quat::IDENTITY, c);
        g.add_transformed(
            m,
            &sphere(Vec3::ZERO, 1.0, seg, rings),
            flat(v(0.0, 0.0, 0.95), v(0.17, 0.11, 0.1)),
        );
        g.add_transformed(
            m,
            &frustum(Vec3::ZERO, Vec3::Z * 0.5, 0.16, 0.2, seg, Caps::NONE),
            flat(v(0.0, 0.0, 0.95), v(1.0, 0.6, 1.0)),
        );
        g.add_transformed(
            m,
            &sphere(Vec3::ZERO, 1.0, seg, rings),
            flat(v(0.0, 0.0, 1.45), v(0.2, 0.12, 0.07)),
        );
        // Neck and head.
        g.add(m, &cylinder(v(0.0, 0.0, 1.47), v(0.0, 0.0, 1.6), 0.05, seg));
        g.add_transformed(
            m,
            &sphere(Vec3::ZERO, 1.0, seg, rings),
            flat(v(0.0, -0.01, 1.685), v(0.09, 0.105, 0.115)),
        );

        let k = self.height / 1.8;
        let mut out = Geometry::default();
        out.merge(&g, Affine3A::from_scale(Vec3::splat(k)), "");
        out.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
        out.connector("top", Vec3::Z * self.height, Vec3::Z);
        out
    }
}

fn default_table_height() -> f32 {
    0.75
}

/// A lighting console, optionally on a table. The operator stands at −Y.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeskSpec {
    /// Console width (m).
    pub width: f32,
    /// Console depth (m).
    pub depth: f32,
    /// Table height below the console; `0` = console only.
    #[serde(default = "default_table_height")]
    pub table_height: f32,
    /// Number of screens on the back edge.
    #[serde(default)]
    pub screens: u32,
}

impl DeskSpec {
    /// Generates the desk geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let (w, d, t) = (self.width, self.depth, self.table_height.max(0.0));
        let (hw, hd) = (w / 2.0, d / 2.0);
        if t > 0.0 {
            let tw = hw + 0.1;
            let td = hd + 0.1;
            g.add(
                MaterialHint::BlackPlastic,
                &cuboid(Vec3::new(-tw, -td, t - 0.03), Vec3::new(tw, td, t)),
            );
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let p = Vec3::new(sx * (tw - 0.05), sy * (td - 0.05), 0.0);
                g.add(
                    MaterialHint::BlackSteel,
                    &bar(p, p + Vec3::Z * (t - 0.03), 0.04),
                );
            }
        }
        // Console base and a tilted top (low front, high back).
        let base_h = 0.05;
        g.add(
            primary,
            &cuboid(Vec3::new(-hw, -hd, t), Vec3::new(hw, hd, t + base_h)),
        );
        let rise = 0.12;
        let z0 = t + base_h;
        let (zf, zb) = (z0 + 0.02, z0 + rise);
        g.add(
            primary,
            &hexahedron([
                Vec3::new(-hw, -hd, z0),
                Vec3::new(hw, -hd, z0),
                Vec3::new(hw, hd, z0),
                Vec3::new(-hw, hd, z0),
                Vec3::new(-hw, -hd, zf),
                Vec3::new(hw, -hd, zf),
                Vec3::new(hw, hd, zb),
                Vec3::new(-hw, hd, zb),
            ]),
        );
        // Screens on the back edge.
        let n = self.screens;
        if n > 0 {
            let sw = (w / n as f32) * 0.9;
            for i in 0..n {
                let x = -hw + w * (i as f32 + 0.5) / n as f32;
                let c = Vec3::new(x, hd - 0.04, t + base_h + rise + 0.18);
                let rot = Quat::from_rotation_x(-0.2);
                g.add(primary, &oriented_box(c, Vec3::new(sw, 0.03, 0.3), rot));
                // Display face on the operator side.
                g.add(
                    MaterialHint::Display,
                    &oriented_box(
                        c + rot * Vec3::new(0.0, -0.016, 0.0),
                        Vec3::new(sw * 0.94, 0.002, 0.27),
                        rot,
                    ),
                );
            }
        }
        let _ = opts;
        g.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
        g
    }
}

/// A box loudspeaker standing on the floor, front at −Y.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerSpec {
    /// Size (x, y, z) in meters.
    pub size: [f32; 3],
    /// Number of drivers on the front, stacked vertically.
    #[serde(default)]
    pub drivers: u32,
}

impl SpeakerSpec {
    /// Generates the speaker geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let [w, d, h] = self.size;
        let (hw, hd) = (w / 2.0, d / 2.0);
        let lip = 0.005;
        g.add(
            primary,
            &cuboid(Vec3::new(-hw, -hd + lip, 0.0), Vec3::new(hw, hd, h)),
        );
        let n = self.drivers;
        if n > 0 {
            let r = (w * 0.4).min(h / n as f32 * 0.4);
            for i in 0..n {
                let z = h * (i as f32 + 0.5) / n as f32;
                g.add(
                    MaterialHint::BlackSteel,
                    &cylinder(
                        Vec3::new(0.0, -hd + lip, z),
                        Vec3::new(0.0, -hd, z),
                        r,
                        opts.segments,
                    ),
                );
            }
        }
        g.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
        g.connector("top", Vec3::Z * h, Vec3::Z);
        g.connector("front", Vec3::new(0.0, -hd, h / 2.0), Vec3::NEG_Y);
        g
    }
}

fn default_array_box() -> [f32; 3] {
    [0.8, 0.5, 0.25]
}
fn default_splay() -> f32 {
    2.0
}

/// A flown line array: a rigging frame with `boxes` cabinets hanging below,
/// each tilted by an additional `splay_deg` (front at −Y, curving
/// downwards). Origin = rigging point on top of the frame (`"top"`, +Z).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineArraySpec {
    pub boxes: u32,
    #[serde(default = "default_array_box")]
    pub box_size: [f32; 3],
    #[serde(default = "default_splay")]
    pub splay_deg: f32,
}

impl LineArraySpec {
    /// Generates the line-array geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let [w, d, h] = self.box_size;
        let frame_h = 0.06;
        g.add(
            MaterialHint::BlackSteel,
            &cuboid(
                Vec3::new(-w / 2.0 - 0.05, -d / 2.0, -frame_h),
                Vec3::new(w / 2.0 + 0.05, d / 2.0, 0.0),
            ),
        );
        let cabinet = cuboid(Vec3::new(-w / 2.0, 0.0, -h), Vec3::new(w / 2.0, d, 0.0));
        let grille = cuboid(
            Vec3::new(-w / 2.0 + 0.02, -0.004, -h + 0.02),
            Vec3::new(w / 2.0 - 0.02, 0.0, -0.02),
        );
        let mut pivot = Vec3::new(0.0, -d / 2.0, -frame_h);
        let mut angle = 0.0f32;
        for i in 0..self.boxes {
            if i > 0 {
                angle += self.splay_deg.to_radians();
            }
            let rot = Quat::from_rotation_x(angle);
            let t = Affine3A::from_rotation_translation(rot, pivot);
            g.add_transformed(primary, &cabinet, t);
            g.add_transformed(MaterialHint::BlackSteel, &grille, t);
            pivot += rot * Vec3::new(0.0, 0.0, -h);
        }
        let _ = opts;
        g.connector("top", Vec3::ZERO, Vec3::Z);
        g
    }
}

/// A generic box prop (origin at floor center).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoxSpec {
    /// Size (x, y, z) in meters.
    pub size: [f32; 3],
}

impl BoxSpec {
    /// Generates the box geometry.
    pub fn build(&self, primary: MaterialHint, _opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let [w, d, h] = self.size;
        g.add(
            primary,
            &cuboid(
                Vec3::new(-w / 2.0, -d / 2.0, 0.0),
                Vec3::new(w / 2.0, d / 2.0, h),
            ),
        );
        g.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
        g.connector("top", Vec3::Z * h, Vec3::Z);
        g
    }
}

/// An externally provided model (e.g. glTF or GDTF geometry) that the
/// renderer loads itself. The generator only produces a placeholder box of
/// `size` (origin at floor center).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSpec {
    /// Asset path or URI, relative to `assets/library`.
    pub uri: String,
    /// Approximate size (x, y, z) for placeholders and bounds.
    pub size: [f32; 3],
}

impl ModelSpec {
    /// Generates the placeholder box.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        BoxSpec { size: self.size }.build(primary, opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mannequin_height() {
        for h in [1.8, 1.6] {
            let m = MannequinSpec { height: h }
                .build(MaterialHint::Mannequin, &MeshOptions::default())
                .merged();
            m.validate().unwrap();
            let (lo, hi) = m.bounds();
            assert!(lo.z.abs() < 1e-4 && (hi.z - h).abs() < 1e-3, "{lo} {hi}");
        }
    }

    #[test]
    fn line_array_hangs_below_origin() {
        let g = LineArraySpec {
            boxes: 8,
            box_size: default_array_box(),
            splay_deg: 3.0,
        }
        .build(MaterialHint::BlackPlastic, &MeshOptions::default());
        let m = g.merged();
        m.validate().unwrap();
        let (lo, hi) = m.bounds();
        assert!(hi.z.abs() < 1e-5);
        assert!(lo.z < -1.5 && lo.z > -2.1, "{lo}");
    }

    #[test]
    fn speaker_and_desk_bounds() {
        let m = SpeakerSpec {
            size: [0.6, 0.5, 1.0],
            drivers: 2,
        }
        .build(MaterialHint::BlackPlastic, &MeshOptions::default())
        .merged();
        let (lo, hi) = m.bounds();
        assert!((lo - Vec3::new(-0.3, -0.25, 0.0)).length() < 1e-5);
        assert!((hi - Vec3::new(0.3, 0.25, 1.0)).length() < 1e-5);

        let desk = DeskSpec {
            width: 1.2,
            depth: 0.7,
            table_height: 0.75,
            screens: 2,
        }
        .build(MaterialHint::BlackPlastic, &MeshOptions::default())
        .merged();
        desk.validate().unwrap();
        let (lo, hi) = desk.bounds();
        assert_eq!(lo.z, 0.0);
        assert!(hi.z > 0.9 && hi.z < 1.4);
    }
}
