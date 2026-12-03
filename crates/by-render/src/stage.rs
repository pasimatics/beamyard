//! Stage environment: floor, grid and base lighting.

use crate::RenderSettings;
use bevy::prelude::*;

/// Floor, 1 m grid, dark "show" ambience and an optional work light.
pub struct StagePlugin;

impl Plugin for StagePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(Color::srgb(0.012, 0.012, 0.016)))
            .insert_resource(GlobalAmbientLight {
                color: Color::srgb(0.6, 0.65, 0.8),
                brightness: 40.0,
                affects_lightmapped_meshes: true,
            })
            .add_systems(Startup, spawn_stage)
            .add_systems(Update, (draw_grid, toggle_work_light, apply_bloom));
    }
}

/// Marker for the floor plane.
#[derive(Component)]
pub struct StageFloor;

/// Marker for the directional work light.
#[derive(Component)]
pub struct WorkLight;

/// Half extent of the floor plane in meters.
pub const FLOOR_HALF_SIZE: f32 = 30.0;

fn spawn_stage(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Name::new("Floor"),
        StageFloor,
        Mesh3d(
            meshes.add(
                Plane3d::default()
                    .mesh()
                    .size(FLOOR_HALF_SIZE * 2.0, FLOOR_HALF_SIZE * 2.0),
            ),
        ),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.06, 0.06, 0.065),
            perceptual_roughness: 0.85,
            reflectance: 0.2,
            ..default()
        })),
        // Slightly below 0 so decks/grid standing at 0 don't z-fight.
        Transform::from_xyz(0.0, -0.002, 0.0),
    ));

    commands.spawn((
        Name::new("Work light"),
        WorkLight,
        DirectionalLight {
            color: Color::srgb(0.85, 0.88, 1.0),
            illuminance: 300.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(4.0, 10.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn toggle_work_light(
    settings: Res<RenderSettings>,
    mut q: Query<&mut Visibility, With<WorkLight>>,
) {
    if !settings.is_changed() {
        return;
    }
    for mut v in &mut q {
        *v = if settings.work_light {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}

fn draw_grid(settings: Res<RenderSettings>, mut gizmos: Gizmos) {
    if !settings.grid {
        return;
    }
    let cells = (FLOOR_HALF_SIZE * 2.0) as u32;
    gizmos
        .grid(
            Isometry3d::new(
                Vec3::new(0.0, 0.001, 0.0),
                Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            ),
            UVec2::splat(cells),
            Vec2::ONE,
            Color::srgba(0.35, 0.38, 0.45, 0.25),
        )
        .outer_edges();
    // Axes: core +X (red) and core +Y / upstage (green, Bevy -Z).
    gizmos.line(
        Vec3::new(0.0, 0.002, 0.0),
        Vec3::new(1.0, 0.002, 0.0),
        Color::srgb(0.9, 0.2, 0.2),
    );
    gizmos.line(
        Vec3::new(0.0, 0.002, 0.0),
        Vec3::new(0.0, 0.002, -1.0),
        Color::srgb(0.2, 0.9, 0.2),
    );
}

/// Applies [`RenderSettings::bloom`] to the main camera. The default is a
/// little below `Bloom::NATURAL` so full-intensity beams glow without
/// washing out the stage.
fn apply_bloom(
    settings: Res<RenderSettings>,
    mut q: Query<&mut bevy::post_process::bloom::Bloom, With<crate::camera::MainCamera>>,
) {
    for mut bloom in &mut q {
        if !(settings.is_changed() || bloom.is_added()) {
            continue;
        }
        let i = settings.bloom.clamp(0.0, 1.0);
        if bloom.intensity != i {
            bloom.intensity = i;
        }
    }
}
