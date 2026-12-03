//! Light beams: volumetric cones, gobo projection and spot lights.
//!
//! Every frame [`update_beams`] turns each fixture's [`FixtureLiveState`]
//! into a [`BeamParams`] component (world-space origin, direction, angle,
//! length, color, visible intensity) and from there drives
//!
//! - the beam cone ([`BeamMaterial`], `shaders/beam.wesl`): ray-marched
//!   in-scattering in haze ([`RenderSettings::haze`]) with soft edges
//!   (iris/frost/focus), gobo mask (rotation, spin, shake, focus/frost
//!   blur), prism facets and color split; one analytic sample per pixel in
//!   [`BeamQuality::Simple`], without haze and beyond
//!   [`RenderSettings::beam_lod_distance`];
//! - the gobo projection on the surface the beam lands on
//!   ([`BeamSpotMaterial`], see [`crate::projection`]) while a gobo, prism
//!   or color split is in;
//! - the fixture's `SpotLight` (color, intensity, cone angles, shadows);
//! - the lens glow.
//!
//! Beams end on the first receiver along their axis: the floor or a stage
//! element ([`crate::projection::BeamReceivers`]); the cone is clipped by
//! that surface's plane in the shader.

use crate::beam_material::{BeamMaterial, BeamSpotMaterial, BeamUniform};
use crate::camera::MainCamera;
use crate::fixture::{Fixture, FixtureLiveState, FixtureMeshes, FixtureParts};
use crate::gobo::{GoboImages, gobo_blur_lod};
use crate::integration::FixtureState;
use crate::projection::{BeamReceivers, cone_edge_dirs, footprint, quad_transform};
use crate::{BeamQuality, RenderSet, RenderSettings};
use bevy::prelude::*;

/// Beam cone, projection and spot-light updates.
pub struct BeamPlugin;

impl Plugin for BeamPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            crate::beam_material::BeamMaterialPlugin,
            crate::look_override::LookOverridePlugin,
        ))
        .init_resource::<GoboImages>()
        .init_resource::<BeamReceivers>()
        .add_systems(
            Update,
            (
                crate::projection::collect_receivers,
                init_beam_visuals,
                update_beams,
                cleanup_projections,
            )
                .chain()
                .in_set(RenderSet::ApplyFixtures),
        );
    }
}

/// The visible cone of a fixture (child of the head, at the lens).
#[derive(Component, Clone, Debug)]
pub struct BeamCone {
    /// Radius of the beam at the lens (m).
    pub lens_radius: f32,
}

/// GPU resources of a beam, added by [`init_beam_visuals`].
#[derive(Component, Clone, Debug)]
pub struct BeamVisuals {
    pub material: Handle<BeamMaterial>,
    /// Gobo projection quad entity (top level, world space).
    pub projection: Entity,
    pub projection_material: Handle<BeamSpotMaterial>,
}

/// Marks a gobo projection quad and links it to its beam cone.
#[derive(Component, Clone, Copy, Debug)]
pub struct BeamProjection {
    pub cone: Entity,
}

/// Marks the fixture's spot light.
#[derive(Component)]
pub struct FixtureLight;

/// World-space beam description, updated every frame on each beam cone.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct BeamParams {
    pub origin: Vec3,
    pub direction: Vec3,
    /// Half of the beam angle (one facet, after iris/frost), radians.
    pub half_angle: f32,
    /// Length of the drawn beam (until the surface it lands on), meters.
    pub length: f32,
    /// Linear RGB.
    pub color: Vec3,
    /// Effective intensity 0..=1 (dimmer × shutter/strobe).
    pub intensity: f32,
    /// Nominal lumens at full.
    pub lumens: f32,
}

