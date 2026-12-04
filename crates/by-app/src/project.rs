//! Project files (`.byard`): new / open / save / save as, recent files,
//! autosave, dirty flag in the window title, MVR and GDTF import.
//!
//! The UI queues [`ProjectAction`]s; [`process_project`] runs them and
//! handles the results of file dialogs from the [`FileInbox`].

use crate::EditorHistory;
use crate::files::{self, FileEvent, FileInbox, FileKind};
use crate::user_fixtures::UserFixtures;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use by_core::project::{Project, ProjectSettings};
use by_core::{History, Scene};
use by_render::fixture::FixtureProfiles;
use by_render::gizmo::{Placement, TransformGizmo};
use by_render::library::LibraryCatalog;
use by_render::model::MeshResources;
use by_render::{HiddenObjects, SceneResource, Selection};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Autosave interval (seconds) while the project has unsaved changes.
pub const AUTOSAVE_INTERVAL: f32 = 60.0;

/// Maximum number of recent files.
pub const MAX_RECENT: usize = 10;

/// The open project (everything but the scene, which lives in
/// [`SceneResource`]).
#[derive(Resource, Debug, Clone)]
pub struct ProjectState {
    pub name: String,
    /// File the project was loaded from / saved to (native).
    pub path: Option<PathBuf>,
    pub settings: ProjectSettings,
    /// Binary project resources (mesh files of `ObjectKind::Mesh`
    /// objects); mirrored into the renderer's [`MeshResources`].
    pub resources: BTreeMap<String, Vec<u8>>,
    /// Scene as last saved / loaded (for the dirty flag).
    saved_scene: Scene,
    /// Set by changes that do not show in the scene comparison (e.g. a
    /// `replace_scene` from a control client, imports).
    pub forced_dirty: bool,
    dirty: bool,
}

impl ProjectState {
    /// A clean state for `scene`.
    pub fn new(name: impl Into<String>, scene: &Scene) -> Self {
        Self {
            name: name.into(),
            path: None,
            settings: ProjectSettings::default(),
            resources: BTreeMap::new(),
            saved_scene: scene.clone(),
            forced_dirty: false,
            dirty: false,
        }
    }

    /// Unsaved changes?
    pub fn is_dirty(&self) -> bool {
        self.dirty || self.forced_dirty
    }

    /// Marks `scene` as the saved state.
    pub fn mark_saved(&mut self, scene: &Scene) {
        self.saved_scene = scene.clone();
        self.forced_dirty = false;
        self.dirty = false;
    }

    /// Recomputes the dirty flag after a scene change.
    pub fn update_dirty(&mut self, scene: &Scene) {
        self.dirty = *scene != self.saved_scene;
    }

    /// The project as written to disk.
    pub fn to_project(&self, scene: &Scene, gizmo: &TransformGizmo) -> Project {
        let mut p = Project::new(self.name.clone());
        p.scene = scene.clone();
        p.settings = self.settings.clone();
        p.settings.grid_size = gizmo.grid_step;
        p.resources = self.resources.clone();
        p
    }

    /// Default file name (`<name>.byard`).
    pub fn file_name(&self) -> String {
        let base: String = self
            .name
            .chars()
            .map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c })
            .collect();
        format!(
            "{}.{}",
            if base.trim().is_empty() {
                "project"
            } else {
                base.trim()
            },
            by_core::project::PROJECT_EXTENSION
        )
    }

    /// Window title: `name* — Beamyard`.
    pub fn title(&self) -> String {
        format!(
            "{}{} — Beamyard",
            self.name,
            if self.is_dirty() { "*" } else { "" }
        )
    }
}

/// Saves the project to `path` (native) and marks it clean.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_to(
    state: &mut ProjectState,
    scene: &Scene,
    gizmo: &TransformGizmo,
    path: PathBuf,
) -> Result<PathBuf, String> {
    state
        .to_project(scene, gizmo)
        .save(&path)
        .map_err(|e| format!("could not save {}: {e}", path.display()))?;
    state.path = Some(path.clone());
    state.mark_saved(scene);
    Ok(path)
}

/// Something the user asked for in the File menu.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectAction {
    New,
    Open,
    /// Open a known path (recent files, command line).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    OpenPath(PathBuf),
    Save,
    SaveAs,
    ImportMvr,
    ImportGdtf,
    RecoverAutosave,
}

/// Queue of [`ProjectAction`]s (filled by the UI).
#[derive(Resource, Debug, Default)]
pub struct ProjectActions(pub Vec<ProjectAction>);

