//! First-person "walk" camera: walk around the venue at eye height to check
//! sightlines and beams.
//!
//! - `V` (or the app's toolbar) toggles walk mode, `Esc` leaves it
//! - `W`/`A`/`S`/`D` (or the arrow keys) walk on the horizontal plane,
//!   `Shift` runs
//! - hold the right mouse button and move the mouse to look around
//!   (optionally with the pointer locked, [`WalkCamera::pointer_lock`])
//! - mouse wheel: walk speed
//! - with [`WalkCamera::fly`]: `Space`/`E` up, `C`/`Q` down
//!
//! Without fly the eye stays [`WalkCamera::eye_height`] above the ground
//! under you: the floor or the top of a stage deck, riser or stairs
//! ([`WalkSurfaces`], library items below `stage/`). Steps up to
//! [`MAX_STEP`] are climbed (smoothly), so the stage is reached via its
//! stairs; higher surfaces are walked through (no wall collision).
//!
//! The pure math ([`move_vector`], [`ground_height`], [`smooth_step`]) is
//! unit tested; the systems are wired up by
//! [`crate::camera::OrbitCameraPlugin`].

use crate::camera::{MainCamera, OrbitCamera};
use crate::projection::RECEIVER_ITEM_PREFIX;
use crate::{ObjectBounds, SceneObjectRef, SceneResource, ViewportInput};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use by_core::ObjectKind;

/// Highest step (m) climbed without stairs.
pub const MAX_STEP: f32 = 0.45;
/// Default eye height above the ground (m).
pub const DEFAULT_EYE_HEIGHT: f32 = 1.70;
/// Default walking speed (m/s).
pub const DEFAULT_WALK_SPEED: f32 = 1.4;
/// Default running speed (m/s, with `Shift`).
pub const DEFAULT_RUN_SPEED: f32 = 4.0;
/// Distance of the orbit focus in front of the eye when leaving walk mode.
const ORBIT_DISTANCE_ON_EXIT: f32 = 6.0;
/// How long a new pose waits for stage surfaces to appear (s).
const SETTLE_SECONDS: f32 = 20.0;
/// Mouse look sensitivity (radians per logical pixel).
const LOOK_SENSITIVITY: f32 = 0.003;
/// Max |pitch| (radians).
const MAX_PITCH: f32 = 1.5;

/// State and settings of the first-person walk camera. The application
/// toggles [`WalkCamera::enabled`]; the camera switches on the next update.
#[derive(Resource, Debug, Clone)]
pub struct WalkCamera {
    /// Requested mode: `true` = walk, `false` = orbit.
    pub enabled: bool,
    /// Fly freely instead of staying on the ground.
    pub fly: bool,
    /// Lock (and hide) the pointer while looking around.
    pub pointer_lock: bool,
    /// Vertical field of view in walk mode (degrees).
    pub fov_deg: f32,
    /// Eye height above the ground (m).
    pub eye_height: f32,
    /// Walking speed (m/s); the wheel scales it (and the run speed).
    pub speed: f32,
    /// Running speed (m/s).
    pub run_speed: f32,
    /// Eye position (Bevy space).
    pub eye: Vec3,
    /// Heading about +Y (radians, 0 = looking along −Z = core +Y).
    pub yaw: f32,
    /// Look up (+) / down (−) (radians).
    pub pitch: f32,
    /// Smoothed height of the feet (Bevy y).
    pub feet: f32,
    /// Ground height under the eye (target of the feet).
    pub ground: f32,
    /// Running in the last update (for the HUD).
    pub running: bool,
    active: bool,
    looking: bool,
    pending_pose: Option<(Vec3, f32, f32)>,
    /// Seconds during which the feet hold their height while no stage
    /// surfaces exist yet (they spawn a few frames after startup).
    settle: f32,
    orbit_fov: Option<f32>,
}

