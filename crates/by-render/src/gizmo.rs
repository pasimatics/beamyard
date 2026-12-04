//! Transform gizmos (move arrows + plane handles, rotate rings), grid /
//! angle / connector snapping and interactive placement of new library
//! items.
//!
//! All math runs in **core** coordinates (Z-up): the camera ray is
//! converted with [`crate::coords`], handles are hit-tested and dragged in
//! core space, and only drawing converts back to Bevy space.
//!
//! During a drag the [`SceneResource`] is edited directly (live preview,
//! no undo step). On release a [`TransformCommit`] message carries the
//! before/after transforms; the application turns it into one undoable
//! `SceneCommand::Batch`. Escape cancels a drag and restores the original
//! transforms.
//!
//! Hotkeys (viewport keyboard focus): `W` move, `E` rotate, `L` toggles
//! local/world axes, `Esc` cancels a drag / placement or clears the
//! selection.

use crate::camera::MainCamera;
use crate::coords::{vec_to_bevy, vec_to_core};
use crate::library::LibraryCatalog;
use crate::selection::{Selection, expand_descendants};
use crate::snap::{
    ConnectorCache, WorldConnector, carry_along, connector_to_world, mate, snap_angle,
    snap_components, snap_value,
};
use crate::{SceneResource, ViewportInput};
use bevy::gizmos::config::{GizmoConfigGroup, GizmoConfigStore};
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use by_core::{ObjectId, ObjectKind, Scene, Transform as CoreTransform};
use std::f32::consts::TAU;

/// Gizmo, snapping and placement.
pub struct GizmoPlugin;

impl Plugin for GizmoPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TransformGizmo>()
            .init_resource::<GizmoInteraction>()
            .init_resource::<ConnectorCache>()
            .init_resource::<Placement>()
            .init_resource::<SnapHint>()
            .add_message::<TransformCommit>()
            .add_message::<PlacementFinished>()
            .init_gizmo_group::<HandleGizmos>()
            .add_systems(Startup, configure_handle_gizmos)
            .add_systems(
                Update,
                (gizmo_hotkeys, placement_input, gizmo_input)
                    .chain()
                    .in_set(GizmoSystems)
                    .before(crate::camera::orbit_input)
                    .before(crate::picking::pick_on_click),
            )
            .add_systems(Update, draw_gizmo.after(gizmo_input));
    }
}

/// The gizmo's input systems (they write [`TransformCommit`] and
/// [`PlacementFinished`]); read those messages `.after(GizmoSystems)`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct GizmoSystems;

/// Gizmo lines drawn on top of the scene.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct HandleGizmos;

fn configure_handle_gizmos(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<HandleGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 3.0;
}

/// What the gizmo does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GizmoMode {
    #[default]
    Move,
    Rotate,
}

/// Orientation of the gizmo axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GizmoSpace {
    #[default]
    World,
    /// Axes of the primary selected object.
    Local,
}

/// Gizmo and snapping settings (the editor UI edits these).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct TransformGizmo {
    pub mode: GizmoMode,
    pub space: GizmoSpace,
    /// Grid / angle snapping while dragging.
    pub snap: bool,
    /// Grid step for moves (m).
    pub grid_step: f32,
    /// Angle step for rotations (degrees).
    pub angle_step_deg: f32,
    /// Snap library items onto other items' connectors.
    pub connector_snap: bool,
    /// Arrow length on screen (logical pixels).
    pub size_px: f32,
}

impl Default for TransformGizmo {
    fn default() -> Self {
        Self {
            mode: GizmoMode::Move,
            space: GizmoSpace::World,
            snap: true,
            grid_step: 0.25,
            angle_step_deg: 15.0,
            connector_snap: true,
            size_px: 110.0,
        }
    }
}

/// A gizmo handle. Axis indices: 0 = X, 1 = Y, 2 = Z (gizmo frame).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GizmoHandle {
    /// Move along an axis.
    Axis(usize),
    /// Move in the plane whose normal is this axis.
    Plane(usize),
    /// Rotate about an axis.
    Ring(usize),
}

/// Pivot, axes and world size of the gizmo (core space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GizmoFrame {
    pub origin: Vec3,
    pub axes: [Vec3; 3],
    /// Arrow length / ring radius in meters.
    pub size: f32,
}

/// Fraction of [`GizmoFrame::size`] where plane handles start / end.
pub const PLANE_HANDLE: (f32, f32) = (0.22, 0.42);

impl GizmoFrame {
    /// The two in-plane axes of plane / ring `k`.
    pub fn plane_axes(&self, k: usize) -> (Vec3, Vec3) {
        (self.axes[(k + 1) % 3], self.axes[(k + 2) % 3])
    }