/// One-line message for the status bar.
#[derive(Resource, Debug, Default)]
pub struct StatusMessage(pub String);

impl StatusMessage {
    pub fn set(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        info!("{msg}");
        self.0 = msg;
    }
}

/// Recently used project files (native, persisted in the data dir).
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct RecentFiles(pub Vec<PathBuf>);

impl RecentFiles {
    /// Moves `path` to the front.
    pub fn push(&mut self, path: PathBuf) {
        self.0.retain(|p| *p != path);
        self.0.insert(0, path);
        self.0.truncate(MAX_RECENT);
        self.persist();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn file() -> Option<PathBuf> {
        data_dir().map(|d| d.join("recent.json"))
    }

    /// Loads the list (native; empty on the web).
    pub fn load() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(f) = Self::file()
            && let Ok(bytes) = std::fs::read(f)
            && let Ok(list) = serde_json::from_slice::<Vec<PathBuf>>(&bytes)
        {
            return Self(list);
        }
        Self::default()
    }

    fn persist(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(f) = Self::file() {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(json) = serde_json::to_vec_pretty(&self.0) {
                let _ = std::fs::write(f, json);
            }
        }
    }
}

/// Per-user data directory (`…/beamyard`), native only.
#[cfg(not(target_arch = "wasm32"))]
pub fn data_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(d) = env("BEAMYARD_DATA_DIR") {
        return Some(d);
    }
    let base = if cfg!(target_os = "windows") {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local").join("share")))
    };
    base.map(|b| b.join("beamyard"))
}

/// Native autosave file.
#[cfg(not(target_arch = "wasm32"))]
pub fn autosave_path() -> PathBuf {
    std::env::temp_dir().join("beamyard-autosave.byard")
}

#[cfg(target_arch = "wasm32")]
const AUTOSAVE_KEY: &str = "beamyard-autosave";

/// Whether an autosave exists to recover.
pub fn autosave_exists() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        autosave_path().is_file()
    }
    #[cfg(target_arch = "wasm32")]
    {
        files::local_storage()
            .and_then(|s| s.get_item(AUTOSAVE_KEY).ok().flatten())
            .is_some()
    }
}

fn read_autosave() -> Option<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::read(autosave_path()).ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        files::local_storage()
            .and_then(|s| s.get_item(AUTOSAVE_KEY).ok().flatten())
            .map(String::into_bytes)
    }
}

fn write_autosave(json: &str) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::fs::write(autosave_path(), json).map_err(|e| e.to_string())
    }
    #[cfg(target_arch = "wasm32")]
    {
        files::local_storage()
            .ok_or_else(|| "no local storage".to_string())?
            .set_item(AUTOSAVE_KEY, json)
            .map_err(|e| format!("{e:?}"))
    }
}

/// Everything project actions touch.
#[derive(bevy::ecs::system::SystemParam)]
pub struct ProjectCtx<'w> {
    pub state: ResMut<'w, ProjectState>,
    pub scene: ResMut<'w, SceneResource>,
    pub history: ResMut<'w, EditorHistory>,
    pub selection: ResMut<'w, Selection>,
    pub hidden: ResMut<'w, HiddenObjects>,
    pub placement: ResMut<'w, Placement>,
    pub gizmo: ResMut<'w, TransformGizmo>,
    pub profiles: ResMut<'w, FixtureProfiles>,
    pub user: ResMut<'w, UserFixtures>,
    pub catalog: Res<'w, LibraryCatalog>,
    pub recent: ResMut<'w, RecentFiles>,
    pub status: ResMut<'w, StatusMessage>,
    pub inbox: Res<'w, FileInbox>,
    pub mesh_resources: ResMut<'w, MeshResources>,
}