impl Default for WalkCamera {
    fn default() -> Self {
        Self {
            enabled: false,
            fly: false,
            pointer_lock: false,
            fov_deg: 70.0,
            eye_height: DEFAULT_EYE_HEIGHT,
            speed: DEFAULT_WALK_SPEED,
            run_speed: DEFAULT_RUN_SPEED,
            eye: Vec3::new(0.0, DEFAULT_EYE_HEIGHT, 10.0),
            yaw: 0.0,
            pitch: 0.0,
            feet: 0.0,
            ground: 0.0,
            running: false,
            active: false,
            looking: false,
            pending_pose: None,
            settle: 0.0,
            orbit_fov: None,
        }
    }
}

impl WalkCamera {
    /// Whether the camera currently is in walk mode.
    pub fn active(&self) -> bool {
        self.active
    }

    /// Current movement speed (m/s).
    pub fn current_speed(&self) -> f32 {
        if self.running {
            self.run_speed
        } else {
            self.speed
        }
    }

    /// Switch to walk mode with the eye at `eye` (Bevy space), heading
    /// `yaw` and `pitch` (radians). The feet start at `eye − eye_height`
    /// and then settle on the ground.
    pub fn start_at(&mut self, eye: Vec3, yaw: f32, pitch: f32) {
        self.pending_pose = Some((eye, yaw, pitch));
        self.enabled = true;
    }

    /// Camera orientation.
    pub fn rotation(&self) -> Quat {
        look_rotation(self.yaw, self.pitch)
    }

    /// Camera transform.
    pub fn transform(&self) -> Transform {
        Transform::from_translation(self.eye).with_rotation(self.rotation())
    }

    fn set_pose(&mut self, eye: Vec3, yaw: f32, pitch: f32) {
        self.eye = eye;
        self.yaw = yaw;
        self.pitch = pitch.clamp(-MAX_PITCH, MAX_PITCH);
        self.feet = eye.y - self.eye_height;
        self.ground = self.feet;
        self.settle = SETTLE_SECONDS;
    }
}

/// Orientation for a heading and pitch (Bevy space, camera looks along −Z).
pub fn look_rotation(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch)
}

/// Pressed movement keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MoveKeys {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
}

/// Horizontal unit (or zero) movement direction for the pressed keys at
/// heading `yaw` (Bevy space).
pub fn move_vector(keys: MoveKeys, yaw: f32) -> Vec3 {
    let fwd = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
    let right = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
    let axis = |pos: bool, neg: bool| (pos as i8 - neg as i8) as f32;
    (fwd * axis(keys.forward, keys.back) + right * axis(keys.right, keys.left)).normalize_or_zero()
}

/// What kind of walkable surface a stage element is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceKind {
    /// Flat top at the box's max Y (decks, risers).
    Flat,
    /// Stairs rising from local `z = max` (bottom) to `z = min` (top),
    /// treated as a ramp.
    Stairs,
}

/// One walkable box (local bounds in Bevy axes plus its world transform).
#[derive(Debug, Clone, Copy)]
pub struct WalkSurface {
    pub world_from_local: Affine3A,
    pub local_from_world: Affine3A,
    pub min: Vec3,
    pub max: Vec3,
    pub kind: SurfaceKind,
}

impl WalkSurface {
    /// A surface from local bounds and its world transform.
    pub fn new(world_from_local: Affine3A, min: Vec3, max: Vec3, kind: SurfaceKind) -> Self {
        Self {
            world_from_local,
            local_from_world: world_from_local.inverse(),
            min,
            max,
            kind,
        }
    }

    /// World height of the top of this surface above `(x, z)`, if the
    /// vertical line through it crosses the (upright) surface.
    pub fn top_at(&self, x: f32, z: f32) -> Option<f32> {
        let o = self.local_from_world.transform_point3(Vec3::new(x, 0.0, z));
        let d = self.local_from_world.transform_vector3(Vec3::Y);
        // Only (roughly) upright elements are walkable.
        if d.normalize_or_zero().y < 0.9 {
            return None;
        }
        let at = |y: f32| o + d * ((y - o.y) / d.y);
        let p = at(self.max.y);
        if p.x < self.min.x || p.x > self.max.x || p.z < self.min.z || p.z > self.max.z {
            return None;
        }
        let top = match self.kind {
            SurfaceKind::Flat => self.max.y,
            SurfaceKind::Stairs => {
                let depth = (self.max.z - self.min.z).max(1e-3);
                let s = ((self.max.z - p.z) / depth).clamp(0.0, 1.0);
                self.min.y + (self.max.y - self.min.y) * s
            }
        };
        Some(self.world_from_local.transform_point3(at(top)).y)
    }
}

