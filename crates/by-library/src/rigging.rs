//! Rigging: chain hoists, pipes/battens, clamps, bridles.

use std::f32::consts::{PI, TAU};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{
    catalog::MaterialHint,
    geometry::{Geometry, MeshOptions},
    primitives::{box_centered, cylinder, sphere, torus},
};

fn default_hoist_body() -> [f32; 3] {
    [0.25, 0.3, 0.4]
}

/// Ring radius / wire radius of hooks and shackles.
const HOOK_R: f32 = 0.035;
const HOOK_WIRE: f32 = 0.01;

/// An electric chain hoist hanging from its suspension hook.
///
/// Origin = top of the suspension hook (connector `"top"`, +Z). Below hang
/// the body, the load chain (`chain_length`) and the load hook whose bottom
/// is connector `"load"` (−Z).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoistSpec {
    /// Load chain length below the body (m).
    pub chain_length: f32,
    /// Body size (x, y, z) in meters.
    #[serde(default = "default_hoist_body")]
    pub body: [f32; 3],
}

impl HoistSpec {
    /// Total height from suspension point to load hook.
    pub fn total_height(&self) -> f32 {
        4.0 * (HOOK_R + HOOK_WIRE) + self.body[2] + self.chain_length
    }

    /// Generates the hoist geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let seg = opts.segments;
        let ring = HOOK_R + HOOK_WIRE;
        let steel = MaterialHint::Steel;
        let hook = |g: &mut Geometry, top: f32| {
            g.add(
                steel,
                &torus(
                    Vec3::new(0.0, 0.0, top - ring),
                    Vec3::Y,
                    HOOK_R,
                    HOOK_WIRE,
                    TAU,
                    seg,
                    8,
                ),
            );
        };
        hook(&mut g, 0.0);
        let body_top = -2.0 * ring;
        let [bx, by, bz] = self.body;
        g.add(
            primary,
            &box_centered(
                Vec3::new(0.0, 0.0, body_top - bz / 2.0),
                Vec3::new(bx * 0.8, by, bz),
            ),
        );
        // Motor drum on the side.
        g.add(
            primary,
            &cylinder(
                Vec3::new(-bx / 2.0, 0.0, body_top - bz * 0.45),
                Vec3::new(bx / 2.0, 0.0, body_top - bz * 0.45),
                (by.min(bz) * 0.45).min(bz * 0.45),
                seg,
            ),
        );
        let body_bottom = body_top - bz;
        let chain_bottom = body_bottom - self.chain_length;
        if self.chain_length > 0.0 {
            g.add(
                steel,
                &cylinder(
                    Vec3::new(0.0, 0.0, body_bottom),
                    Vec3::new(0.0, 0.0, chain_bottom),
                    0.006,
                    opts.small().min(6),
                ),
            );
        }
        hook(&mut g, chain_bottom);
        // Chain bag beside the body.
        g.add(
            MaterialHint::Fabric,
            &cylinder(
                Vec3::new(0.0, by / 2.0 + 0.08, body_bottom),
                Vec3::new(0.0, by / 2.0 + 0.08, body_bottom + bz * 0.6),
                0.08,
                seg,
            ),
        );
        g.connector("top", Vec3::ZERO, Vec3::Z);
        g.connector(
            "load",
            Vec3::new(0.0, 0.0, chain_bottom - 2.0 * ring),
            Vec3::NEG_Z,
        );
        g
    }
}

fn default_pipe_diameter() -> f32 {
    0.048
}

/// A pipe / batten along +X from `x = 0` to `length`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipeSpec {
    pub length: f32,
    #[serde(default = "default_pipe_diameter")]
    pub diameter: f32,
}

impl PipeSpec {
    /// Generates the pipe geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let r = self.diameter / 2.0;
        g.add(
            primary,
            &cylinder(Vec3::ZERO, Vec3::X * self.length, r, opts.segments),
        );
        g.connector("start", Vec3::ZERO, Vec3::NEG_X);
        g.connector("end", Vec3::X * self.length, Vec3::X);
        g.connector("pick", Vec3::new(self.length / 2.0, 0.0, r), Vec3::Z);
        g
    }
}