    /// Points of ring `k` (closed polyline with `n + 1` points).
    pub fn ring_points(&self, k: usize, n: usize) -> Vec<Vec3> {
        let (u, v) = self.plane_axes(k);
        (0..=n)
            .map(|i| {
                let a = i as f32 / n as f32 * TAU;
                self.origin + (u * a.cos() + v * a.sin()) * self.size
            })
            .collect()
    }
}

/// Closest approach between a ray and an infinite line. Returns the line
/// parameter (`line_origin + t·line_dir`, `line_dir` unit) and the distance
/// between the two closest points; `None` if they are parallel.
pub fn ray_line(ray_o: Vec3, ray_d: Vec3, line_o: Vec3, line_d: Vec3) -> Option<(f32, f32)> {
    let w = ray_o - line_o;
    let a = ray_d.dot(ray_d);
    let b = ray_d.dot(line_d);
    let c = line_d.dot(line_d);
    let d = ray_d.dot(w);
    let e = line_d.dot(w);
    let denom = a * c - b * b;
    if denom.abs() < 1e-8 {
        return None;
    }
    let s = ((b * e - c * d) / denom).max(0.0);
    let t = (a * e - b * d) / denom;
    let p_ray = ray_o + ray_d * s;
    let p_line = line_o + line_d * t;
    Some((t, p_ray.distance(p_line)))
}

/// Ray / plane intersection (only in front of the ray origin).
pub fn ray_plane(ray_o: Vec3, ray_d: Vec3, plane_o: Vec3, normal: Vec3) -> Option<Vec3> {
    let denom = ray_d.dot(normal);
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (plane_o - ray_o).dot(normal) / denom;
    (t >= 0.0).then(|| ray_o + ray_d * t)
}

/// Distance from a point to a ray (clamped to the ray start).
fn point_ray_distance(p: Vec3, ray_o: Vec3, ray_d: Vec3) -> f32 {
    let t = (p - ray_o).dot(ray_d).max(0.0);
    p.distance(ray_o + ray_d * t)
}

/// Which handle (if any) the ray points at. `tolerance` is the pick
/// radius in meters at the gizmo.
pub fn hit_test(
    frame: &GizmoFrame,
    mode: GizmoMode,
    ray_o: Vec3,
    ray_d: Vec3,
    tolerance: f32,
) -> Option<GizmoHandle> {
    let ray_d = ray_d.normalize_or(Vec3::NEG_Z);
    match mode {
        GizmoMode::Move => {
            // Plane squares first (they sit between the arrows).
            let mut best: Option<(f32, GizmoHandle)> = None;
            for k in 0..3 {
                let (u, v) = frame.plane_axes(k);
                if let Some(hit) = ray_plane(ray_o, ray_d, frame.origin, frame.axes[k]) {
                    let local = hit - frame.origin;
                    let (a, b) = (local.dot(u) / frame.size, local.dot(v) / frame.size);
                    let (lo, hi) = PLANE_HANDLE;
                    if (lo..=hi).contains(&a) && (lo..=hi).contains(&b) {
                        let d = hit.distance(ray_o);
                        if best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, GizmoHandle::Plane(k)));
                        }
                    }
                }
            }
            if best.is_some() {
                return best.map(|(_, h)| h);
            }
            let mut best: Option<(f32, GizmoHandle)> = None;
            for k in 0..3 {
                if let Some((t, dist)) = ray_line(ray_o, ray_d, frame.origin, frame.axes[k])
                    && (0.0..=frame.size * 1.15).contains(&t)
                    && dist <= tolerance
                    && best.is_none_or(|(bd, _)| dist < bd)
                {
                    best = Some((dist, GizmoHandle::Axis(k)));
                }
            }
            best.map(|(_, h)| h)
        }
        GizmoMode::Rotate => {
            let mut best: Option<(f32, GizmoHandle)> = None;
            for k in 0..3 {
                let pts = frame.ring_points(k, 64);
                let d = pts
                    .iter()
                    .map(|p| point_ray_distance(*p, ray_o, ray_d))
                    .fold(f32::MAX, f32::min);
                if d <= tolerance && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, GizmoHandle::Ring(k)));
                }
            }
            best.map(|(_, h)| h)
        }
    }
}

/// Signed angle (radians) from `a` to `b` about `axis`.
pub fn signed_angle(a: Vec3, b: Vec3, axis: Vec3) -> f32 {
    let a = a.reject_from(axis);
    let b = b.reject_from(axis);
    a.cross(b).dot(axis).atan2(a.dot(b))
}