/// Shape of a beam derived from the fixture state (angles as tangents).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamShape {
    /// tan(half angle) of one facet (zoom × iris × frost).
    pub tan_half: f32,
    /// tan(half angle) of the cone enclosing all facets.
    pub tan_bound: f32,
    /// Edge softness 0..1 (frost, defocus).
    pub softness: f32,
    /// Prism facets (0 = no prism).
    pub prism_facets: u8,
    /// tan(deviation) of the prism facets.
    pub prism_tan: f32,
    /// Prism rotation, radians.
    pub prism_rotation: f32,
    /// Gobo rotation incl. spin and shake, radians.
    pub gobo_rotation: f32,
    /// Gobo blur mip level.
    pub gobo_blur: f32,
}

fn wrap_deg(deg: f32) -> f32 {
    deg.rem_euclid(360.0).to_radians()
}

/// Beam shape for a fixture state at time `t` (seconds).
pub fn beam_shape(s: &FixtureState, t: f32) -> BeamShape {
    let zoom_half = (s.zoom_deg.clamp(0.5, 170.0) * 0.5).to_radians().min(1.5);
    let frost = s.frost.clamp(0.0, 1.0);
    let iris = s.iris.clamp(0.0, 1.0);
    let tan_half = zoom_half.tan() * (0.12 + 0.88 * iris) * (1.0 + 0.3 * frost);
    let defocus = ((s.focus - 0.5).abs() * 2.0).clamp(0.0, 1.0);
    let softness = (0.1 + 0.6 * frost + 0.12 * defocus).min(0.9);
    let prism_facets = s.prism.filter(|&n| n > 1).unwrap_or(0);
    let prism_tan = if prism_facets > 0 {
        (tan_half * 1.25).max(0.1)
    } else {
        0.0
    };
    let shake = if s.gobo_shake_hz > 0.0 {
        10.0 * (std::f32::consts::TAU * (s.gobo_shake_hz * t).fract()).sin()
    } else {
        0.0
    };
    BeamShape {
        tan_half,
        tan_bound: tan_half + prism_tan,
        softness,
        prism_facets,
        prism_tan,
        prism_rotation: wrap_deg(s.prism_rotation_deg + (s.prism_spin_dps * t).rem_euclid(360.0)),
        gobo_rotation: wrap_deg(
            s.gobo_rotation_deg + (s.gobo_spin_dps * t).rem_euclid(360.0) + shake,
        ),
        gobo_blur: gobo_blur_lod(s.focus, frost),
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

/// Number of ray-march steps for a beam (0 = single analytic sample).
pub fn march_steps(settings: &RenderSettings, distance: f32) -> u32 {
    if settings.beam_quality == BeamQuality::Simple || settings.haze <= 0.005 {
        return 0;
    }
    let steps = settings.beam_steps.clamp(1, 64);
    if distance > settings.beam_lod_distance {
        (steps / 4).max(3)
    } else {
        steps
    }
}

/// Adds the beam material and the gobo projection quad to new beam cones.
pub fn init_beam_visuals(
    mut commands: Commands,
    cones: Query<Entity, (With<BeamCone>, Without<BeamVisuals>)>,
    shared: Res<FixtureMeshes>,
    mut beam_materials: ResMut<Assets<BeamMaterial>>,
    mut spot_materials: ResMut<Assets<BeamSpotMaterial>>,
) {
    for cone in &cones {
        let material = beam_materials.add(BeamMaterial::default());
        let projection_material = spot_materials.add(BeamSpotMaterial::default());
        let projection = commands
            .spawn((
                Name::new("Gobo projection"),
                BeamProjection { cone },
                Mesh3d(shared.beam_quad.clone()),
                MeshMaterial3d(projection_material.clone()),
                Transform::default(),
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ))
            .id();
        commands.entity(cone).insert((
            Mesh3d(shared.beam_cone.clone()),
            MeshMaterial3d(material.clone()),
            BeamVisuals {
                material,
                projection,
                projection_material,
            },
        ));
    }
}

/// Despawns projection quads whose beam is gone.
pub fn cleanup_projections(
    mut commands: Commands,
    projections: Query<(Entity, &BeamProjection)>,
    cones: Query<(), With<BeamCone>>,
) {
    for (e, p) in &projections {
        if cones.get(p.cone).is_err() {
            commands.entity(e).despawn();
        }
    }
}

fn set_if_changed<T: PartialEq>(dst: &mut Mut<T>, new: T) {
    if **dst != new {
        **dst = new;
    }
}

/// Fixture state → beam params → cone/projection materials + spot light.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn update_beams(
    time: Res<Time>,
    settings: Res<RenderSettings>,
    fixtures: Query<(&FixtureLiveState, &FixtureParts, &Fixture)>,
    mut cones: Query<
        (
            &BeamCone,
            Option<&BeamVisuals>,
            &GlobalTransform,
            &mut Transform,
            &mut Visibility,
            &mut BeamParams,
        ),
        (Without<FixtureLight>, Without<BeamProjection>),
    >,
    mut projections: Query<
        (&mut Transform, &mut Visibility),
        (
            With<BeamProjection>,
            Without<BeamCone>,
            Without<FixtureLight>,
        ),
    >,
    mut lights: Query<
        (&mut SpotLight, &mut Visibility),
        (
            With<FixtureLight>,
            Without<BeamCone>,
            Without<BeamProjection>,
        ),
    >,
    lens_mats: Query<&MeshMaterial3d<StandardMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    (mut beam_materials, mut spot_materials): (
        ResMut<Assets<BeamMaterial>>,
        ResMut<Assets<BeamSpotMaterial>>,
    ),
    (mut gobos, mut images): (ResMut<GoboImages>, ResMut<Assets<Image>>),
    receivers: Res<BeamReceivers>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
) {
    let t = time.elapsed_secs();
    let cam_pos = camera.iter().next().map(|g| g.translation());
    let haze = settings.haze.clamp(0.0, 1.0);
    let mut shadow_casters = 0usize;
    for (state, parts, fixture) in &fixtures {
        let s = &state.0;
        let shutter_open = s.strobe_visible(t);
        let shape = beam_shape(s, t);
        let lumens = fixture.profile.lumens / parts.beams.len().max(1) as f32;
        let gobo_media = s.gobo.as_ref().and_then(|g| g.media_file.as_deref());
        let gobo_image = gobo_media.and_then(|m| gobos.get(&fixture.profile, m, &mut images));
        let has_split = s.color_split.is_some() && parts.beams.len() == 1;
        let shaped = gobo_image.is_some() || shape.prism_facets > 0 || has_split;
        for part in &parts.beams {
            let (level, color) = beam_output(s, &part.path);
            let visible = if shutter_open {
                level.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let color = color.max(Vec3::ZERO);
            let mut spot_angles = None;

            if let Ok((cone, visuals, gt, mut tf, mut vis, mut params)) = cones.get_mut(part.cone) {
                let origin = gt.translation();
                let rot = gt.rotation();
                let dir = (rot * Vec3::NEG_Y).normalize_or(Vec3::NEG_Y);
                let right = (rot * Vec3::X).normalize_or(Vec3::X);
                let up = right.cross(dir).normalize_or(Vec3::Z);
                let max_len = settings.max_beam_length.max(0.1);
                let hit = receivers.raycast(origin, dir, max_len);
                let (length, plane, quad) = match &hit {
                    Some(h) => {
                        let edges = cone_edge_dirs(dir, right, up, shape.tan_bound, 12);
                        let (len, quad) = footprint(h, origin, dir, &edges, max_len);
                        (len, h.plane(), quad.map(|q| (q, h.normal)))
                    }
                    None => (max_len, Vec4::new(0.0, 1.0, 0.0, 0.0), None),
                };
                set_if_changed(
                    &mut params,
                    BeamParams {
                        origin,
                        direction: dir,
                        half_angle: shape.tan_half.atan(),
                        length,
                        color,
                        intensity: visible,
                        lumens,
                    },
                );
                let show = settings.beams && visible > 0.001 && visuals.is_some();
                set_if_changed(
                    &mut vis,
                    if show {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    },
                );
                let projection_on = settings.gobo_projection
                    && settings.spot_lights
                    && visible > 0.001
                    && shaped
                    && quad.is_some();
                let (cos_outer, cos_inner, projection_gain) = if projection_on {
                    // The spot light lights the bounding cone evenly; the
                    // projection shapes it (flux kept: area ratio).
                    let outer = (shape.tan_bound * 1.04).atan().min(1.5);
                    let gain = (shape.tan_bound / shape.tan_half).powi(2).min(8.0);
                    (outer.cos(), (outer * 0.96).cos(), gain)
                } else {
                    let outer = (shape.tan_bound * (1.0 + shape.softness * 0.3))
                        .atan()
                        .min(1.5);
                    let inner = (shape.tan_bound * (1.0 - shape.softness)).atan();
                    (outer.cos(), inner.min(outer * 0.98).cos(), 1.0)
                };
                spot_angles = Some((cos_outer.acos(), cos_inner.acos()));

                if let Some(v) = visuals
                    && (show || projection_on)
                {
                    let radius = cone.lens_radius + shape.tan_bound * length;
                    tf.scale = Vec3::new(radius, length, radius);
                    let mid = origin + dir * (length * 0.5);
                    let distance = cam_pos.map_or(0.0, |c| c.distance(mid));
                    let steps = march_steps(&settings, distance);
                    let volumetric = steps > 0;
                    let haze_gain = if volumetric {
                        0.04 + 1.3 * haze
                    } else {
                        0.05 + 0.9 * haze
                    };
                    let gain = visible * settings.beam_opacity * haze_gain;
                    let (ca, cb) = match (&s.color_split, has_split) {
                        (Some(sp), true) => (
                            Vec3::from_array(sp.from),
                            Vec3::from_array(sp.to).extend(sp.position.clamp(0.0, 1.0)),
                        ),
                        _ => (color, Vec4::new(0.0, 0.0, 0.0, -1.0)),
                    };
                    let uniform = BeamUniform {
                        color_a: ca.extend(gain),
                        color_b: cb,
                        color_mix: color.extend(haze),
                        origin: origin.extend(cone.lens_radius),
                        axis: dir.extend(length),
                        right: right.extend(shape.tan_half),
                        up: up.extend(shape.tan_bound),
                        shape: Vec4::new(
                            shape.softness,
                            0.3,
                            shape.prism_facets as f32,
                            shape.prism_tan,
                        ),
                        gobo: Vec4::new(
                            shape.gobo_rotation,
                            if gobo_image.is_some() { 1.0 } else { 0.0 },
                            shape.gobo_blur,
                            shape.prism_rotation,
                        ),
                        plane,
                        misc: Vec4::new(
                            steps as f32,
                            t.rem_euclid(3600.0),
                            if volumetric { 0.55 - 0.25 * haze } else { 0.0 },
                            0.35,
                        ),
                        spot: Vec4::new(cos_outer, cos_inner, projection_gain, 0.0),
                    };
                    if show
                        && let Some(m) = beam_materials.get(&v.material)
                        && (m.params != uniform || m.gobo != gobo_image)
                        && let Some(mut m) = beam_materials.get_mut(&v.material)
                    {
                        m.params = uniform;
                        m.gobo = gobo_image.clone();
                    }
                    if projection_on
                        && let Some(m) = spot_materials.get(&v.projection_material)
                        && (m.params != uniform || m.gobo != gobo_image)
                        && let Some(mut m) = spot_materials.get_mut(&v.projection_material)
                    {
                        m.params = uniform;
                        m.gobo = gobo_image.clone();
                    }
                }
                if let Some(v) = visuals
                    && let Ok((mut ptf, mut pvis)) = projections.get_mut(v.projection)
                {
                    if projection_on && let Some(((c, hu, hv), n)) = quad {
                        set_if_changed(&mut ptf, quad_transform(c, hu, hv, n));
                    }
                    set_if_changed(
                        &mut pvis,
                        if projection_on {
                            Visibility::Visible
                        } else {
                            Visibility::Hidden
                        },
                    );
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
                set_if_changed(
                    &mut vis,
                    if on {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    },
                );
                if on {
                    let shadows = shadow_casters < settings.max_shadow_casters;
                    if shadows {
                        shadow_casters += 1;
                    }
                    let (outer, inner) = spot_angles.unwrap_or_else(|| {
                        let o = shape.tan_bound.atan().min(1.5);
                        (o, o * 0.75)
                    });
                    light.color = Color::linear_rgb(color.x, color.y, color.z);
                    light.intensity = lumens * visible * spot_power_compensation(outer);
                    light.outer_angle = outer;
                    light.inner_angle = inner.min(outer);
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
        assert_eq!(
            beam_length_to_floor(Vec3::new(0.0, 6.0, 0.0), Vec3::Y, 30.0),
            30.0
        );
    }

    #[test]
    fn compensation_grows_for_narrow_beams() {
        assert!(spot_power_compensation(0.1) > spot_power_compensation(0.5));
        assert!(spot_power_compensation(std::f32::consts::FRAC_PI_2) >= 2.0 - 1e-3);
    }

    #[test]
    fn zoom_iris_frost_shape_the_beam() {
        let mut s = FixtureState::dark();
        s.zoom_deg = 20.0;
        let open = beam_shape(&s, 0.0);
        assert!((open.tan_half - 10f32.to_radians().tan()).abs() < 1e-5);
        assert_eq!(open.tan_bound, open.tan_half);
        s.iris = 0.0;
        assert!(beam_shape(&s, 0.0).tan_half < open.tan_half * 0.2);
        s.iris = 1.0;
        s.frost = 1.0;
        let frosted = beam_shape(&s, 0.0);
        assert!(frosted.tan_half > open.tan_half);
        assert!(frosted.softness > open.softness + 0.4);
        assert!(frosted.gobo_blur > open.gobo_blur);
    }

    #[test]
    fn prism_widens_bound_and_spins() {
        let mut s = FixtureState::dark();
        s.prism = Some(3);
        s.prism_spin_dps = 90.0;
        let a = beam_shape(&s, 0.0);
        let b = beam_shape(&s, 1.0);
        assert_eq!(a.prism_facets, 3);
        assert!(a.tan_bound > a.tan_half + 0.09);
        assert!((b.prism_rotation - a.prism_rotation - 90f32.to_radians()).abs() < 1e-4);
        s.prism = Some(1);
        assert_eq!(beam_shape(&s, 0.0).prism_facets, 0);
    }

    #[test]
    fn gobo_spin_and_shake() {
        let mut s = FixtureState::dark();
        s.gobo_rotation_deg = 45.0;
        s.gobo_spin_dps = 30.0;
        let r = beam_shape(&s, 2.0).gobo_rotation;
        assert!((r - 105f32.to_radians()).abs() < 1e-4);
        s.gobo_spin_dps = 0.0;
        s.gobo_shake_hz = 2.0;
        let a = beam_shape(&s, 0.125).gobo_rotation;
        assert!((a - 55f32.to_radians()).abs() < 1e-3, "{a}");
    }

    #[test]
    fn lod_and_quality_pick_steps() {
        let mut st = RenderSettings {
            haze: 0.5,
            ..Default::default()
        };
        assert_eq!(march_steps(&st, 5.0), st.beam_steps);
        assert!(march_steps(&st, st.beam_lod_distance + 1.0) < st.beam_steps);
        st.beam_quality = BeamQuality::Simple;
        assert_eq!(march_steps(&st, 5.0), 0);
        st.beam_quality = BeamQuality::Volumetric;
        st.haze = 0.0;
        assert_eq!(march_steps(&st, 5.0), 0);
    }
}