/// A half-coupler style clamp around a tube along X through the origin.
/// Connector `"mount"` (−Z) is where a fixture is attached.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClampSpec {
    /// Diameter of the tube it clamps on.
    #[serde(default = "default_pipe_diameter")]
    pub tube_diameter: f32,
}

impl ClampSpec {
    /// Generates the clamp geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let wire = 0.007;
        let ring = self.tube_diameter / 2.0 + wire;
        g.add(
            primary,
            &torus(
                Vec3::ZERO,
                Vec3::X,
                ring,
                wire,
                TAU,
                opts.segments.max(8),
                6,
            ),
        );
        // Jaw and bolt below the tube.
        let jaw_top = -ring;
        g.add(
            primary,
            &box_centered(
                Vec3::new(0.0, 0.0, jaw_top - 0.01),
                Vec3::new(0.04, 0.03, 0.02),
            ),
        );
        let bolt_bottom = jaw_top - 0.045;
        g.add(
            MaterialHint::Steel,
            &cylinder(
                Vec3::new(0.0, 0.0, jaw_top - 0.02),
                Vec3::new(0.0, 0.0, bolt_bottom),
                0.006,
                opts.small(),
            ),
        );
        g.connector("mount", Vec3::new(0.0, 0.0, bolt_bottom), Vec3::NEG_Z);
        g.connector("tube", Vec3::new(0.0, 0.0, ring + wire), Vec3::Z);
        g
    }
}

fn default_bridle_height() -> f32 {
    1.0
}

/// A two-leg bridle placeholder: legs from `(±span/2, 0, 0)` up to an apex
/// shackle at `(0, 0, height)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridleSpec {
    pub span: f32,
    #[serde(default = "default_bridle_height")]
    pub height: f32,
}

impl BridleSpec {
    /// Leg angle from vertical, in degrees.
    pub fn leg_angle_deg(&self) -> f32 {
        (self.span / 2.0).atan2(self.height).to_degrees()
    }

    /// Generates the bridle geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let apex = Vec3::Z * self.height;
        let seg = opts.small().min(6);
        for sx in [-1.0, 1.0] {
            let p = Vec3::X * sx * self.span / 2.0;
            g.add(primary, &cylinder(p, apex, 0.005, seg));
            g.add(primary, &sphere(p, 0.012, seg, 4));
        }
        g.add(
            primary,
            &torus(
                apex + Vec3::Z * 0.025,
                Vec3::Y,
                0.02,
                0.006,
                PI * 2.0,
                seg.max(8),
                5,
            ),
        );
        g.connector("apex", apex + Vec3::Z * 0.051, Vec3::Z);
        g.connector("left", Vec3::X * -self.span / 2.0, Vec3::NEG_Z);
        g.connector("right", Vec3::X * self.span / 2.0, Vec3::NEG_Z);
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hoist_height_matches_chain() {
        let h = HoistSpec {
            chain_length: 5.0,
            body: default_hoist_body(),
        };
        let g = h.build(MaterialHint::BlackSteel, &MeshOptions::default());
        let (lo, hi) = g.merged().bounds();
        assert!(hi.z.abs() < 1e-4, "{hi}");
        assert!((lo.z + h.total_height()).abs() < 1e-3, "{lo}");
        let load = g.connectors.iter().find(|c| c.name == "load").unwrap();
        assert!((load.position.z + h.total_height()).abs() < 1e-4);
    }

    #[test]
    fn pipe_length() {
        let g = PipeSpec {
            length: 3.0,
            diameter: 0.048,
        }
        .build(MaterialHint::BlackSteel, &MeshOptions::default());
        assert!((g.merged().size().x - 3.0).abs() < 1e-5);
    }

    #[test]
    fn bridle_angle() {
        let b = BridleSpec {
            span: 2.0,
            height: 1.0,
        };
        assert!((b.leg_angle_deg() - 45.0).abs() < 1e-3);
    }
}
