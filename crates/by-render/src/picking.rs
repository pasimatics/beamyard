//! Click-to-select in the 3D viewport and selection outline.
//!
//! Click selects one object (empty space clears the selection);
//! Shift/Ctrl/Cmd+click adds or removes an object. Hidden objects
//! ([`crate::HiddenObjects`]) cannot be picked.

use crate::camera::{MainCamera, corners};
use crate::gizmo::GizmoInteraction;
use crate::{HiddenObjects, ObjectBounds, SceneObjectRef, Selection, ViewportInput};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use by_core::ObjectId;

/// Viewport picking and selection highlight.
pub struct PickingPlugin;

impl Plugin for PickingPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (pick_on_click, draw_selection));
    }
}

/// Ray / axis-aligned box intersection (slab test). Returns the entry
/// distance along the ray, if any (0 when starting inside).
pub fn ray_aabb(origin: Vec3, dir: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let inv = dir.recip();
    let t1 = (min - origin) * inv;
    let t2 = (max - origin) * inv;
    let tmin = t1.min(t2).max_element();
    let tmax = t1.max(t2).min_element();
    if tmax >= tmin.max(0.0) {
        Some(tmin.max(0.0))
    } else {
        None
    }
}

/// Nearest object hit by a world-space ray.
pub fn pick<'a>(
    ray: Ray3d,
    objects: impl Iterator<Item = (&'a SceneObjectRef, &'a GlobalTransform, &'a ObjectBounds)>,
) -> Option<ObjectId> {
    let mut best: Option<(f32, ObjectId)> = None;
    for (r, gt, b) in objects {
        let inv = gt.affine().inverse();
        let o = inv.transform_point3(ray.origin);
        let d = inv.transform_vector3(*ray.direction);
        // Pad thin objects a little so they remain clickable.
        let pad = Vec3::splat(0.02);
        if let Some(t) = ray_aabb(o, d, b.min - pad, b.max + pad) {
            let hit = gt.transform_point(o + d * t);
            let dist = hit.distance(ray.origin);
            if best.is_none_or(|(bd, _)| dist < bd) {
                best = Some((dist, r.0));
            }
        }
    }
    best.map(|(_, id)| id)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pick_on_click(
    input: Res<ViewportInput>,
    gizmo: Res<GizmoInteraction>,
    hidden: Res<HiddenObjects>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<MainCamera>>,
    objects: Query<(&SceneObjectRef, &GlobalTransform, &ObjectBounds)>,
    mut selection: ResMut<Selection>,
    mut press_pos: Local<Option<Vec2>>,
) {
    let cursor = window.cursor_position();
    if buttons.just_pressed(MouseButton::Left) {
        *press_pos = if input.pointer_blocked || gizmo.captured {
            None
        } else {
            cursor
        };
    }
    if !buttons.just_released(MouseButton::Left) {
        return;
    }
    let (Some(start), Some(cursor)) = (press_pos.take(), cursor) else {
        return;
    };
    if input.pointer_blocked || gizmo.captured || start.distance(cursor) > 4.0 {
        return;
    }
    let Ok((camera, cam_gt)) = cameras.single() else {
        return;
    };
    let offset = camera
        .logical_viewport_rect()
        .map(|r| r.min)
        .unwrap_or(Vec2::ZERO);
    let Ok(ray) = camera.viewport_to_world(cam_gt, cursor - offset) else {
        return;
    };
    let hit = pick(
        ray,
        objects.iter().filter(|(r, ..)| !hidden.0.contains(&r.0)),
    );
    let additive = keys.any_pressed([
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
    ]);
    match (hit, additive) {
        (Some(id), true) => selection.toggle(id),
        (None, true) => {}
        (hit, false) => {
            let new = Selection::single(hit);
            if *selection != new {
                *selection = new;
            }
        }
    }
}

fn draw_selection(
    selection: Res<Selection>,
    objects: Query<(&SceneObjectRef, &GlobalTransform, &ObjectBounds)>,
    mut gizmos: Gizmos,
) {
    if selection.is_empty() {
        return;
    }
    let primary = selection.primary();
    for (r, gt, b) in &objects {
        if !selection.contains(r.0) {
            continue;
        }
        let c = corners(b.min, b.max).map(|p| gt.transform_point(p));
        let color = if Some(r.0) == primary {
            Color::srgb(1.0, 0.75, 0.1)
        } else {
            Color::srgb(0.95, 0.55, 0.1)
        };
        // Edges of the box (corner index bits: x=1, y=2, z=4).
        for (a, bb) in [
            (0, 1),
            (2, 3),
            (4, 5),
            (6, 7),
            (0, 2),
            (1, 3),
            (4, 6),
            (5, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ] {
            gizmos.line(c[a], c[bb], color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_box() {
        let hit = ray_aabb(
            Vec3::new(0.0, 0.0, -5.0),
            Vec3::Z,
            Vec3::splat(-1.0),
            Vec3::splat(1.0),
        );
        assert!((hit.unwrap() - 4.0).abs() < 1e-5);
        assert!(
            ray_aabb(
                Vec3::new(3.0, 0.0, -5.0),
                Vec3::Z,
                Vec3::splat(-1.0),
                Vec3::splat(1.0)
            )
            .is_none()
        );
        // Behind the ray.
        assert!(
            ray_aabb(
                Vec3::new(0.0, 0.0, 5.0),
                Vec3::Z,
                Vec3::splat(-1.0),
                Vec3::splat(1.0)
            )
            .is_none()
        );
    }
}
