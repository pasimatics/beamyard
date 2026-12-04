//! Bevy rendering of scenes, fixtures and beams.
//!
//! [`BeamyardRenderPlugin`] bundles everything needed to show a
//! [`by_core::Scene`] in 3D:
//!
//! - [`stage::StagePlugin`]: floor, 1 m grid, dark "show" lighting
//! - [`camera::OrbitCameraPlugin`]: MA-like orbit/pan/zoom camera, `F` frames the selection,
//!   `V` toggles the first-person [`walk`] camera
//! - [`scene_sync::SceneSyncPlugin`]: spawns/updates/despawns entities from the [`SceneResource`]
//! - [`fixture::FixturePlugin`]: DMX → fixture state → yoke/head pose (bodies
//!   from the GDTF models' glTF/3DS meshes, see [`model`])
//! - [`beam::BeamPlugin`]: volumetric beams, gobo projection and spot lights
//! - [`look_override::LookOverridePlugin`] (added by the beam plugin): forced test looks (`?haze=0.6&gobo=3` / `BEAMYARD_LOOK`)
//! - [`picking::PickingPlugin`]: click-to-select in the viewport (Shift/Ctrl adds)
//! - [`gizmo::GizmoPlugin`]: move/rotate gizmos, grid and connector snapping, placement
//!
//! The scene itself lives in core coordinates (Z-up); all conversion to
//! Bevy's Y-up happens in [`coords`].
//!
//! The application owns the data: it inserts/changes [`SceneResource`],
//! feeds DMX into the [`DmxSource`] store and sets [`ViewportInput`] when its
//! UI wants the mouse/keyboard.

pub mod beam;
pub mod beam_material;
pub mod camera;
pub mod coords;
pub mod fixture;
pub mod gizmo;
pub mod gobo;
pub mod integration;
pub mod library;
pub mod look_override;
pub mod model;
pub mod picking;
pub mod projection;
pub mod scene_sync;
pub mod selection;
pub mod snap;
pub mod stage;
pub mod walk;

pub use bevy;

use bevy::prelude::*;
use by_core::{ObjectId, Scene};
use by_dmx::DmxStore;

/// The scene being shown. Change it (e.g. via `by_core::History::execute`)
/// and the renderer re-syncs its entities.
#[derive(Resource, Debug, Default, Clone)]
pub struct SceneResource(pub Scene);

/// The DMX store fixtures read from (cheap to clone; shared with receivers).
#[derive(Resource, Debug, Default, Clone)]
pub struct DmxSource(pub DmxStore);

pub use selection::{HiddenObjects, Selection};

/// Whether the 3D viewport may react to input. The application sets these
/// when its UI (egui) consumes the pointer or keyboard.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct ViewportInput {
    pub pointer_blocked: bool,
    pub keyboard_blocked: bool,
}

/// Global render settings.
#[derive(Resource, Debug, Clone)]
pub struct RenderSettings {
    /// Draw beam cones.
    pub beams: bool,
    /// Multiplier for beam cone brightness.
    pub beam_opacity: f32,
    /// Haze density 0..=1. Drives the volumetric beams (`0` = haze off →
    /// faint, cheap beams).
    pub haze: f32,
    /// Beam rendering quality.
    pub beam_quality: BeamQuality,
    /// Ray-march steps per pixel for volumetric beams (1..=64).
    pub beam_steps: u32,
    /// Beyond this camera distance (m) beams use a quarter of the steps.
    pub beam_lod_distance: f32,
    /// Project gobos/prisms/color splits onto the stage surfaces.
    pub gobo_projection: bool,
    /// Bloom intensity of the main camera (0 = off).
    pub bloom: f32,
    /// Maximum number of fixture spot lights that cast shadows.
    pub max_shadow_casters: usize,
    /// Spot lights per fixture for floor/stage illumination.
    pub spot_lights: bool,
    /// Dim work light (directional) so the rig is visible without DMX.
    pub work_light: bool,
    /// Maximum beam length in meters (beams also stop at the floor).
    pub max_beam_length: f32,
    /// Draw the 1 m floor grid.
    pub grid: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            beams: true,
            beam_opacity: 1.0,
            haze: 0.3,
            beam_quality: BeamQuality::Volumetric,
            beam_steps: 16,
            beam_lod_distance: 40.0,
            gobo_projection: true,
            bloom: 0.12,
            max_shadow_casters: 4,
            spot_lights: true,
            work_light: true,
            max_beam_length: 30.0,
            grid: true,
        }
    }
}

/// How beams are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BeamQuality {
    /// One analytic sample per pixel: cheap, no haze texture.
    Simple,
    /// Ray-marched in-scattering with haze noise and gobo "tubes".
    #[default]
    Volumetric,
}

/// Bundles all Beamyard rendering plugins.
#[derive(Default)]
pub struct BeamyardRenderPlugin;

impl Plugin for BeamyardRenderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SceneResource>()
            .init_resource::<DmxSource>()
            .init_resource::<Selection>()
            .init_resource::<ViewportInput>()
            .init_resource::<RenderSettings>()
            .add_plugins((
                stage::StagePlugin,
                camera::OrbitCameraPlugin,
                library::LibraryPlugin,
                scene_sync::SceneSyncPlugin,
                fixture::FixturePlugin,
                beam::BeamPlugin,
                picking::PickingPlugin,
                gizmo::GizmoPlugin,
            ))
            .init_resource::<HiddenObjects>()
            .add_systems(Update, selection::apply_hidden.after(RenderSet::SceneSync));
    }
}

/// Marks the root entity of a scene object.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneObjectRef(pub ObjectId);

/// Local-space bounds (Bevy axes) of a scene object's geometry, used for
/// picking, selection outlines and camera framing.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ObjectBounds {
    pub min: Vec3,
    pub max: Vec3,
}

impl ObjectBounds {
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }
}

/// System sets for ordering against the renderer.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum RenderSet {
    /// Scene → entities.
    SceneSync,
    /// DMX → fixture state.
    EvaluateFixtures,
    /// Fixture state → transforms, beams, lights.
    ApplyFixtures,
}
