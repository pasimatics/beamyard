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
            startup_view,
            startup_walk,
        ),
    );
    #[cfg(target_arch = "wasm32")]
    app.add_systems(Startup, open_startup_url);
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

/// A startup test hook: `BEAMYARD_<KEY>` natively, `?<key>=<value>` on the
/// web.
fn startup_param(key: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var(format!("BEAMYARD_{}", key.to_ascii_uppercase())).ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let search = web_sys::window()?.location().search().ok()?;
        let q = search.trim_start_matches('?');
        q.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == key).then(|| {
                js_sys::decode_uri_component(&v.replace('+', " "))
                    .ok()
                    .and_then(|s| s.as_string())
                    .unwrap_or_else(|| v.to_string())
            })
        })
    }
}

/// Name of an object to select at startup: `BEAMYARD_SELECT=<name>`
/// natively, `?select=<name>` on the web (used for screenshots / demos).
/// Several names can be given separated by `|`.
fn startup_selection() -> Option<String> {
    startup_param("select")
}

/// Startup camera hooks (screenshots / demos): `frame=1` frames the
/// selection (repeatedly during the first seconds, while fixture models
/// load; `frame=clear` deselects afterwards), `orbit=<yaw>,<pitch>[,<zoom>]`
/// (degrees, distance factor) sets the view direction.
fn startup_view(
    time: Res<Time<Real>>,
    mut request: ResMut<by_render::camera::FrameRequest>,
    mut cams: Query<&mut by_render::camera::OrbitCamera>,
    mut selection: ResMut<by_render::Selection>,
    mut params: Local<Option<(bool, Option<[f32; 3]>)>>,
    mut cleared: Local<bool>,
) {
    let (frame, orbit) = *params.get_or_insert_with(|| {
        let orbit = startup_param("orbit").map(|v| {
            let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            [
                n.first().copied().unwrap_or(20.0),
                n.get(1).copied().unwrap_or(18.0),
                n.get(2).copied().unwrap_or(1.0),
            ]
        });
        (startup_param("frame").is_some(), orbit)
    });
    if time.elapsed_secs() > 25.0 || (!frame && orbit.is_none()) {
        if frame && !*cleared && startup_param("frame").as_deref() == Some("clear") {
            selection.clear();
            *cleared = true;
        }
        return;
    }
    if frame {
        request.requested = true;
        request.distance_factor = orbit.map_or(1.0, |o| o[2]);
    }
    if let Some([yaw, pitch, _]) = orbit {
        for mut cam in &mut cams {
            cam.yaw = yaw.to_radians();
            cam.pitch = pitch.to_radians();
        }
    }
}

/// Parses `x,y,z,yaw,pitch` (core meters / degrees; yaw and pitch
/// default to 0) into a Bevy eye position and radians.
fn parse_walk_pose(v: &str) -> Option<(Vec3, f32, f32)> {
    let n: Vec<f32> = v
        .split(',')
        .map(|x| x.trim().parse().ok())
        .collect::<Option<_>>()?;
    if n.len() < 3 {
        return None;
    }
    let eye = by_render::coords::vec_to_bevy(Vec3::new(n[0], n[1], n[2]));
    let deg = |i: usize| n.get(i).copied().unwrap_or(0.0).to_radians();
    Some((eye, deg(3), deg(4)))
}

/// Startup hook `walk=<x>,<y>,<z>,<yaw>,<pitch>`: start in walk mode with
/// the eye at core position `(x, y, z)` (meters, Z-up), heading `yaw`
/// (degrees, 0 = looking upstage along +Y, counter-clockwise positive) and
/// `pitch` (degrees, positive looks up). The feet start at `z − 1.70` and
/// settle on the floor / stage below.
fn startup_walk(mut walk: ResMut<by_render::walk::WalkCamera>, mut done: Local<bool>) {
    if std::mem::replace(&mut *done, true) {
        return;
    }
    if let Some((eye, yaw, pitch)) = startup_param("walk").as_deref().and_then(parse_walk_pose) {
        walk.start_at(eye, yaw, pitch);
    }
}

/// Web test hook `?open=<url>`: fetch a `.byard` / `.mvr` / `.gdtf` file
/// (relative to the page) and open it like a picked file.
#[cfg(target_arch = "wasm32")]
fn open_startup_url(inbox: Res<files::FileInbox>) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let Some(url) = startup_param("open") else {
        return;
    };
    let lower = url.to_ascii_lowercase();
    let kind = if lower.ends_with(".mvr") {
        files::FileKind::Mvr
    } else if lower.ends_with(".gdtf") {
        files::FileKind::Gdtf
    } else {
        files::FileKind::Project
    };
    let Ok(xhr) = web_sys::XmlHttpRequest::new() else {
        return;
    };
    if xhr.open("GET", &url).is_err() {
        return;
    }
    xhr.set_response_type(web_sys::XmlHttpRequestResponseType::Arraybuffer);
    let inbox = inbox.clone();
    let xhr2 = xhr.clone();
    let name = url.rsplit('/').next().unwrap_or(&url).to_string();
    let onload = Closure::<dyn FnMut()>::new(move || match (xhr2.status(), xhr2.response()) {
        (Ok(200), Ok(body)) => inbox.push(files::FileEvent::Opened {
            kind,
            name: name.clone(),
            path: None,
            bytes: js_sys::Uint8Array::new(&body).to_vec(),
        }),
        (status, _) => inbox.push(files::FileEvent::Error(format!(
            "could not fetch {name}: {status:?}"
        ))),
    });
    xhr.set_onload(Some(onload.as_ref().unchecked_ref()));
    onload.forget();
    let _ = xhr.send();
}

fn select_on_startup(
    time: Res<Time<Real>>,
    scene: Res<SceneResource>,
    mut selection: ResMut<by_render::Selection>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    let Some(name) = startup_selection() else {
        *done = true;
        return;
    };
    let ids: Vec<_> = scene
        .0
        .objects
        .iter()
        .filter(|o| name.split('|').any(|n| n == o.name))
        .map(|o| o.id)
        .collect();
    // Retry for a while: a file opened at startup (`?open=`) arrives later.
    if !ids.is_empty() || time.elapsed_secs() > 25.0 {
        *done = true;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_walk_pose() {
        let (eye, yaw, pitch) = parse_walk_pose("1, -10, 1.7, 90, 10").unwrap();
        assert!(eye.distance(Vec3::new(1.0, 1.7, 10.0)) < 1e-6);
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((pitch - 10f32.to_radians()).abs() < 1e-6);
        assert_eq!(parse_walk_pose("1,2,3").map(|p| p.1), Some(0.0));
        assert!(parse_walk_pose("1,2").is_none());
        assert!(parse_walk_pose("a,b,c").is_none());
    }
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
