//! Video: LED walls and projection screens.
//!
//! Both face the audience at −Y: the image plane is `y = 0`, the structure is
//! behind it (+Y). X spans the width centered on the origin, Z goes up from
//! the floor / bottom edge. Image UVs span the whole surface with `u` from
//! left to right and `v = 0` at the **top** (image convention).

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{
    catalog::MaterialHint,
    geometry::{Geometry, MeshOptions},
    primitives::{bar, box_centered, cuboid, quad_uv},
};

fn default_tile_size() -> f32 {
    0.5
}
fn default_tile_depth() -> f32 {
    0.08
}
fn default_true() -> bool {
    true
}

/// Height of the flying bar on top of an LED wall.
pub const FLYING_BAR_HEIGHT: f32 = 0.05;

/// An LED wall made of square tiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedWallSpec {
    pub cols: u32,
    pub rows: u32,
    /// Tile edge length (m).
    #[serde(default = "default_tile_size")]
    pub tile_size: f32,
    /// Tile cabinet depth (m).
    #[serde(default = "default_tile_depth")]
    pub depth: f32,
    /// Adds a flying bar on top.
    #[serde(default = "default_true")]
    pub flying_bar: bool,
    /// Optional pixel pitch (informational, for the renderer's pixel grid).
    #[serde(default)]
    pub pixel_pitch_mm: Option<f32>,
}

impl LedWallSpec {
    /// Wall width (m).
    pub fn width(&self) -> f32 {
        self.cols.max(1) as f32 * self.tile_size
    }

    /// Wall height (m), without flying bar.
    pub fn height(&self) -> f32 {
        self.rows.max(1) as f32 * self.tile_size
    }

    /// Resolution in pixels if a pixel pitch is set.
    pub fn resolution(&self) -> Option<(u32, u32)> {
        let p = self.pixel_pitch_mm? / 1000.0;
        (p > 0.0).then(|| {
            (
                (self.width() / p).round() as u32,
                (self.height() / p).round() as u32,
            )
        })
    }

    /// Generates the wall: `LedPanel` front quads plus a black cabinet body.
    pub fn build(&self, _primary: MaterialHint, _opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let (cols, rows) = (self.cols.max(1), self.rows.max(1));
        let (w, h, s) = (self.width(), self.height(), self.tile_size);
        let x0 = -w / 2.0;
        let uv = |x: f32, z: f32| [(x - x0) / w, 1.0 - z / h];
        let gap = 0.002;
        for c in 0..cols {
            for r in 0..rows {
                let (xa, xb) = (x0 + c as f32 * s, x0 + (c + 1) as f32 * s);
                let (za, zb) = (r as f32 * s, (r + 1) as f32 * s);
                g.add(
                    MaterialHint::LedPanel,
                    &quad_uv(
                        [
                            Vec3::new(xa, 0.0, za),
                            Vec3::new(xb, 0.0, za),
                            Vec3::new(xb, 0.0, zb),
                            Vec3::new(xa, 0.0, zb),
                        ],
                        [uv(xa, za), uv(xb, za), uv(xb, zb), uv(xa, zb)],
                    ),
                );
                g.add(
                    MaterialHint::BlackSteel,
                    &cuboid(
                        Vec3::new(xa + gap, gap, za + gap),
                        Vec3::new(xb - gap, self.depth, zb - gap),
                    ),
                );
            }
        }
        let mut top = h;
        if self.flying_bar {
            g.add(
                MaterialHint::BlackSteel,
                &cuboid(
                    Vec3::new(x0, gap, h),
                    Vec3::new(-x0, self.depth, h + FLYING_BAR_HEIGHT),
                ),
            );
            top += FLYING_BAR_HEIGHT;
        }
        let mid = self.depth / 2.0;
        g.connector("top", Vec3::new(0.0, mid, top), Vec3::Z);
        g.connector("bottom", Vec3::new(0.0, mid, 0.0), Vec3::NEG_Z);
        g.connector("left", Vec3::new(x0, mid, h / 2.0), Vec3::NEG_X);
        g.connector("right", Vec3::new(-x0, mid, h / 2.0), Vec3::X);
        g
    }
}

fn default_screen_frame() -> f32 {
    0.08
}