/// Translation of a move drag: `start` / `current` are the drag points
/// (on the axis line or plane), snapping relative to the world grid (world
/// axes) or in steps along the handle axes (local axes).
pub fn move_delta(
    frame: &GizmoFrame,
    handle: GizmoHandle,
    start: Vec3,
    current: Vec3,
    snap: Option<f32>,
    world_axes: bool,
) -> Vec3 {
    let raw = current - start;
    let dirs: Vec<Vec3> = match handle {
        GizmoHandle::Axis(k) => vec![frame.axes[k]],
        GizmoHandle::Plane(k) => {
            let (u, v) = frame.plane_axes(k);
            vec![u, v]
        }
        GizmoHandle::Ring(_) => return Vec3::ZERO,
    };
    let mut delta = Vec3::ZERO;
    for d in &dirs {
        delta += *d * raw.dot(*d);
    }
    let Some(step) = snap.filter(|s| *s > 0.0) else {
        return delta;
    };
    if world_axes {
        // Snap the pivot's resulting coordinates on the dragged axes.
        let mask = dirs.iter().fold(Vec3::ZERO, |m, d| m + d.abs());
        let mask = Vec3::new(
            (mask.x > 0.5) as u8 as f32,
            (mask.y > 0.5) as u8 as f32,
            (mask.z > 0.5) as u8 as f32,
        );
        snap_components(frame.origin + delta, step, mask) - frame.origin
    } else {
        dirs.iter()
            .map(|d| *d * snap_value(delta.dot(*d), step))
            .sum()
    }
}

/// Applies a rigid rotation `q` about `pivot` to a transform.
pub fn rotate_about(t: &CoreTransform, pivot: Vec3, q: Quat) -> CoreTransform {
    CoreTransform {
        translation: pivot + q * (t.translation - pivot),
        rotation: (q * t.rotation).normalize(),
        scale: t.scale,
    }
}

/// Sent when a gizmo drag (or connector snap) finished: apply
/// `SetTransform { after }` for every change as **one** undo step. The
/// scene already holds the `after` values (live preview).
#[derive(Message, Debug, Clone, PartialEq)]
pub struct TransformCommit {
    pub label: String,
    /// `(object, before, after)`.
    pub changes: Vec<(ObjectId, CoreTransform, CoreTransform)>,
}

/// Interactive placement of a freshly added object: it follows the mouse
/// on a horizontal plane (grid / connector snapping) until a click places
/// it ([`PlacementFinished::placed`] = true) or Esc / right click cancels.
///
/// The application adds the object to the scene **without** an undo step,
/// sets [`Placement::object`] and, on [`PlacementFinished`], removes the
/// preview and re-adds it through the history (or just removes it).
#[derive(Resource, Debug, Default, Clone)]
pub struct Placement {
    pub object: Option<ObjectId>,
}

/// End of an interactive placement.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct PlacementFinished {
    pub id: ObjectId,
    /// `false` = cancelled.
    pub placed: bool,
}

/// The connector the dragged item currently snaps to (drawn as a hint).
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct SnapHint(pub Option<WorldConnector>);

#[derive(Debug, Clone)]
struct Drag {
    handle: GizmoHandle,
    frame: GizmoFrame,
    /// Drag start point on the axis / plane.
    start: Vec3,
    /// Previous ring vector (rotate) and accumulated angle.
    prev: Vec3,
    angle: f32,
    originals: Vec<(ObjectId, CoreTransform)>,
    primary: Option<ObjectId>,
}

/// Pointer state of the gizmo. Other viewport tools ignore the left mouse
/// button while [`GizmoInteraction::captured`] is set.
#[derive(Resource, Debug, Default)]
pub struct GizmoInteraction {
    /// Handle under the pointer.
    pub hovered: Option<GizmoHandle>,
    /// The current left-button press belongs to the gizmo / placement.
    pub captured: bool,
    drag: Option<Drag>,
}

impl GizmoInteraction {
    /// Handle being dragged.
    pub fn dragging(&self) -> Option<GizmoHandle> {
        self.drag.as_ref().map(|d| d.handle)
    }
}

/// Camera data needed to turn the cursor into a core-space ray.
struct ViewRay {
    origin: Vec3,
    dir: Vec3,
    /// Camera position (core space).
    eye: Vec3,
    /// Meters per logical pixel at distance 1.
    px_per_m_at_1: f32,
}

impl ViewRay {
    fn world_per_px(&self, at: Vec3) -> f32 {
        self.eye.distance(at).max(0.01) * self.px_per_m_at_1
    }
}

