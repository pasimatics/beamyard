//! Atmosphere: hazers and foggers.

use std::f32::consts::PI;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{
    catalog::MaterialHint,
    geometry::{Geometry, MeshOptions},
    primitives::{cuboid, cylinder, torus},
};

/// Kind of atmosphere machine (affects the renderer's effect, not the shape).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AtmosphereKind {
    /// Fine, long-lasting haze.
    Hazer,
    /// Dense fog / smoke.
    Fogger,
    /// Low-lying fog.
    LowFog,
}

/// A box-shaped atmosphere machine standing on the floor (origin = floor
/// center), with its nozzle on the front (−Y). Connector `"nozzle"` marks
/// the output and points in the emission direction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HazerSpec {
    pub kind: AtmosphereKind,
    /// Body size (x, y, z) in meters.
    pub size: [f32; 3],
}

impl HazerSpec {
    /// Generates the machine geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let [w, d, h] = self.size;
        let (hw, hd) = (w / 2.0, d / 2.0);
        let nozzle_len = 0.04f32.min(d * 0.2);
        // Body (leaves room in front for the nozzle so bounds equal `size`).
        let body_front = -hd + nozzle_len;
        // Carry handle (half torus) on top; the total height equals `size`.
        let hr = (d * 0.25).min(h * 0.15);
        let wire = 0.008;
        let handle = hr > 2.0 * wire;
        let body_h = if handle { h - hr - wire } else { h };
        g.add(
            primary,
            &cuboid(Vec3::new(-hw, body_front, 0.0), Vec3::new(hw, hd, body_h)),
        );
        let nz = body_h * 0.55;
        let nr = (body_h.min(w) * 0.12).max(0.01);
        g.add(
            MaterialHint::Steel,
            &cylinder(
                Vec3::new(0.0, body_front, nz),
                Vec3::new(0.0, -hd, nz),
                nr,
                opts.segments,
            ),
        );
        if handle {
            g.add(
                MaterialHint::BlackSteel,
                &torus(
                    Vec3::new(0.0, 0.0, body_h),
                    Vec3::NEG_X,
                    hr,
                    wire,
                    PI,
                    opts.small(),
                    5,
                ),
            );
        }
        g.connector("nozzle", Vec3::new(0.0, -hd, nz), Vec3::NEG_Y);
        g.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
        g
    }
}
