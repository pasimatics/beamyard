//! Light beams: visible cones and spot lights.
//!
//! Every frame [`update_beams`] turns each fixture's [`FixtureLiveState`]
//! into a [`BeamParams`] component (world-space origin, direction, angle,
//! length, color, visible intensity) and applies it to the cone mesh and the
//! fixture's `SpotLight`.
//!
//! # Extension point for M4 (volumetrics / haze)
//! [`BeamParams`] is the renderer-independent description of a beam. A
//! future haze pass (ray-marched volumetric shader reading the spot
//! lights' shadow maps, or a custom `Material` on the cone using
//! [`RenderSettings::haze`] as density) should query `BeamParams` instead of
//! the fixture state. The current cones use an unlit additive
//! `StandardMaterial` with per-vertex alpha falloff; replacing
//! [`beam_material`] with a custom material is the intended upgrade path.

use crate::fixture::{FixtureLiveState, FixtureParts};
use crate::integration::FixtureState;
use crate::{RenderSet, RenderSettings};
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::f32::consts::TAU;

/// Beam cone and spot-light updates.
pub struct BeamPlugin;

impl Plugin for BeamPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, update_beams.in_set(RenderSet::ApplyFixtures));
    }
}

/// The visible cone of a fixture (child of the head, at the lens).
#[derive(Component, Clone, Debug)]
pub struct BeamCone {
    pub material: Handle<StandardMaterial>,
    /// Radius of the beam at the lens (m).
    pub lens_radius: f32,
}

/// Marks the fixture's spot light.
#[derive(Component)]
pub struct FixtureLight;

/// World-space beam description, updated every frame on each beam cone.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct BeamParams {
    pub origin: Vec3,
    pub direction: Vec3,
    /// Half of the beam angle, radians.
    pub half_angle: f32,
    /// Length until it hits the floor (or the max length), meters.
    pub length: f32,
    /// Linear RGB.
    pub color: Vec3,
    /// Effective intensity 0..=1 (dimmer × shutter/strobe).
    pub intensity: f32,
    /// Nominal lumens at full.
    pub lumens: f32,
}

/// Unit cone along −Y: apex region at the origin (radius 0 there is
/// replaced by scaling, see [`update_beams`]), radius 1 at `y = −1`.
/// Vertex colors carry an alpha falloff along the length.
///
/// The cone is a truncated cone: at `y = 0` its radius is `0`, but the
/// transform adds the lens radius through the X/Z scale offset of a second
/// ring set. To keep it simple we model it as a cone and accept the tiny
/// visual difference at the lens.
pub fn beam_cone_mesh(segments: u32, rings: u32) -> Mesh {
    let segments = segments.max(3);
    let rings = rings.max(1);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut colors = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        // Start slightly open so the lens end has some width.
        let radius = 0.04 + 0.96 * v;
        let alpha = (1.0 - v).powf(1.3) * 0.9 + 0.1 * (1.0 - v);
        for s in 0..=segments {
            let u = s as f32 / segments as f32;
            let (sin, cos) = (u * TAU).sin_cos();
            positions.push([cos * radius, -v, sin * radius]);
            normals.push(Vec3::new(cos, 0.5, sin).normalize().to_array());
            colors.push([1.0, 1.0, 1.0, alpha]);
            uvs.push([u, v]);
        }
    }
    let stride = segments + 1;
    for r in 0..rings {
        for s in 0..segments {
            let a = r * stride + s;
            let b = a + stride;
            indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// Material for a beam cone: unlit, additive, double sided.
pub fn beam_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::BLACK,
        unlit: true,
        alpha_mode: AlphaMode::Add,
        double_sided: true,
        cull_mode: None,
        fog_enabled: false,
        ..default()
    }
}

/// Distance along `dir` from `origin` to the floor plane `y = 0`, or
/// `max` when the beam does not hit the floor first.
pub fn beam_length_to_floor(origin: Vec3, dir: Vec3, max: f32) -> f32 {
    if dir.y < -1e-4 && origin.y > 0.0 {
        (origin.y / -dir.y).min(max)
    } else {
        max
    }
}

/// Bevy spot lights spread their power like a point light; scale lumens so
/// that a narrow beam is as bright on the floor as a real one.
pub fn spot_power_compensation(half_angle: f32) -> f32 {
    let solid = 1.0 - half_angle.cos();
    (2.0 / solid.max(1e-3)).min(400.0)
}

/// Intensity and color of the beam at `path` (per cell for multi-instance
/// fixtures, else the fixture's master values).
pub fn beam_output(state: &FixtureState, path: &str) -> (f32, Vec3) {
    if let Some(cell) = state
        .cells
        .iter()
        .find(|c| c.beams.iter().any(|b| b == path))
    {
        return (cell.intensity, Vec3::from_array(cell.color));
    }
    (state.intensity, Vec3::from_array(state.color))
}