fn view_ray(
    window: &Window,
    camera: &Camera,
    cam_gt: &GlobalTransform,
    projection: &Projection,
) -> Option<(ViewRay, Vec2)> {
    let cursor = window.cursor_position()?;
    let rect = camera.logical_viewport_rect()?;
    let local = cursor - rect.min;
    if local.x < 0.0 || local.y < 0.0 || local.x > rect.width() || local.y > rect.height() {
        return None;
    }
    let ray = camera.viewport_to_world(cam_gt, local).ok()?;
    let fov = match projection {
        Projection::Perspective(p) => p.fov,
        _ => 0.8,
    };
    let px = 2.0 * (fov * 0.5).tan() / rect.height().max(1.0);
    Some((
        ViewRay {
            origin: vec_to_core(ray.origin),
            dir: vec_to_core(*ray.direction).normalize_or(Vec3::NEG_Z),
            eye: vec_to_core(cam_gt.translation()),
            px_per_m_at_1: px,
        },
        local,
    ))
}

/// Gizmo frame for the current selection (pivot: primary object for a
/// single selection, centroid of the selected objects otherwise).
pub fn selection_frame(
    scene: &Scene,
    selection: &Selection,
    space: GizmoSpace,
) -> Option<(Vec3, [Vec3; 3])> {
    let primary = scene.get(selection.primary()?)?;
    let objs: Vec<_> = selection
        .ids()
        .iter()
        .filter_map(|id| scene.get(*id))
        .collect();
    let origin = if objs.len() <= 1 {
        primary.transform.translation
    } else {
        objs.iter().map(|o| o.transform.translation).sum::<Vec3>() / objs.len() as f32
    };
    let axes = match space {
        GizmoSpace::World => [Vec3::X, Vec3::Y, Vec3::Z],
        GizmoSpace::Local => {
            let r = primary.transform.rotation;
            [r * Vec3::X, r * Vec3::Y, r * Vec3::Z]
        }
    };
    Some((origin, axes))
}

fn gizmo_hotkeys(
    input: Res<ViewportInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mut gizmo: ResMut<TransformGizmo>,
    interaction: Res<GizmoInteraction>,
    placement: Res<Placement>,
    mut selection: ResMut<Selection>,
    walk: Option<Res<crate::walk::WalkCamera>>,
) {
    // WASD/Esc belong to the walk camera while it is active.
    if input.keyboard_blocked || walk.is_some_and(|w| w.active() || w.enabled) {
        return;
    }
    if keys.just_pressed(KeyCode::KeyW) {
        gizmo.mode = GizmoMode::Move;
    }
    if keys.just_pressed(KeyCode::KeyE) {
        gizmo.mode = GizmoMode::Rotate;
    }
    if keys.just_pressed(KeyCode::KeyL) {
        gizmo.space = match gizmo.space {
            GizmoSpace::World => GizmoSpace::Local,
            GizmoSpace::Local => GizmoSpace::World,
        };
    }
    if keys.just_pressed(KeyCode::Escape)
        && interaction.drag.is_none()
        && placement.object.is_none()
        && !selection.is_empty()
    {
        selection.clear();
    }
}