/// A framed projection screen. The image area is `width × height`; the frame
/// surrounds it. With `elevation > 0` the frame stands on two legs and its
/// bottom edge is at `z = elevation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenSpec {
    pub width: f32,
    pub height: f32,
    #[serde(default = "default_screen_frame")]
    pub frame: f32,
    #[serde(default)]
    pub elevation: f32,
}

impl ScreenSpec {
    /// Generates the screen: a double-sided `ProjectionSurface` plus frame.
    pub fn build(&self, primary: MaterialHint, _opts: &MeshOptions) -> Geometry {
        let mut g = Geometry::default();
        let (hw, f, e) = (self.width / 2.0, self.frame, self.elevation.max(0.0));
        let (za, zb) = (e + f, e + f + self.height);
        let surf = MaterialHint::ProjectionSurface;
        // Front (−Y) and back (+Y, mirrored UVs as seen from behind).
        g.add(
            surf,
            &quad_uv(
                [
                    Vec3::new(-hw, 0.0, za),
                    Vec3::new(hw, 0.0, za),
                    Vec3::new(hw, 0.0, zb),
                    Vec3::new(-hw, 0.0, zb),
                ],
                [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            ),
        );
        g.add(
            surf,
            &quad_uv(
                [
                    Vec3::new(hw, 0.001, za),
                    Vec3::new(-hw, 0.001, za),
                    Vec3::new(-hw, 0.001, zb),
                    Vec3::new(hw, 0.001, zb),
                ],
                [[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]],
            ),
        );
        let (y0, y1) = (-0.01, 0.04);
        let ow = hw + f;
        g.add(
            primary,
            &cuboid(Vec3::new(-ow, y0, e), Vec3::new(ow, y1, za)),
        );
        g.add(
            primary,
            &cuboid(Vec3::new(-ow, y0, zb), Vec3::new(ow, y1, zb + f)),
        );
        g.add(
            primary,
            &cuboid(Vec3::new(-ow, y0, za), Vec3::new(-hw, y1, zb)),
        );
        g.add(
            primary,
            &cuboid(Vec3::new(hw, y0, za), Vec3::new(ow, y1, zb)),
        );
        if e > 0.0 {
            for sx in [-1.0, 1.0] {
                let x = sx * (hw + f / 2.0);
                g.add(
                    primary,
                    &bar(Vec3::new(x, 0.015, 0.0), Vec3::new(x, 0.015, e), 0.04),
                );
                g.add(
                    primary,
                    &box_centered(Vec3::new(x, 0.015, 0.01), Vec3::new(0.06, 0.6, 0.02)),
                );
            }
        }
        g.connector("top", Vec3::new(0.0, 0.015, zb + f), Vec3::Z);
        g.connector("bottom", Vec3::new(0.0, 0.015, 0.0), Vec3::NEG_Z);
        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn led_wall_size_and_uvs() {
        let s = LedWallSpec {
            cols: 8,
            rows: 4,
            tile_size: 0.5,
            depth: 0.08,
            flying_bar: false,
            pixel_pitch_mm: Some(3.9),
        };
        let g = s.build(MaterialHint::LedPanel, &MeshOptions::default());
        let m = g.merged();
        m.validate().unwrap();
        let (lo, hi) = m.bounds();
        assert_eq!(lo, Vec3::new(-2.0, 0.0, 0.0));
        assert_eq!(hi, Vec3::new(2.0, 0.08, 2.0));
        let led = g
            .parts
            .iter()
            .find(|p| p.material == MaterialHint::LedPanel)
            .unwrap();
        assert_eq!(led.mesh.triangle_count(), 64);
        let (umin, umax) = led
            .mesh
            .uvs
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), uv| {
                (a.min(uv[0]), b.max(uv[0]))
            });
        assert_eq!((umin, umax), (0.0, 1.0));
        assert!(led.mesh.normals.iter().all(|n| *n == [0.0, -1.0, 0.0]));
        assert_eq!(s.resolution(), Some((1026, 513)));
    }

    #[test]
    fn screen_bounds() {
        let s = ScreenSpec {
            width: 4.0,
            height: 2.25,
            frame: 0.08,
            elevation: 1.0,
        };
        let m = s
            .build(MaterialHint::BlackSteel, &MeshOptions::default())
            .merged();
        m.validate().unwrap();
        let (lo, hi) = m.bounds();
        assert!((hi.z - (1.0 + 2.25 + 0.16)).abs() < 1e-5);
        assert!((hi.x - 2.08).abs() < 1e-5 && lo.z == 0.0);
    }
}