/// Fixture state → beam params → cone transform/material + spot light.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn update_beams(
    time: Res<Time>,
    settings: Res<RenderSettings>,
    fixtures: Query<(&FixtureLiveState, &FixtureParts, &crate::fixture::Fixture)>,
    mut cones: Query<
        (
            &BeamCone,
            &GlobalTransform,
            &mut Transform,
            &mut Visibility,
            &mut BeamParams,
        ),
        Without<FixtureLight>,
    >,
    mut lights: Query<(&mut SpotLight, &mut Visibility), (With<FixtureLight>, Without<BeamCone>)>,
    lens_mats: Query<&MeshMaterial3d<StandardMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let t = time.elapsed_secs();
    let mut shadow_casters = 0usize;
    for (state, parts, fixture) in &fixtures {
        let s = &state.0;
        let shutter_open = s.strobe_visible(t);
        let half_angle = (s.zoom_deg.clamp(0.5, 170.0) * 0.5).to_radians();
        let lumens = fixture.profile.lumens / parts.beams.len().max(1) as f32;
        for part in &parts.beams {
            let (level, color) = beam_output(s, &part.path);
            let visible = if shutter_open {
                level.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let color = color.max(Vec3::ZERO);

            // Cone.
            if let Ok((cone, gt, mut tf, mut vis, mut params)) = cones.get_mut(part.cone) {
                let origin = gt.translation();
                let dir = (gt.rotation() * Vec3::NEG_Y).normalize_or(Vec3::NEG_Y);
                let length = beam_length_to_floor(origin, dir, settings.max_beam_length).max(0.05);
                let new = BeamParams {
                    origin,
                    direction: dir,
                    half_angle,
                    length,
                    color,
                    intensity: visible,
                    lumens,
                };
                if *params != new {
                    *params = new;
                }
                let show = settings.beams && visible > 0.001;
                let want = if show {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
                if *vis != want {
                    *vis = want;
                }
                if show {
                    let radius = cone.lens_radius + half_angle.tan() * length;
                    // The cone mesh starts at 4 % radius; scale so the lens end
                    // matches the lens radius roughly.
                    tf.scale = Vec3::new(radius, length, radius);
                    // Haze makes beams pop; without haze they stay faint.
                    let haze_gain = 0.12 + 0.88 * settings.haze.clamp(0.0, 1.0);
                    // Narrow beams concentrate the light; keep wide washes softer.
                    let narrow = (12f32.to_radians() / half_angle.max(0.02)).clamp(0.3, 2.0);
                    let k = visible * haze_gain * narrow * settings.beam_opacity * 0.6;
                    if let Some(mut m) = materials.get_mut(&cone.material) {
                        m.base_color =
                            Color::linear_rgba(color.x * k, color.y * k, color.z * k, 1.0);
                    }
                }
            }

            // Lens glow.
            if let Ok(lens) = lens_mats.get(part.lens)
                && let Some(mut m) = materials.get_mut(&lens.0)
            {
                let k = visible * 40.0;
                let e = LinearRgba::rgb(color.x * k, color.y * k, color.z * k);
                if m.emissive != e {
                    m.emissive = e;
                }
            }

            // Spot light.
            if let Ok((mut light, mut vis)) = lights.get_mut(part.light) {
                let on = settings.spot_lights && visible > 0.001;
                let want = if on {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
                if *vis != want {
                    *vis = want;
                }
                if on {
                    let shadows = shadow_casters < settings.max_shadow_casters;
                    if shadows {
                        shadow_casters += 1;
                    }
                    let outer = half_angle.min(1.5);
                    light.color = Color::linear_rgb(color.x, color.y, color.z);
                    light.intensity = lumens * visible * spot_power_compensation(outer);
                    light.outer_angle = outer;
                    light.inner_angle = outer * 0.75;
                    light.range = settings.max_beam_length + 10.0;
                    if light.shadow_maps_enabled != shadows {
                        light.shadow_maps_enabled = shadows;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_intersection() {
        let l = beam_length_to_floor(Vec3::new(0.0, 6.0, 0.0), Vec3::NEG_Y, 30.0);
        assert!((l - 6.0).abs() < 1e-5);
        let d = Vec3::new(1.0, -1.0, 0.0).normalize();
        let l = beam_length_to_floor(Vec3::new(0.0, 6.0, 0.0), d, 30.0);
        assert!((l - 6.0 * 2f32.sqrt()).abs() < 1e-4);
        // Pointing up: max length.
        assert_eq!(
            beam_length_to_floor(Vec3::new(0.0, 6.0, 0.0), Vec3::Y, 30.0),
            30.0
        );
    }

    #[test]
    fn cone_mesh_is_consistent() {
        let m = beam_cone_mesh(8, 4);
        assert_eq!(m.count_vertices(), 9 * 5);
        assert_eq!(m.indices().unwrap().len(), 8 * 4 * 6);
    }

    #[test]
    fn compensation_grows_for_narrow_beams() {
        assert!(spot_power_compensation(0.1) > spot_power_compensation(0.5));
        assert!(spot_power_compensation(std::f32::consts::FRAC_PI_2) >= 2.0 - 1e-3);
    }
}