impl ProjectCtx<'_> {
    /// Replaces the scene and resets history, selection and visibility.
    fn replace(&mut self, scene: Scene) {
        self.placement.object = None;
        self.scene.0 = scene;
        self.history.0 = History::default();
        self.selection.clear();
        self.hidden.0.clear();
    }

    fn new_project(&mut self) {
        self.replace(Scene::default());
        *self.state = ProjectState::new("Untitled", &self.scene.0);
        self.mesh_resources.set(BTreeMap::new());
        self.status.set("new project");
    }

    fn open_bytes(&mut self, name: &str, path: Option<PathBuf>, bytes: &[u8]) {
        match Project::from_json(bytes) {
            Ok(p) => {
                self.replace(p.scene);
                self.mesh_resources.set(p.resources.clone());
                let mut st = ProjectState::new(p.name, &self.scene.0);
                st.resources = p.resources;
                if p.settings.grid_size > 0.0 {
                    self.gizmo.grid_step = p.settings.grid_size;
                }
                st.settings = p.settings;
                st.path = path.clone();
                *self.state = st;
                if let Some(path) = path {
                    self.recent.push(path);
                }
                self.status.set(format!(
                    "opened {name} ({} objects)",
                    self.scene.0.objects.len()
                ));
            }
            Err(e) => self.status.set(format!("could not open {name}: {e}")),
        }
    }

    fn import_mvr(&mut self, name: &str, bytes: &[u8]) {
        let mvr = match by_gdtf::mvr::MvrScene::from_bytes(bytes) {
            Ok(m) => m,
            Err(e) => {
                self.status.set(format!("could not read MVR {name}: {e}"));
                return;
            }
        };
        let import = by_builder::mvr_import::import_mvr(&mvr, &self.catalog.0);
        let mut warnings = import.warnings.clone();
        for ft in &import.fixture_types {
            let Some(gdtf) = &ft.gdtf else { continue };
            match self
                .user
                .register(&mut self.profiles, &ft.spec, Some(&ft.id), gdtf)
            {
                Ok(_) =>
                {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Err(e) = crate::user_fixtures::store_in_library(&ft.id, gdtf) {
                        warnings.push(format!("could not store {}: {e}", ft.id));
                    }
                }
                Err(e) => warnings.push(e),
            }
        }
        for w in &warnings {
            warn!("MVR import: {w}");
        }
        let summary = import.summary();
        self.replace(import.scene);
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
        *self.state = ProjectState::new(stem, &Scene::default());
        self.mesh_resources.set(import.resources.clone());
        self.state.resources = import.resources;
        self.state.forced_dirty = true;
        self.state.update_dirty(&self.scene.0);
        self.status.set(format!(
            "imported {name}: {summary}{}",
            warnings
                .first()
                .map(|w| format!(" — {w}"))
                .unwrap_or_default()
        ));
    }

    fn import_gdtf(&mut self, name: &str, bytes: &[u8]) {
        match self.user.register(&mut self.profiles, name, None, bytes) {
            Ok(id) => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Err(e) = crate::user_fixtures::store_in_library(&id, bytes) {
                    warn!("could not store {id} in the user library: {e}");
                }
                self.status.set(format!(
                    "registered fixture type {id} (see Library → Fixtures)"
                ));
            }
            Err(e) => self.status.set(format!("could not import GDTF: {e}")),
        }
    }

    fn save(&mut self, save_as: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        match (&self.state.path, save_as) {
            (Some(path), false) => {
                let path = path.clone();
                self.save_path(path);
            }
            _ => files::pick_save(&self.inbox, FileKind::Project, &self.state.file_name()),
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = save_as;
            let json = self.state.to_project(&self.scene.0, &self.gizmo).to_json();
            let name = self.state.file_name();
            match files::download(&name, json.as_bytes(), "application/json") {
                Ok(()) => {
                    self.state.mark_saved(&self.scene.0);
                    self.status.set(format!("downloaded {name}"));
                }
                Err(e) => self.status.set(format!("download failed: {e}")),
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_path(&mut self, path: PathBuf) {
        if self.state.path.is_none()
            && let Some(stem) = path.file_stem()
            && self.state.name == "Untitled"
        {
            self.state.name = stem.to_string_lossy().into_owned();
        }
        match save_to(&mut self.state, &self.scene.0, &self.gizmo, path) {
            Ok(p) => {
                self.status.set(format!("saved {}", p.display()));
                self.recent.push(p);
            }
            Err(e) => self.status.set(e),
        }
    }
}

/// Runs queued actions and file dialog results.
pub fn process_project(mut actions: ResMut<ProjectActions>, mut ctx: ProjectCtx) {
    for action in std::mem::take(&mut actions.0) {
        match action {
            ProjectAction::New => ctx.new_project(),
            ProjectAction::Open => files::pick_open(&ctx.inbox, FileKind::Project),
            ProjectAction::OpenPath(path) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let kind = match path
                        .extension()
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                        .as_deref()
                    {
                        Some("mvr") => FileKind::Mvr,
                        Some("gdtf") => FileKind::Gdtf,
                        _ => FileKind::Project,
                    };
                    ctx.inbox.push(files::read_file(kind, &path));
                }
                #[cfg(target_arch = "wasm32")]
                let _ = path;
            }
            ProjectAction::Save => ctx.save(false),
            ProjectAction::SaveAs => ctx.save(true),
            ProjectAction::ImportMvr => files::pick_open(&ctx.inbox, FileKind::Mvr),
            ProjectAction::ImportGdtf => files::pick_open(&ctx.inbox, FileKind::Gdtf),
            ProjectAction::RecoverAutosave => match read_autosave() {
                Some(bytes) => {
                    ctx.open_bytes("autosave", None, &bytes);
                    ctx.state.forced_dirty = true;
                }
                None => ctx.status.set("no autosave found"),
            },
        }
    }
    for ev in ctx.inbox.drain() {
        match ev {
            FileEvent::Opened {
                kind,
                name,
                path,
                bytes,
            } => match kind {
                FileKind::Project => ctx.open_bytes(&name, path, &bytes),
                FileKind::Mvr => ctx.import_mvr(&name, &bytes),
                FileKind::Gdtf => ctx.import_gdtf(&name, &bytes),
            },
            FileEvent::SavePath(path) => {
                #[cfg(not(target_arch = "wasm32"))]
                ctx.save_path(path);
                #[cfg(target_arch = "wasm32")]
                let _ = path;
            }
            FileEvent::Error(e) => ctx.status.set(e),
        }
    }
}