/// Walkable stage elements, rebuilt every update while walk mode is on.
#[derive(Resource, Debug, Default, Clone)]
pub struct WalkSurfaces(pub Vec<WalkSurface>);

/// Ground height at `(x, z)`: the highest surface top (or the floor,
/// `y = 0`) that is at most `max_step` above `reference` (the current
/// ground under the feet).
pub fn ground_height(
    surfaces: &[WalkSurface],
    x: f32,
    z: f32,
    reference: f32,
    max_step: f32,
) -> f32 {
    surfaces
        .iter()
        .filter_map(|s| s.top_at(x, z))
        .filter(|&top| top <= reference + max_step + 1e-4)
        .fold(0.0, f32::max)
}

/// Moves `current` towards `target` (exponential smoothing, faster up
/// than down) and snaps when close.
pub fn smooth_step(current: f32, target: f32, dt: f32) -> f32 {
    let rate = if target > current { 14.0 } else { 9.0 };
    let next = current + (target - current) * (1.0 - (-rate * dt).exp());
    if (target - next).abs() < 1e-3 {
        target
    } else {
        next
    }
}

/// Item kind of a library item id, `None` if it is not walkable.
fn surface_kind(item: &str) -> Option<SurfaceKind> {
    let rest = item.strip_prefix(RECEIVER_ITEM_PREFIX)?;
    if rest.starts_with("stairs") {
        Some(SurfaceKind::Stairs)
    } else if rest.starts_with("railing") {
        None
    } else {
        Some(SurfaceKind::Flat)
    }
}

/// Run condition: the orbit camera is in charge.
pub fn orbit_mode(walk: Res<WalkCamera>) -> bool {
    !walk.active
}

pub(crate) fn walk_hotkeys(
    input: Res<ViewportInput>,
    keys: Res<ButtonInput<KeyCode>>,
    mut walk: ResMut<WalkCamera>,
) {
    if input.keyboard_blocked {
        return;
    }
    if keys.just_pressed(KeyCode::KeyV) {
        walk.enabled = !walk.enabled;
    }
    if walk.active && keys.just_pressed(KeyCode::Escape) {
        walk.enabled = false;
    }
}

pub(crate) fn collect_walk_surfaces(
    walk: Res<WalkCamera>,
    scene: Res<SceneResource>,
    objects: Query<(&SceneObjectRef, &ObjectBounds, &GlobalTransform)>,
    mut surfaces: ResMut<WalkSurfaces>,
) {
    if !walk.enabled {
        if !surfaces.0.is_empty() {
            surfaces.0.clear();
        }
        return;
    }
    surfaces.0.clear();
    for (r, b, gt) in &objects {
        let Some(ObjectKind::LibraryItem { item }) = scene.0.get(r.0).map(|o| &o.kind) else {
            continue;
        };
        if let Some(kind) = surface_kind(item) {
            surfaces
                .0
                .push(WalkSurface::new(gt.affine(), b.min, b.max, kind));
        }
    }
}

