//! Staging: decks, stairs, railings, risers.
//!
//! Floor-standing items have their origin at floor level in the center of
//! their footprint (stairs and railings: see their docs). The audience side
//! ("front") is −Y.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{
    catalog::MaterialHint,
    geometry::{Geometry, MeshOptions},
    primitives::{bar, box_centered, cuboid, cylinder},
};

fn default_frame_height() -> f32 {
    0.1
}
fn default_leg_size() -> f32 {
    0.05
}
fn default_legs() -> u32 {
    4
}

/// Deck top board thickness.
const TOP_THICKNESS: f32 = 0.022;

/// A stage deck (platform) on legs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckSpec {
    /// Size along X (m).
    pub width: f32,
    /// Size along Y (m).
    pub depth: f32,
    /// Height of the top surface above the floor (m).
    pub height: f32,
    /// Depth of the frame below the top surface.
    #[serde(default = "default_frame_height")]
    pub frame_height: f32,
    /// 4 or 6 legs (6 adds a leg in the middle of each long side).
    #[serde(default = "default_legs")]
    pub legs: u32,
    /// Square leg tube size.
    #[serde(default = "default_leg_size")]
    pub leg_size: f32,
}

impl DeckSpec {
    /// Generates the deck geometry.
    pub fn build(&self, primary: MaterialHint, _opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let (w, d, h) = (self.width, self.depth, self.height.max(0.05));
        let (hw, hd) = (w / 2.0, d / 2.0);
        let top_z = h - TOP_THICKNESS;
        g.add(
            primary,
            &cuboid(Vec3::new(-hw, -hd, top_z), Vec3::new(hw, hd, h)),
        );
        // Perimeter frame.
        let fh = self.frame_height.min(top_z).max(0.0);
        let t = 0.03;
        if fh > 0.0 {
            let z0 = top_z - fh;
            let frame = MaterialHint::Aluminium;
            g.add(
                frame,
                &cuboid(Vec3::new(-hw, -hd, z0), Vec3::new(hw, -hd + t, top_z)),
            );
            g.add(
                frame,
                &cuboid(Vec3::new(-hw, hd - t, z0), Vec3::new(hw, hd, top_z)),
            );
            g.add(
                frame,
                &cuboid(
                    Vec3::new(-hw, -hd + t, z0),
                    Vec3::new(-hw + t, hd - t, top_z),
                ),
            );
            g.add(
                frame,
                &cuboid(Vec3::new(hw - t, -hd + t, z0), Vec3::new(hw, hd - t, top_z)),
            );
        }
        // Legs.
        let s = self.leg_size;
        let inset = t + s / 2.0;
        let mut feet = vec![
            Vec3::new(-hw + inset, -hd + inset, 0.0),
            Vec3::new(hw - inset, -hd + inset, 0.0),
            Vec3::new(hw - inset, hd - inset, 0.0),
            Vec3::new(-hw + inset, hd - inset, 0.0),
        ];
        if self.legs >= 6 {
            if w >= d {
                feet.push(Vec3::new(0.0, -hd + inset, 0.0));
                feet.push(Vec3::new(0.0, hd - inset, 0.0));
            } else {
                feet.push(Vec3::new(-hw + inset, 0.0, 0.0));
                feet.push(Vec3::new(hw - inset, 0.0, 0.0));
            }
        }
        for f in feet {
            g.add(
                MaterialHint::BlackSteel,
                &box_centered(f + Vec3::Z * top_z / 2.0, Vec3::new(s, s, top_z)),
            );
        }
        g.connector("top", Vec3::new(0.0, 0.0, h), Vec3::Z);
        g.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
        g.connector("front", Vec3::new(0.0, -hd, h), Vec3::NEG_Y);
        g.connector("back", Vec3::new(0.0, hd, h), Vec3::Y);
        g.connector("left", Vec3::new(-hw, 0.0, h), Vec3::NEG_X);
        g.connector("right", Vec3::new(hw, 0.0, h), Vec3::X);
        g
    }
}

fn default_max_riser() -> f32 {
    0.18
}
fn default_tread() -> f32 {
    0.28
}

/// Height-adaptive stairs. They climb along +Y from the origin (front edge
/// of the first step, floor level, centered in X). The top tread level is the
/// target `height` itself (usually a deck), so the stairs end at
/// `y = depth()`, where connector `"top"` (pointing +Y) sits at `z = height`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StairsSpec {
    pub width: f32,
    /// Height to reach (m).
    pub height: f32,
    #[serde(default = "default_max_riser")]
    pub max_riser: f32,
    #[serde(default = "default_tread")]
    pub tread: f32,
}

impl StairsSpec {
    /// Number of risers (steps including the final step onto the target).
    pub fn risers(&self) -> u32 {
        ((self.height / self.max_riser.max(0.05)).ceil() as u32).max(2)
    }

    /// Horizontal run of the stairs.
    pub fn depth(&self) -> f32 {
        (self.risers() - 1) as f32 * self.tread
    }

    /// Generates the stairs geometry (solid blocks).
    pub fn build(&self, primary: MaterialHint, _opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let n = self.risers();
        let r = self.height / n as f32;
        let hw = self.width / 2.0;
        for i in 0..n - 1 {
            let y0 = i as f32 * self.tread;
            g.add(
                primary,
                &cuboid(
                    Vec3::new(-hw, y0, 0.0),
                    Vec3::new(hw, y0 + self.tread, (i + 1) as f32 * r),
                ),
            );
        }
        g.connector("bottom", Vec3::ZERO, Vec3::NEG_Y);
        g.connector("top", Vec3::new(0.0, self.depth(), self.height), Vec3::Y);
        g
    }
}

