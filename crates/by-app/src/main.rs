//! Beamyard editor application (native + web).

#[cfg(not(target_arch = "wasm32"))]
mod control;
mod demo;
mod editing;
mod files;
mod net;
mod project;
mod tools;
mod ui;
mod user_fixtures;

use bevy::asset::AssetMetaCheck;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraOutputMode, ClearColorConfig};
use bevy::prelude::*;
use bevy::render::render_resource::BlendState;
use bevy_egui::{EguiGlobalSettings, EguiPlugin, EguiPrimaryContextPass, PrimaryEguiContext};
use by_core::History;
use by_render::fixture::FixtureProfiles;
use by_render::{BeamyardRenderPlugin, DmxSource, SceneResource};

/// Undo/redo history of the scene.
#[derive(Resource, Default)]
pub struct EditorHistory(pub History);

/// The built-in demo DMX generator (sine movement and color chase).
#[derive(Resource)]
pub struct DemoGenerator {
    pub enabled: bool,
    was_enabled: bool,
}

/// One-line status of the DMX input (receivers / bridge connection).
#[derive(Resource, Default)]
pub struct NetStatus(pub String);

fn main() {
    #[allow(unused_mut)]
    let mut profiles = FixtureProfiles::default();
    #[cfg(not(target_arch = "wasm32"))]
    demo::preload_generic_profiles(std::path::Path::new(&assets_dir()), &mut profiles);
    let demo_scene = if std::env::var("BEAMYARD_EMPTY").is_ok() {
        by_core::Scene::default()
    } else {
        demo::demo_scene(&profiles)
    };
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Beamyard".into(),
                    resolution: (1600, 900).into(),
                    canvas: Some("#beamyard-canvas".into()),
                    fit_canvas_to_parent: true,
                    prevent_default_event_handling: true,
                    ..default()
                }),
                ..default()
            })
            .set(AssetPlugin {
                file_path: assets_dir(),
                // No .meta files next to the assets (avoids 404s on the web).
                meta_check: AssetMetaCheck::Never,
                ..default()
            }),
    )
    .add_plugins(EguiPlugin::default())
    .insert_resource(EguiGlobalSettings {
        auto_create_primary_context: false,
        ..default()
    })
    .add_plugins(BeamyardRenderPlugin)
    .add_plugins(net::NetPlugin)
    .insert_resource(project::ProjectState::new("Demo", &demo_scene))
    .insert_resource(SceneResource(demo_scene))
    .insert_resource(profiles)
    .init_resource::<project::ProjectActions>()
    .init_resource::<project::StatusMessage>()
    .insert_resource(project::RecentFiles::load())
    .init_resource::<files::FileInbox>()
    .init_resource::<user_fixtures::UserFixtures>()
    .init_resource::<EditorHistory>()
    .init_resource::<ui::UiState>()
    .init_resource::<NetStatus>()
    .insert_resource(DemoGenerator {
        enabled: std::env::var("BEAMYARD_NO_DEMO").is_err(),
        was_enabled: false,
    })
    .add_systems(Startup, (spawn_ui_camera, open_startup_file))
    .add_systems(EguiPrimaryContextPass, ui::ui_system)
    .add_systems(
        Update,
        (
            run_demo_generator,
            (
                project::process_project,
                project::track_dirty,
                project::autosave,
            )
                .chain(),
            user_fixtures::rebuild_registered.before(by_render::RenderSet::SceneSync),
            (editing::apply_transform_commits, editing::apply_placements)
                .after(by_render::gizmo::GizmoSystems),
            select_on_startup,
        ),
    );
    #[cfg(not(target_arch = "wasm32"))]
    app.add_systems(PreStartup, user_fixtures::load_user_library);
    #[cfg(not(target_arch = "wasm32"))]
    app.add_plugins(control::ControlPlugin);
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(path) = std::env::var("BEAMYARD_SCREENSHOT") {
        app.insert_resource(screenshot::ScreenshotRequest(path.into()))
            .add_systems(Update, screenshot::take_screenshot);
    }
    app.run();
}

