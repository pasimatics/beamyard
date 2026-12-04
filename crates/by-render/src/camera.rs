//! MA-style orbit camera.
//!
//! - left drag: orbit around the focus point
//! - right or middle drag: pan
//! - wheel: zoom (dolly towards the focus)
//! - `F`: frame the selection (or the whole scene if nothing is selected)
//! - `V`: first-person walk mode ([`crate::walk`])
//!
//! Left-drag orbiting is suppressed while the transform gizmo or a
//! placement owns the mouse ([`crate::gizmo::GizmoInteraction`]).

use crate::gizmo::GizmoInteraction;
use crate::{HiddenObjects, ObjectBounds, SceneObjectRef, Selection, ViewportInput};
use bevy::camera::Hdr;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;

/// Spawns and drives the main 3D camera.
pub struct OrbitCameraPlugin;

impl Plugin for OrbitCameraPlugin {
    fn build(&self, app: &mut App) {
        use crate::walk;
        app.init_resource::<FrameRequest>()
            .init_resource::<walk::WalkCamera>()
            .init_resource::<walk::WalkSurfaces>()
            .add_systems(Startup, spawn_camera)
            .add_systems(
                Update,
                (
                    walk::walk_hotkeys,
                    walk::collect_walk_surfaces,
                    walk::sync_walk_mode,
                    walk::walk_input,
                    walk::apply_walk,
                )
                    .chain()
                    .in_set(WalkSystems)
                    .after(crate::gizmo::GizmoSystems),
            )
            .add_systems(
                Update,
                (orbit_input, frame_selection, apply_orbit)
                    .chain()
                    .after(WalkSystems)
                    .run_if(walk::orbit_mode),
            );
    }
}

/// The walk camera's systems ([`crate::walk`]); the orbit systems run after
/// them and only while walk mode is off.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WalkSystems;

/// Orbit camera state. Angles in radians, Bevy space.
#[derive(Component, Debug, Clone, Copy)]
pub struct OrbitCamera {
    pub focus: Vec3,
    pub distance: f32,
    /// Rotation about +Y.
    pub yaw: f32,
    /// Elevation above the horizon (positive = looking down).
    pub pitch: f32,
    pub orbit_speed: f32,
    pub min_distance: f32,
    pub max_distance: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            focus: Vec3::new(0.0, 2.5, -2.0),
            distance: 14.0,
            yaw: 0.35,
            pitch: 0.32,
            orbit_speed: 0.005,
            min_distance: 0.3,
            max_distance: 500.0,
        }
    }
}

impl OrbitCamera {
    /// Camera transform for the current state.
    pub fn transform(&self) -> Transform {
        let rot = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch);
        let pos = self.focus + rot * Vec3::new(0.0, 0.0, self.distance);
        Transform::from_translation(pos).looking_at(self.focus, Vec3::Y)
    }

    /// Move the camera so a sphere of `radius` around `center` fits the view.
    pub fn frame(&mut self, center: Vec3, radius: f32, fov_y: f32) {
        self.focus = center;
        let r = radius.max(0.25);
        self.distance = (r / (fov_y * 0.5).sin() * 1.1).clamp(self.min_distance, self.max_distance);
    }
}

/// Marker for the main 3D camera.
#[derive(Component)]
pub struct MainCamera;

fn spawn_camera(mut commands: Commands) {
    let orbit = OrbitCamera::default();
    commands.spawn((
        Name::new("Main camera"),
        MainCamera,
        Camera3d::default(),
        Hdr,
        Bloom::NATURAL,
        // Indoor show exposure; fixtures are bright, the room is dark.
        bevy::camera::Exposure { ev100: 9.0 },
        Projection::Perspective(PerspectiveProjection {
            fov: 45f32.to_radians(),
            near: 0.05,
            far: 1000.0,
            ..default()
        }),
        orbit.transform(),
        orbit,
    ));
}