fn default_rail_height() -> f32 {
    1.0
}
fn default_post_spacing() -> f32 {
    1.0
}
fn default_rail_tube() -> f32 {
    0.04
}

/// A railing along +X from `x = 0` to `length`, standing on `z = 0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailingSpec {
    pub length: f32,
    #[serde(default = "default_rail_height")]
    pub height: f32,
    #[serde(default = "default_post_spacing")]
    pub post_spacing: f32,
    /// Tube diameter.
    #[serde(default = "default_rail_tube")]
    pub tube: f32,
}

impl RailingSpec {
    /// Generates the railing geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let r = self.tube / 2.0;
        let (l, h) = (self.length, self.height);
        let posts = ((l / self.post_spacing.max(0.2)).ceil() as u32).max(1);
        for i in 0..=posts {
            let x = r + (l - 2.0 * r) * i as f32 / posts as f32;
            g.add(
                primary,
                &cylinder(
                    Vec3::new(x, 0.0, 0.0),
                    Vec3::new(x, 0.0, h - r),
                    r,
                    opts.segments,
                ),
            );
        }
        for z in [h - r, h * 0.5] {
            g.add(
                primary,
                &cylinder(
                    Vec3::new(0.0, 0.0, z),
                    Vec3::new(l, 0.0, z),
                    r,
                    opts.segments,
                ),
            );
        }
        // Small kick plate.
        g.add(
            primary,
            &cuboid(Vec3::new(0.0, -0.005, 0.0), Vec3::new(l, 0.005, 0.1)),
        );
        g.connector("start", Vec3::ZERO, Vec3::NEG_X);
        g.connector("end", Vec3::new(l, 0.0, 0.0), Vec3::X);
        g.connector("bottom", Vec3::new(l / 2.0, 0.0, 0.0), Vec3::NEG_Z);
        g
    }
}

/// A closed rolling riser (e.g. drum riser).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RiserSpec {
    pub width: f32,
    pub depth: f32,
    /// Top surface height (m).
    pub height: f32,
    /// Adds four casters.
    #[serde(default)]
    pub wheels: bool,
}

impl RiserSpec {
    /// Generates the riser geometry.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let (hw, hd, h) = (self.width / 2.0, self.depth / 2.0, self.height);
        let base = if self.wheels {
            0.08f32.min(h * 0.5)
        } else {
            0.0
        };
        g.add(
            MaterialHint::Fabric,
            &cuboid(
                Vec3::new(-hw, -hd, base),
                Vec3::new(hw, hd, h - TOP_THICKNESS),
            ),
        );
        g.add(
            primary,
            &cuboid(Vec3::new(-hw, -hd, h - TOP_THICKNESS), Vec3::new(hw, hd, h)),
        );
        if self.wheels {
            let wr = base / 2.0;
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let c = Vec3::new(sx * (hw - 0.1), sy * (hd - 0.1), wr);
                g.add(
                    MaterialHint::BlackPlastic,
                    &cylinder(c - Vec3::X * 0.02, c + Vec3::X * 0.02, wr, opts.small()),
                );
                g.add(
                    MaterialHint::BlackSteel,
                    &bar(c, c + Vec3::Z * (base - wr), 0.03),
                );
            }
        }
        g.connector("top", Vec3::new(0.0, 0.0, h), Vec3::Z);
        g.connector("bottom", Vec3::ZERO, Vec3::NEG_Z);
        g.connector("front", Vec3::new(0.0, -hd, h), Vec3::NEG_Y);
        g.connector("back", Vec3::new(0.0, hd, h), Vec3::Y);
        g.connector("left", Vec3::new(-hw, 0.0, h), Vec3::NEG_X);
        g.connector("right", Vec3::new(hw, 0.0, h), Vec3::X);
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_dimensions() {
        for legs in [4, 6] {
            let d = DeckSpec {
                width: 2.0,
                depth: 1.0,
                height: 0.6,
                frame_height: 0.1,
                legs,
                leg_size: 0.05,
            };
            let m = d
                .build(MaterialHint::StageDeck, &MeshOptions::default())
                .merged();
            m.validate().unwrap();
            let (lo, hi) = m.bounds();
            assert_eq!(lo, Vec3::new(-1.0, -0.5, 0.0));
            assert_eq!(hi, Vec3::new(1.0, 0.5, 0.6));
        }
    }

    #[test]
    fn stairs_adapt_to_height() {
        let s = StairsSpec {
            width: 1.0,
            height: 0.8,
            max_riser: 0.18,
            tread: 0.28,
        };
        assert_eq!(s.risers(), 5);
        let g = s.build(MaterialHint::StageDeck, &MeshOptions::default());
        let (lo, hi) = g.merged().bounds();
        assert!((hi.y - 4.0 * 0.28).abs() < 1e-5 && lo.y == 0.0);
        // Highest tread is one riser below the target.
        assert!((hi.z - 0.64).abs() < 1e-5);
        let top = g.connectors.iter().find(|c| c.name == "top").unwrap();
        assert!((top.position.z - 0.8).abs() < 1e-6);
    }
}