/// Asset root: `$BEAMYARD_ASSETS`, `./assets`, `assets/` next to the executable
/// or the workspace `assets/`
/// (when run via cargo). On the web: `assets` relative to the page.
fn assets_dir() -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Ok(dir) = std::env::var("BEAMYARD_ASSETS") {
            return dir;
        }
        if std::path::Path::new("assets/library").is_dir() {
            return std::env::current_dir()
                .map(|d| d.join("assets").to_string_lossy().into_owned())
                .unwrap_or_else(|_| "assets".into());
        }
        // Installed / unzipped builds ship `assets/` next to the executable.
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|p| p.join("assets")))
            .filter(|dir| dir.join("library").is_dir())
        {
            return dir.to_string_lossy().into_owned();
        }
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets").into()
    }
    #[cfg(target_arch = "wasm32")]
    {
        "assets".into()
    }
}

/// Opens a file given on the command line (native): `beamyard show.byard`
/// (also `.mvr` / `.gdtf`).
fn open_startup_file(mut actions: ResMut<project::ProjectActions>) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(path) = std::env::args_os().nth(1) {
        actions
            .0
            .push(project::ProjectAction::OpenPath(std::path::PathBuf::from(
                path,
            )));
    }
    #[cfg(target_arch = "wasm32")]
    let _ = &mut actions;
}

/// Name of an object to select at startup: `BEAMYARD_SELECT=<name>`
/// natively, `?select=<name>` on the web (used for screenshots / demos).
fn startup_selection() -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var("BEAMYARD_SELECT").ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let search = web_sys::window()?.location().search().ok()?;
        let q = search.trim_start_matches('?');
        q.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == "select").then(|| {
                js_sys::decode_uri_component(&v.replace('+', " "))
                    .ok()
                    .and_then(|s| s.as_string())
                    .unwrap_or_else(|| v.to_string())
            })
        })
    }
}

fn select_on_startup(
    scene: Res<SceneResource>,
    mut selection: ResMut<by_render::Selection>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    *done = true;
    if let Some(name) = startup_selection() {
        let ids: Vec<_> = scene
            .0
            .objects
            .iter()
            .filter(|o| o.name == name)
            .map(|o| o.id)
            .collect();
        selection.set_many(ids);
    }
}

/// Separate camera for egui so the 3D camera can use a viewport between
/// the panels (see bevy_egui's `side_panel` example).
fn spawn_ui_camera(mut commands: Commands) {
    commands.spawn((
        Name::new("UI camera"),
        PrimaryEguiContext,
        Camera2d,
        RenderLayers::none(),
        Camera {
            order: 1,
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..default()
        },
    ));
}

fn run_demo_generator(
    mut demo: ResMut<DemoGenerator>,
    scene: Res<SceneResource>,
    profiles: Res<FixtureProfiles>,
    dmx: Res<DmxSource>,
    time: Res<Time>,
) {
    if demo.enabled {
        #[cfg(not(target_arch = "wasm32"))]
        let now = by_dmx::monotonic_now();
        #[cfg(target_arch = "wasm32")]
        let now = time.elapsed();
        demo::generate(&scene.0, &profiles, &dmx.0, time.elapsed_secs(), now);
    } else if demo.was_enabled {
        demo::stop(&dmx.0);
    }
    demo.was_enabled = demo.enabled;
}

#[cfg(not(target_arch = "wasm32"))]
mod screenshot {
    use bevy::prelude::*;
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};
    use std::path::PathBuf;

    /// `BEAMYARD_SCREENSHOT=<file.png>`: save a screenshot after a few
    /// seconds and exit (used for headless verification).
    #[derive(Resource)]
    pub struct ScreenshotRequest(pub PathBuf);

    pub fn take_screenshot(
        mut commands: Commands,
        req: Res<ScreenshotRequest>,
        time: Res<Time>,
        mut frames: Local<u32>,
        mut exit: MessageWriter<AppExit>,
    ) {
        *frames += 1;
        let t = time.elapsed_secs();
        if *frames == 1 {
            info!("screenshot will be saved to {}", req.0.display());
        }
        if t > 4.0 && *frames < 100_000 {
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(req.0.clone()));
            *frames = 100_000;
        }
        if *frames >= 100_000 {
            *frames += 1;
            if *frames > 100_030 {
                exit.write(AppExit::Success);
            }
        }
    }
}