/// Keeps the dirty flag and the window title up to date.
pub fn track_dirty(
    scene: Res<SceneResource>,
    mut state: ResMut<ProjectState>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    if scene.is_changed() {
        let before = state.dirty;
        state.update_dirty(&scene.0);
        if before != state.dirty {
            state.set_changed();
        }
    }
    if state.is_changed() {
        let title = state.title();
        if window.title != title {
            window.title = title.clone();
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            doc.set_title(&title);
        }
    }
}

/// Writes the autosave every [`AUTOSAVE_INTERVAL`] seconds while dirty.
pub fn autosave(
    time: Res<Time>,
    scene: Res<SceneResource>,
    state: Res<ProjectState>,
    gizmo: Res<TransformGizmo>,
    mut last: Local<f32>,
    mut saved_scene: Local<Option<Scene>>,
) {
    let now = time.elapsed_secs();
    if now - *last < AUTOSAVE_INTERVAL {
        return;
    }
    *last = now;
    if !state.is_dirty() || saved_scene.as_ref() == Some(&scene.0) {
        return;
    }
    let json = state.to_project(&scene.0, &gizmo).to_json();
    match write_autosave(&json) {
        Ok(()) => *saved_scene = Some(scene.0.clone()),
        Err(e) => warn!("autosave failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::{ObjectKind, Transform};

    #[test]
    fn dirty_tracking_and_title() {
        let mut scene = Scene::default();
        let mut st = ProjectState::new("Show", &scene);
        assert!(!st.is_dirty());
        assert_eq!(st.title(), "Show — Beamyard");
        scene.add("x", ObjectKind::Group, Transform::default());
        st.update_dirty(&scene);
        assert!(st.is_dirty());
        assert_eq!(st.title(), "Show* — Beamyard");
        st.mark_saved(&scene);
        assert!(!st.is_dirty());
        st.forced_dirty = true;
        assert!(st.is_dirty());
        assert_eq!(st.file_name(), "Show.byard");
        st.name = "a/b".into();
        assert_eq!(st.file_name(), "a_b.byard");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn save_marks_clean() {
        let mut scene = Scene::default();
        scene.add("x", ObjectKind::Group, Transform::default());
        let mut st = ProjectState::new("Show", &Scene::default());
        st.resources.insert("mvr/a.glb".into(), vec![1, 2, 3]);
        st.update_dirty(&scene);
        assert!(st.is_dirty());
        let path =
            std::env::temp_dir().join(format!("by-app-test-{}.byard", by_core::ObjectId::new().0));
        let gizmo = TransformGizmo {
            grid_step: 1.0,
            ..Default::default()
        };
        save_to(&mut st, &scene, &gizmo, path.clone()).unwrap();
        assert!(!st.is_dirty());
        assert_eq!(st.path.as_ref(), Some(&path));
        let p = Project::load(&path).unwrap();
        assert_eq!(p.scene, scene);
        assert_eq!(p.settings.grid_size, 1.0);
        assert_eq!(p.resources["mvr/a.glb"], vec![1, 2, 3]);
        std::fs::remove_file(path).unwrap();
    }
}