pub(crate) fn sync_walk_mode(
    mut walk: ResMut<WalkCamera>,
    surfaces: Res<WalkSurfaces>,
    mut cams: Query<(&mut OrbitCamera, &mut Projection), With<MainCamera>>,
    mut cursor: Query<&mut CursorOptions, With<PrimaryWindow>>,
) {
    let Ok((mut orbit, mut proj)) = cams.single_mut() else {
        return;
    };
    if walk.enabled && !walk.active {
        let p = orbit.transform().translation;
        let feet = ground_height(&surfaces.0, p.x, p.z, p.y - walk.eye_height, 0.0);
        let eye = Vec3::new(p.x, feet + walk.eye_height, p.z);
        // Look at what the orbit camera looked at.
        let to_focus = orbit.focus - eye;
        let horiz = Vec2::new(to_focus.x, to_focus.z).length();
        let pitch = if horiz > 0.5 {
            to_focus.y.atan2(horiz).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let yaw = orbit.yaw;
        walk.set_pose(eye, yaw, pitch);
        if let Projection::Perspective(pp) = &mut *proj {
            walk.orbit_fov = Some(pp.fov);
        }
        walk.active = true;
    } else if !walk.enabled && walk.active {
        let fwd = walk.rotation() * Vec3::NEG_Z;
        orbit.focus = walk.eye + fwd * ORBIT_DISTANCE_ON_EXIT;
        orbit.distance = ORBIT_DISTANCE_ON_EXIT;
        orbit.yaw = walk.yaw;
        orbit.pitch = -walk.pitch;
        if let (Projection::Perspective(pp), Some(fov)) = (&mut *proj, walk.orbit_fov.take()) {
            pp.fov = fov;
        }
        walk.active = false;
        walk.running = false;
        if walk.looking {
            walk.looking = false;
            release_cursor(&mut cursor);
        }
    }
    if walk.active
        && let Some((eye, yaw, pitch)) = walk.pending_pose.take()
    {
        walk.set_pose(eye, yaw, pitch);
    }
}

fn release_cursor(cursor: &mut Query<&mut CursorOptions, With<PrimaryWindow>>) {
    for mut c in cursor.iter_mut() {
        c.grab_mode = CursorGrabMode::None;
        c.visible = true;
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn walk_input(
    time: Res<Time<Real>>,
    input: Res<ViewportInput>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    surfaces: Res<WalkSurfaces>,
    mut walk: ResMut<WalkCamera>,
    mut cursor: Query<&mut CursorOptions, With<PrimaryWindow>>,
) {
    if !walk.active {
        return;
    }
    let dt = time.delta_secs().min(0.1);

    // Look around while the right button is held.
    let looking = buttons.pressed(MouseButton::Right) && (walk.looking || !input.pointer_blocked);
    if looking != walk.looking {
        walk.looking = looking;
        if walk.pointer_lock && looking {
            for mut c in cursor.iter_mut() {
                c.grab_mode = CursorGrabMode::Locked;
                c.visible = false;
            }
        } else if !looking {
            release_cursor(&mut cursor);
        }
    }
    if looking && motion.delta != Vec2::ZERO {
        walk.yaw = (walk.yaw - motion.delta.x * LOOK_SENSITIVITY) % std::f32::consts::TAU;
        walk.pitch = (walk.pitch - motion.delta.y * LOOK_SENSITIVITY).clamp(-MAX_PITCH, MAX_PITCH);
    }

    // Wheel: walk speed.
    let lines = match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y,
        MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
    };
    if lines != 0.0 && !input.pointer_blocked {
        let factor = 1.15f32.powf(lines);
        let new_speed = (walk.speed * factor).clamp(0.2, 20.0);
        let applied = new_speed / walk.speed;
        walk.speed = new_speed;
        walk.run_speed = (walk.run_speed * applied).clamp(0.2, 60.0);
    }

    // Keyboard movement.
    let pressed =
        |codes: &[KeyCode]| !input.keyboard_blocked && keys.any_pressed(codes.iter().copied());
    let mk = MoveKeys {
        forward: pressed(&[KeyCode::KeyW, KeyCode::ArrowUp]),
        back: pressed(&[KeyCode::KeyS, KeyCode::ArrowDown]),
        left: pressed(&[KeyCode::KeyA, KeyCode::ArrowLeft]),
        right: pressed(&[KeyCode::KeyD, KeyCode::ArrowRight]),
    };
    let dir = move_vector(mk, walk.yaw);
    walk.running = dir != Vec3::ZERO && pressed(&[KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let step = walk.current_speed() * dt;
    walk.eye += dir * step;

    if walk.fly {
        let up = pressed(&[KeyCode::Space, KeyCode::KeyE]) as i8
            - pressed(&[KeyCode::KeyC, KeyCode::KeyQ]) as i8;
        walk.eye.y = (walk.eye.y + up as f32 * step.max(walk.speed * dt)).max(0.1);
        walk.feet = walk.eye.y - walk.eye_height;
        walk.ground = walk.feet;
    } else if surfaces.0.is_empty() && walk.settle > 0.0 {
        // Stage elements not spawned yet: do not drop through the stage.
        walk.settle -= dt;
    } else {
        walk.settle = 0.0;
        let target = ground_height(&surfaces.0, walk.eye.x, walk.eye.z, walk.ground, MAX_STEP);
        walk.ground = target;
        walk.feet = smooth_step(walk.feet, target, dt);
        walk.eye.y = walk.feet + walk.eye_height;
    }
}

pub(crate) fn apply_walk(
    walk: Res<WalkCamera>,
    mut cams: Query<(&mut Transform, &mut Projection), With<MainCamera>>,
) {
    if !walk.active {
        return;
    }
    for (mut t, mut proj) in &mut cams {
        let new = walk.transform();
        if *t != new {
            *t = new;
        }
        let fov = walk.fov_deg.clamp(20.0, 120.0).to_radians();
        if let Projection::Perspective(p) = &*proj
            && (p.fov - fov).abs() > 1e-5
            && let Projection::Perspective(p) = &mut *proj
        {
            p.fov = fov;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn approx(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-5
    }

    #[test]
    fn move_vector_follows_yaw() {
        let w = MoveKeys {
            forward: true,
            ..Default::default()
        };
        // yaw 0 looks along −Z (core +Y, upstage).
        assert!(approx(move_vector(w, 0.0), Vec3::NEG_Z));
        // Turning left by 90° looks along −X.
        assert!(approx(move_vector(w, FRAC_PI_2), Vec3::NEG_X));
        let d = MoveKeys {
            right: true,
            ..Default::default()
        };
        assert!(approx(move_vector(d, 0.0), Vec3::X));
        assert!(approx(move_vector(d, FRAC_PI_2), Vec3::NEG_Z));
        // Diagonals are normalized, opposite keys cancel.
        let wd = MoveKeys {
            forward: true,
            right: true,
            ..Default::default()
        };
        assert!((move_vector(wd, 0.3).length() - 1.0).abs() < 1e-5);
        let ws = MoveKeys {
            forward: true,
            back: true,
            ..Default::default()
        };
        assert_eq!(move_vector(ws, 0.3), Vec3::ZERO);
        assert_eq!(move_vector(MoveKeys::default(), 1.0), Vec3::ZERO);
        // Movement matches the camera's forward direction.
        let fwd = look_rotation(0.7, 0.4) * Vec3::NEG_Z;
        let flat = Vec3::new(fwd.x, 0.0, fwd.z).normalize();
        assert!(approx(move_vector(w, 0.7), flat));
    }

    fn deck(center_x: f32, top: f32) -> WalkSurface {
        // A 2 × 2 m deck standing on the floor.
        WalkSurface::new(
            Affine3A::from_translation(Vec3::new(center_x, 0.0, 0.0)),
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, top, 1.0),
            SurfaceKind::Flat,
        )
    }

    #[test]
    fn ground_height_picks_reachable_tops() {
        let s = [deck(0.0, 0.4), deck(5.0, 1.0)];
        // On the floor next to everything.
        assert_eq!(ground_height(&s, 3.0, 0.0, 0.0, MAX_STEP), 0.0);
        // A 0.4 m riser can be stepped onto from the floor.
        assert!((ground_height(&s, 0.0, 0.0, 0.0, MAX_STEP) - 0.4).abs() < 1e-5);
        // A 1 m deck cannot (walked through instead) …
        assert_eq!(ground_height(&s, 5.0, 0.0, 0.0, MAX_STEP), 0.0);
        // … but once on top you stay on it.
        assert!((ground_height(&s, 5.0, 0.5, 1.0, MAX_STEP) - 1.0).abs() < 1e-5);
        // Walking off the edge drops to the floor.
        assert_eq!(ground_height(&s, 6.5, 0.0, 1.0, MAX_STEP), 0.0);
    }

    #[test]
    fn stairs_and_rotated_decks() {
        // Stairs 1 m deep rising to 1 m towards −Z, at the origin.
        let stairs = WalkSurface::new(
            Affine3A::IDENTITY,
            Vec3::new(-0.5, 0.0, -1.0),
            Vec3::new(0.5, 1.0, 0.0),
            SurfaceKind::Stairs,
        );
        assert!(stairs.top_at(0.0, -0.01).unwrap() < 0.05);
        assert!((stairs.top_at(0.0, -0.5).unwrap() - 0.5).abs() < 1e-4);
        assert!((stairs.top_at(0.2, -1.0).unwrap() - 1.0).abs() < 1e-4);
        assert_eq!(stairs.top_at(0.0, 0.5), None);
        // Walking up the stairs in small steps reaches the top.
        let s = [
            stairs,
            WalkSurface::new(
                Affine3A::from_translation(Vec3::new(0.0, 0.0, -2.0)),
                Vec3::new(-1.0, 0.0, -1.0),
                Vec3::new(1.0, 1.0, 1.0),
                SurfaceKind::Flat,
            ),
        ];
        let mut g = 0.0;
        let mut z = 1.0;
        while z > -2.5 {
            g = ground_height(&s, 0.0, z, g, MAX_STEP);
            z -= 0.1;
        }
        assert!((g - 1.0).abs() < 1e-4);
        // A deck rotated about Y still has its top at the same height.
        let rot = WalkSurface::new(
            Affine3A::from_rotation_translation(Quat::from_rotation_y(0.6), Vec3::X * 3.0),
            Vec3::new(-1.0, 0.0, -0.5),
            Vec3::new(1.0, 0.3, 0.5),
            SurfaceKind::Flat,
        );
        assert!((rot.top_at(3.0, 0.0).unwrap() - 0.3).abs() < 1e-5);
        // A tilted (lying) element is not walkable.
        let lying = WalkSurface::new(
            Affine3A::from_rotation_x(FRAC_PI_2),
            Vec3::splat(-1.0),
            Vec3::splat(1.0),
            SurfaceKind::Flat,
        );
        assert_eq!(lying.top_at(0.0, 0.0), None);
    }

    #[test]
    fn step_smoothing_converges_without_overshoot() {
        let mut h = 0.0;
        let mut prev = h;
        for _ in 0..120 {
            h = smooth_step(h, 1.0, 1.0 / 60.0);
            assert!(h >= prev && h <= 1.0);
            prev = h;
        }
        assert_eq!(h, 1.0);
        // Stepping down is smooth too and ends exactly on the target.
        let first = smooth_step(1.0, 0.0, 1.0 / 60.0);
        assert!(first < 1.0 && first > 0.7);
        let mut h = first;
        for _ in 0..200 {
            h = smooth_step(h, 0.0, 1.0 / 60.0);
        }
        assert_eq!(h, 0.0);
        // Zero time: no change.
        assert_eq!(smooth_step(0.3, 1.0, 0.0), 0.3);
    }

    #[test]
    fn surface_kinds() {
        assert_eq!(
            surface_kind("stage/deck/2000x1000/1000"),
            Some(SurfaceKind::Flat)
        );
        assert_eq!(
            surface_kind("stage/stairs/1000/800"),
            Some(SurfaceKind::Stairs)
        );
        assert_eq!(surface_kind("stage/railing/1000"), None);
        assert_eq!(surface_kind("truss/f34/4000"), None);
    }
}