pub(crate) fn orbit_input(
    input: Res<ViewportInput>,
    gizmo: Option<Res<GizmoInteraction>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    mut q: Query<(&mut OrbitCamera, &Projection, &Camera)>,
) {
    if input.pointer_blocked {
        return;
    }
    for (mut cam, proj, camera) in &mut q {
        let delta = motion.delta;
        let captured = gizmo.as_ref().is_some_and(|g| g.captured);
        if buttons.pressed(MouseButton::Left) && delta != Vec2::ZERO && !captured {
            cam.yaw -= delta.x * cam.orbit_speed;
            cam.pitch = (cam.pitch + delta.y * cam.orbit_speed).clamp(-1.55, 1.55);
        }
        if (buttons.pressed(MouseButton::Right) || buttons.pressed(MouseButton::Middle))
            && delta != Vec2::ZERO
        {
            let fov = match proj {
                Projection::Perspective(p) => p.fov,
                _ => 0.8,
            };
            let height = camera
                .logical_viewport_size()
                .map(|s| s.y)
                .unwrap_or(720.0)
                .max(1.0);
            // World units per pixel at the focus distance.
            let scale = 2.0 * cam.distance * (fov * 0.5).tan() / height;
            let t = cam.transform();
            let right = t.right();
            let up = t.up();
            cam.focus += (-delta.x * *right + delta.y * *up) * scale;
        }
        let lines = match scroll.unit {
            MouseScrollUnit::Line => scroll.delta.y,
            MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
        };
        if lines != 0.0 {
            let factor = 0.88f32.powf(lines);
            cam.distance = (cam.distance * factor).clamp(cam.min_distance, cam.max_distance);
        }
    }
}

/// Frame the selection (like pressing `F`) on the next update.
#[derive(Resource, Debug, Clone, Copy)]
pub struct FrameRequest {
    /// Set to `true` to request framing; reset by the camera.
    pub requested: bool,
    /// Multiplies the framed distance (`< 1` = closer).
    pub distance_factor: f32,
}

impl Default for FrameRequest {
    fn default() -> Self {
        Self {
            requested: false,
            distance_factor: 1.0,
        }
    }
}

fn frame_selection(
    input: Res<ViewportInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mut request: ResMut<FrameRequest>,
    selection: Res<Selection>,
    hidden: Option<Res<HiddenObjects>>,
    objects: Query<(&SceneObjectRef, &GlobalTransform, Option<&ObjectBounds>)>,
    mut cams: Query<(&mut OrbitCamera, &Projection)>,
) {
    let requested = std::mem::take(&mut request.requested);
    if !requested && (input.keyboard_blocked || !keys.just_pressed(KeyCode::KeyF)) {
        return;
    }
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    for (r, gt, bounds) in &objects {
        if !selection.is_empty() && !selection.contains(r.0) {
            continue;
        }
        if selection.is_empty() && hidden.as_ref().is_some_and(|h| h.0.contains(&r.0)) {
            continue;
        }
        let b = bounds.copied().unwrap_or(ObjectBounds {
            min: Vec3::splat(-0.25),
            max: Vec3::splat(0.25),
        });
        for corner in corners(b.min, b.max) {
            let p = gt.transform_point(corner);
            min = min.min(p);
            max = max.max(p);
        }
    }
    if min.x > max.x {
        return;
    }
    let center = (min + max) * 0.5;
    let radius = (max - min).length() * 0.5;
    for (mut cam, proj) in &mut cams {
        let fov = match proj {
            Projection::Perspective(p) => p.fov,
            _ => 0.8,
        };
        cam.frame(center, radius, fov);
        if requested && request.distance_factor > 0.0 {
            cam.distance =
                (cam.distance * request.distance_factor).clamp(cam.min_distance, cam.max_distance);
        }
    }
}

/// The eight corners of an axis-aligned box.
pub fn corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, max.y, max.z),
        Vec3::new(max.x, max.y, max.z),
    ]
}

fn apply_orbit(mut q: Query<(&OrbitCamera, &mut Transform), Changed<OrbitCamera>>) {
    for (cam, mut t) in &mut q {
        *t = cam.transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_looks_at_focus() {
        let cam = OrbitCamera {
            focus: Vec3::new(1.0, 2.0, 3.0),
            distance: 10.0,
            yaw: 0.7,
            pitch: 0.4,
            ..Default::default()
        };
        let t = cam.transform();
        assert!((t.translation.distance(cam.focus) - 10.0).abs() < 1e-4);
        let fwd = *t.forward();
        let to_focus = (cam.focus - t.translation).normalize();
        assert!(fwd.dot(to_focus) > 0.9999);
        // Positive pitch puts the camera above the focus.
        assert!(t.translation.y > cam.focus.y);
    }
}