/// Library-item connectors of all objects except `exclude`.
fn connector_targets(
    scene: &Scene,
    exclude: &HashSet<ObjectId>,
    catalog: &by_library::Catalog,
    cache: &mut ConnectorCache,
) -> Vec<WorldConnector> {
    let mut out = Vec::new();
    for o in &scene.objects {
        if exclude.contains(&o.id) {
            continue;
        }
        if let ObjectKind::LibraryItem { item } = &o.kind {
            for c in cache.get(catalog, item) {
                out.push(connector_to_world(&o.transform, c));
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn placement_input(
    input: Res<ViewportInput>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform, &Projection), With<MainCamera>>,
    gizmo: Res<TransformGizmo>,
    catalog: Res<LibraryCatalog>,
    mut cache: ResMut<ConnectorCache>,
    mut placement: ResMut<Placement>,
    mut scene: ResMut<SceneResource>,
    mut interaction: ResMut<GizmoInteraction>,
    mut hint: ResMut<SnapHint>,
    mut finished: MessageWriter<PlacementFinished>,
) {
    let Some(id) = placement.object else {
        return;
    };
    let Some(obj) = scene.0.get(id).cloned() else {
        placement.object = None;
        hint.0 = None;
        return;
    };
    let cancel = (!input.keyboard_blocked && keys.just_pressed(KeyCode::Escape))
        || (!input.pointer_blocked && buttons.just_pressed(MouseButton::Right));
    if cancel {
        placement.object = None;
        hint.0 = None;
        finished.write(PlacementFinished { id, placed: false });
        return;
    }
    let Ok((camera, cam_gt, proj)) = cameras.single() else {
        return;
    };
    if input.pointer_blocked {
        return;
    }
    let Some((ray, cursor)) = view_ray(&window, camera, cam_gt, proj) else {
        return;
    };
    // Follow the cursor on the horizontal plane at the object's height.
    let mut t = obj.transform;
    if let Some(hit) = ray_plane(ray.origin, ray.dir, t.translation, Vec3::Z) {
        let mut p = Vec3::new(hit.x, hit.y, t.translation.z);
        if gizmo.snap {
            p = snap_components(p, gizmo.grid_step, Vec3::new(1.0, 1.0, 0.0));
        }
        t.translation = p;
    }
    // Connector snapping in screen space: a target connector within 18 px
    // of the cursor wins.
    hint.0 = None;
    if gizmo.connector_snap
        && let ObjectKind::LibraryItem { item } = &obj.kind
    {
        let own = cache.get(&catalog.0, item).to_vec();
        if !own.is_empty() {
            let exclude: HashSet<ObjectId> = [id].into_iter().collect();
            let targets = connector_targets(&scene.0, &exclude, &catalog.0, &mut cache);
            let near: Vec<WorldConnector> = targets
                .into_iter()
                .filter(|c| {
                    camera
                        .world_to_viewport(cam_gt, vec_to_bevy(c.position))
                        .is_ok_and(|s| s.distance(cursor) < 18.0)
                })
                .collect();
            if !near.is_empty() {
                // Put the item onto the target with the connector that is
                // most opposite, ignoring distance (we jump there).
                if let Some(m) = mate(&t, &own, &near, f32::MAX, -1.0) {
                    t = m.transform;
                    hint.0 = Some(m.target);
                }
            }
        }
    }
    if let Some(o) = scene.0.get_mut(id)
        && o.transform != t
    {
        o.transform = t;
    }
    if buttons.just_pressed(MouseButton::Left) {
        interaction.captured = true;
        placement.object = None;
        hint.0 = None;
        finished.write(PlacementFinished { id, placed: true });
    }
}

#[allow(clippy::too_many_arguments)]
fn gizmo_input(
    input: Res<ViewportInput>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    window: Single<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform, &Projection), With<MainCamera>>,
    gizmo: Res<TransformGizmo>,
    selection: Res<Selection>,
    catalog: Res<LibraryCatalog>,
    placement: Res<Placement>,
    mut cache: ResMut<ConnectorCache>,
    mut scene: ResMut<SceneResource>,
    mut interaction: ResMut<GizmoInteraction>,
    mut hint: ResMut<SnapHint>,
    mut commits: MessageWriter<TransformCommit>,
) {
    if buttons.just_released(MouseButton::Left) && interaction.drag.is_none() {
        // Keep `captured` for this frame so the click is not a pick.
    } else if !buttons.pressed(MouseButton::Left) && interaction.drag.is_none() {
        interaction.captured = false;
    }
    if placement.object.is_some() {
        interaction.hovered = None;
        return;
    }

    // Escape cancels a drag.
    if interaction.drag.is_some() && !input.keyboard_blocked && keys.just_pressed(KeyCode::Escape) {
        let drag = interaction.drag.take().expect("checked");
        for (id, t) in &drag.originals {
            if let Some(o) = scene.0.get_mut(*id) {
                o.transform = *t;
            }
        }
        hint.0 = None;
        return;
    }

    let Ok((camera, cam_gt, proj)) = cameras.single() else {
        return;
    };
    let ray = view_ray(&window, camera, cam_gt, proj).map(|(r, _)| r);

    // Release: commit.
    if !buttons.pressed(MouseButton::Left)
        && let Some(drag) = interaction.drag.take()
    {
        hint.0 = None;
        let changes: Vec<_> = drag
            .originals
            .iter()
            .filter_map(|(id, before)| {
                let after = scene.0.get(*id)?.transform;
                (after != *before).then_some((*id, *before, after))
            })
            .collect();
        if !changes.is_empty() {
            let label = match drag.handle {
                GizmoHandle::Ring(_) => "rotate",
                _ => "move",
            };
            commits.write(TransformCommit {
                label: label.into(),
                changes,
            });
        }
    }

    // Drag in progress.
    if let Some(drag) = interaction.drag.as_mut() {
        let Some(ray) = ray else { return };
        let f = drag.frame;
        let mut new: Vec<(ObjectId, CoreTransform)> = Vec::with_capacity(drag.originals.len());
        match drag.handle {
            GizmoHandle::Axis(k) => {
                if let Some((t, _)) = ray_line(ray.origin, ray.dir, f.origin, f.axes[k]) {
                    let cur = f.origin + f.axes[k] * t;
                    let delta = move_delta(
                        &f,
                        drag.handle,
                        drag.start,
                        cur,
                        gizmo.snap.then_some(gizmo.grid_step),
                        gizmo.space == GizmoSpace::World,
                    );
                    new = translated(&drag.originals, delta);
                }
            }
            GizmoHandle::Plane(k) => {
                if let Some(cur) = ray_plane(ray.origin, ray.dir, f.origin, f.axes[k]) {
                    let delta = move_delta(
                        &f,
                        drag.handle,
                        drag.start,
                        cur,
                        gizmo.snap.then_some(gizmo.grid_step),
                        gizmo.space == GizmoSpace::World,
                    );
                    new = translated(&drag.originals, delta);
                }
            }
            GizmoHandle::Ring(k) => {
                if let Some(cur) = ray_plane(ray.origin, ray.dir, f.origin, f.axes[k]) {
                    let v = cur - f.origin;
                    if v.length() > f.size * 0.05 {
                        drag.angle += signed_angle(drag.prev, v, f.axes[k]);
                        drag.prev = v;
                    }
                    let angle = if gizmo.snap {
                        snap_angle(drag.angle, gizmo.angle_step_deg)
                    } else {
                        drag.angle
                    };
                    let q = Quat::from_axis_angle(f.axes[k], angle);
                    new = drag
                        .originals
                        .iter()
                        .map(|(id, t)| (*id, rotate_about(t, f.origin, q)))
                        .collect();
                }
            }
        }
        if new.is_empty() {
            return;
        }
        // Connector snapping of the primary library item while moving.
        hint.0 = None;
        if gizmo.connector_snap
            && !matches!(drag.handle, GizmoHandle::Ring(_))
            && let Some(pid) = drag.primary
            && let Some(ObjectKind::LibraryItem { item }) = scene.0.get(pid).map(|o| &o.kind)
            && let Some(&(_, pt)) = new.iter().find(|(id, _)| *id == pid)
        {
            let own = cache.get(&catalog.0, item).to_vec();
            if !own.is_empty() {
                let exclude: HashSet<ObjectId> = new.iter().map(|(id, _)| *id).collect();
                let targets = connector_targets(&scene.0, &exclude, &catalog.0, &mut cache);
                let max = (ray.world_per_px(f.origin) * 14.0).clamp(0.05, 0.5);
                if let Some(m) = mate(&pt, &own, &targets, max, 0.5) {
                    hint.0 = Some(m.target);
                    for (_, t) in new.iter_mut() {
                        *t = carry_along(&pt, &m.transform, t);
                    }
                }
            }
        }
        for (id, t) in new {
            if let Some(o) = scene.0.get_mut(id)
                && o.transform != t
            {
                o.transform = t;
            }
        }
        return;
    }

    // Hover / press.
    interaction.hovered = None;
    if input.pointer_blocked || selection.is_empty() {
        return;
    }
    let Some(ray) = ray else { return };
    let Some((origin, axes)) = selection_frame(&scene.0, &selection, gizmo.space) else {
        return;
    };
    let wpp = ray.world_per_px(origin);
    let frame = GizmoFrame {
        origin,
        axes,
        size: gizmo.size_px * wpp,
    };
    let hovered = hit_test(&frame, gizmo.mode, ray.origin, ray.dir, 9.0 * wpp);
    interaction.hovered = hovered;
    if buttons.just_pressed(MouseButton::Left)
        && let Some(handle) = hovered
    {
        let start = match handle {
            GizmoHandle::Axis(k) => {
                ray_line(ray.origin, ray.dir, origin, axes[k]).map(|(t, _)| origin + axes[k] * t)
            }
            GizmoHandle::Plane(k) | GizmoHandle::Ring(k) => {
                ray_plane(ray.origin, ray.dir, origin, axes[k])
            }
        };
        let Some(start) = start else { return };
        let ids = expand_descendants(&scene.0, selection.ids());
        let originals = ids
            .iter()
            .filter_map(|id| scene.0.get(*id).map(|o| (*id, o.transform)))
            .collect();
        interaction.captured = true;
        interaction.drag = Some(Drag {
            handle,
            frame,
            start,
            prev: start - origin,
            angle: 0.0,
            originals,
            primary: selection.primary(),
        });
    }
}

fn translated(
    originals: &[(ObjectId, CoreTransform)],
    delta: Vec3,
) -> Vec<(ObjectId, CoreTransform)> {
    originals
        .iter()
        .map(|(id, t)| {
            let mut t = *t;
            t.translation += delta;
            (*id, t)
        })
        .collect()
}

const AXIS_COLORS: [Color; 3] = [
    Color::srgb(0.95, 0.25, 0.25),
    Color::srgb(0.35, 0.85, 0.3),
    Color::srgb(0.3, 0.5, 1.0),
];
const HOVER_COLOR: Color = Color::srgb(1.0, 0.9, 0.2);

#[allow(clippy::too_many_arguments)]
fn draw_gizmo(
    gizmo: Res<TransformGizmo>,
    interaction: Res<GizmoInteraction>,
    selection: Res<Selection>,
    scene: Res<SceneResource>,
    placement: Res<Placement>,
    hint: Res<SnapHint>,
    catalog: Res<LibraryCatalog>,
    mut cache: ResMut<ConnectorCache>,
    cameras: Query<(&GlobalTransform, &Projection, &Camera), With<MainCamera>>,
    mut gz: Gizmos<HandleGizmos>,
) {
    let b = vec_to_bevy;
    // Snap hint.
    if let Some(h) = hint.0 {
        let p = b(h.position);
        gz.sphere(
            Isometry3d::from_translation(p),
            0.06,
            Color::srgb(0.2, 1.0, 0.4),
        );
        gz.line(
            p,
            b(h.position + h.direction * 0.3),
            Color::srgb(0.2, 1.0, 0.4),
        );
    }
    // Free connectors of selected library items.
    for id in selection.ids() {
        if let Some(o) = scene.0.get(*id)
            && let ObjectKind::LibraryItem { item } = &o.kind
        {
            for c in cache.get(&catalog.0, item) {
                let wc = connector_to_world(&o.transform, c);
                gz.line(
                    b(wc.position),
                    b(wc.position + wc.direction * 0.12),
                    Color::srgb(0.2, 0.9, 0.9),
                );
            }
        }
    }
    if placement.object.is_some() {
        return;
    }
    let Ok((cam_gt, proj, camera)) = cameras.single() else {
        return;
    };
    // During a drag the frame follows the moved pivot.
    let (origin, axes) = match &interaction.drag {
        Some(d) => {
            let moved = d
                .primary
                .and_then(|p| {
                    let before = d.originals.iter().find(|(id, _)| *id == p)?.1;
                    let after = scene.0.get(p)?.transform;
                    Some(after.translation - before.translation)
                })
                .unwrap_or(Vec3::ZERO);
            let moved = match d.handle {
                GizmoHandle::Ring(_) => Vec3::ZERO,
                _ => moved,
            };
            (d.frame.origin + moved, d.frame.axes)
        }
        None => match selection_frame(&scene.0, &selection, gizmo.space) {
            Some(f) => f,
            None => return,
        },
    };
    let fov = match proj {
        Projection::Perspective(p) => p.fov,
        _ => 0.8,
    };
    let height = camera
        .logical_viewport_size()
        .map(|s| s.y)
        .unwrap_or(720.0)
        .max(1.0);
    let eye = vec_to_core(cam_gt.translation());
    let size = gizmo.size_px * eye.distance(origin) * 2.0 * (fov * 0.5).tan() / height;
    let frame = GizmoFrame { origin, axes, size };
    let active = interaction.dragging().or(interaction.hovered);
    let color = |h: GizmoHandle, k: usize| {
        if active == Some(h) {
            HOVER_COLOR
        } else {
            AXIS_COLORS[k]
        }
    };
    match gizmo.mode {
        GizmoMode::Move => {
            for (k, axis) in axes.iter().enumerate() {
                let h = GizmoHandle::Axis(k);
                if interaction.dragging().is_some_and(|d| d != h) {
                    continue;
                }
                gz.arrow(b(origin), b(origin + *axis * size), color(h, k))
                    .with_tip_length(size * 0.18);
            }
            for k in 0..3 {
                let h = GizmoHandle::Plane(k);
                if interaction.dragging().is_some_and(|d| d != h) {
                    continue;
                }
                let (u, v) = frame.plane_axes(k);
                let (lo, hi) = PLANE_HANDLE;
                let pts = [
                    origin + (u * lo + v * lo) * size,
                    origin + (u * hi + v * lo) * size,
                    origin + (u * hi + v * hi) * size,
                    origin + (u * lo + v * hi) * size,
                    origin + (u * lo + v * lo) * size,
                ];
                gz.linestrip(pts.map(b), color(h, k));
            }
        }
        GizmoMode::Rotate => {
            for k in 0..3 {
                let h = GizmoHandle::Ring(k);
                if interaction.dragging().is_some_and(|d| d != h) {
                    continue;
                }
                gz.linestrip(frame.ring_points(k, 72).into_iter().map(b), color(h, k));
            }
            if let Some(d) = &interaction.drag
                && let GizmoHandle::Ring(k) = d.handle
            {
                // Spoke towards the current drag point.
                let start = d.prev.reject_from(axes[k]).normalize_or_zero();
                gz.line(b(origin), b(origin + start * size), HOVER_COLOR);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn frame() -> GizmoFrame {
        GizmoFrame {
            origin: Vec3::ZERO,
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: 1.0,
        }
    }

    #[test]
    fn ray_line_closest() {
        // Ray along −Z above the X axis at x = 0.5.
        let (t, d) = ray_line(Vec3::new(0.5, 0.0, 5.0), Vec3::NEG_Z, Vec3::ZERO, Vec3::X).unwrap();
        assert!((t - 0.5).abs() < 1e-5);
        assert!(d < 1e-5);
        assert!(ray_line(Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::X).is_none());
    }

    #[test]
    fn ray_plane_hits() {
        let p = ray_plane(Vec3::new(1.0, 2.0, 5.0), Vec3::NEG_Z, Vec3::ZERO, Vec3::Z).unwrap();
        assert_eq!(p, Vec3::new(1.0, 2.0, 0.0));
        assert!(ray_plane(Vec3::new(0.0, 0.0, 5.0), Vec3::Z, Vec3::ZERO, Vec3::Z).is_none());
    }

    #[test]
    fn hit_handles() {
        let f = frame();
        // Looking straight down at the X arrow.
        let h = hit_test(
            &f,
            GizmoMode::Move,
            Vec3::new(0.7, 0.02, 5.0),
            Vec3::NEG_Z,
            0.05,
        );
        assert_eq!(h, Some(GizmoHandle::Axis(0)));
        // XY plane square.
        let h = hit_test(
            &f,
            GizmoMode::Move,
            Vec3::new(0.3, 0.3, 5.0),
            Vec3::NEG_Z,
            0.05,
        );
        assert_eq!(h, Some(GizmoHandle::Plane(2)));
        // Nothing.
        let h = hit_test(
            &f,
            GizmoMode::Move,
            Vec3::new(3.0, 3.0, 5.0),
            Vec3::NEG_Z,
            0.05,
        );
        assert_eq!(h, None);
        // Z ring seen from above.
        let h = hit_test(
            &f,
            GizmoMode::Rotate,
            Vec3::new(0.6, 0.8, 5.0),
            Vec3::NEG_Z,
            0.05,
        );
        assert_eq!(h, Some(GizmoHandle::Ring(2)));
    }

    #[test]
    fn move_snapping() {
        let mut f = frame();
        f.origin = Vec3::new(0.1, 0.0, 0.0);
        let d = move_delta(
            &f,
            GizmoHandle::Axis(0),
            Vec3::new(0.5, 0.0, 0.0),
            Vec3::new(1.37, 0.2, 0.0),
            None,
            true,
        );
        assert!((d - Vec3::new(0.87, 0.0, 0.0)).length() < 1e-5);
        // World snap: pivot 0.1 + 0.87 = 0.97 → 1.0.
        let d = move_delta(
            &f,
            GizmoHandle::Axis(0),
            Vec3::new(0.5, 0.0, 0.0),
            Vec3::new(1.37, 0.2, 0.0),
            Some(0.25),
            true,
        );
        assert!((f.origin + d - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5);
        // Local snap: delta in steps.
        let d = move_delta(
            &f,
            GizmoHandle::Plane(2),
            Vec3::ZERO,
            Vec3::new(0.6, -0.3, 0.4),
            Some(0.5),
            false,
        );
        assert!((d - Vec3::new(0.5, -0.5, 0.0)).length() < 1e-5);
    }

    #[test]
    fn rotation_math() {
        assert!((signed_angle(Vec3::X, Vec3::Y, Vec3::Z) - FRAC_PI_2).abs() < 1e-5);
        assert!((signed_angle(Vec3::Y, Vec3::X, Vec3::Z) + FRAC_PI_2).abs() < 1e-5);
        let t = CoreTransform::from_translation(Vec3::new(2.0, 0.0, 0.0));
        let r = rotate_about(
            &t,
            Vec3::new(1.0, 0.0, 0.0),
            Quat::from_rotation_z(FRAC_PI_2),
        );
        assert!((r.translation - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-5);
        assert!((r.rotation * Vec3::X - Vec3::Y).length() < 1e-5);
    }

    #[test]
    fn frame_of_selection() {
        let mut scene = Scene::default();
        let a = scene.add(
            "a",
            ObjectKind::Group,
            CoreTransform {
                translation: Vec3::new(1.0, 0.0, 0.0),
                rotation: Quat::from_rotation_z(FRAC_PI_2),
                scale: Vec3::ONE,
            },
        );
        let b = scene.add(
            "b",
            ObjectKind::Group,
            CoreTransform::from_translation(Vec3::new(3.0, 0.0, 0.0)),
        );
        let mut sel = Selection::single(Some(a));
        let (o, axes) = selection_frame(&scene, &sel, GizmoSpace::Local).unwrap();
        assert_eq!(o, Vec3::new(1.0, 0.0, 0.0));
        assert!((axes[0] - Vec3::Y).length() < 1e-5);
        sel.add(b);
        let (o, axes) = selection_frame(&scene, &sel, GizmoSpace::World).unwrap();
        assert_eq!(o, Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(axes[0], Vec3::X);
    }
}
