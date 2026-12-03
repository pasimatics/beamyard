//! Where the scene lives: a project file edited in memory, or the running
//! app reached over the live control protocol.

use crate::control_client::ControlClient;
use anyhow::{Context, anyhow, bail};
use by_core::control::{ControlMethod, ControlResult};
use by_core::project::{Project, ProjectSettings};
use by_core::{History, Scene, SceneCommand};
use std::path::PathBuf;

/// Project file backend: the project in memory with undo history.
#[derive(Debug)]
pub struct FileBackend {
    pub project: Project,
    pub history: History,
    /// File to save to; `None` until a path is given.
    pub path: Option<PathBuf>,
    /// Save after every change.
    pub autosave: bool,
    /// Unsaved changes.
    pub dirty: bool,
}

impl FileBackend {
    /// Opens `path` if it exists, otherwise starts a new project that will
    /// be saved there.
    pub fn open(path: Option<PathBuf>, autosave: bool) -> anyhow::Result<Self> {
        let project = match &path {
            Some(p) if p.exists() => {
                Project::load(p).with_context(|| format!("loading {}", p.display()))?
            }
            Some(p) => Project::new(
                p.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Untitled".into()),
            ),
            None => Project::default(),
        };
        Ok(Self {
            project,
            history: History::default(),
            path,
            autosave,
            dirty: false,
        })
    }

    fn after_change(&mut self) -> anyhow::Result<()> {
        self.dirty = true;
        if self.autosave && self.path.is_some() {
            self.save(None)?;
        }
        Ok(())
    }

    fn save(&mut self, path: Option<PathBuf>) -> anyhow::Result<String> {
        if let Some(p) = path {
            self.path = Some(p);
        }
        let Some(p) = &self.path else {
            bail!("no project path; pass `path` to save_project");
        };
        self.project
            .save(p)
            .with_context(|| format!("saving {}", p.display()))?;
        self.dirty = false;
        Ok(p.display().to_string())
    }
}

/// The scene backend.
#[derive(Debug)]
pub enum Backend {
    File(FileBackend),
    Live(ControlClient),
}

impl Backend {
    /// Short description for status messages.
    pub fn describe(&self) -> String {
        match self {
            Backend::File(f) => match &f.path {
                Some(p) => format!("project file {}", p.display()),
                None => "unsaved in-memory project".into(),
            },
            Backend::Live(c) => format!("live app at {}", c.url()),
        }
    }

    /// The current scene.
    pub async fn scene(&self) -> anyhow::Result<Scene> {
        match self {
            Backend::File(f) => Ok(f.project.scene.clone()),
            Backend::Live(c) => match c.request(ControlMethod::GetScene).await? {
                ControlResult::Scene { scene, .. } => Ok(scene),
                other => Err(anyhow!("unexpected answer {other:?}")),
            },
        }
    }

    /// Project settings (defaults in live mode).
    pub fn settings(&self) -> ProjectSettings {
        match self {
            Backend::File(f) => f.project.settings.clone(),
            Backend::Live(_) => ProjectSettings::default(),
        }
    }

    /// Executes a command as one undo step.
    pub async fn execute(&mut self, cmd: SceneCommand) -> anyhow::Result<()> {
        match self {
            Backend::File(f) => {
                f.history
                    .execute(&mut f.project.scene, cmd)
                    .map_err(|e| anyhow!("{e}"))?;
                f.after_change()
            }
            Backend::Live(c) => c
                .request(ControlMethod::Execute { command: cmd })
                .await
                .map(|_| ()),
        }
    }

    /// Undo; `false` if there was nothing to undo.
    pub async fn undo(&mut self) -> anyhow::Result<bool> {
        match self {
            Backend::File(f) => {
                let changed = f
                    .history
                    .undo(&mut f.project.scene)
                    .map_err(|e| anyhow!("{e}"))?;
                if changed {
                    f.after_change()?;
                }
                Ok(changed)
            }
            Backend::Live(c) => match c.request(ControlMethod::Undo).await? {
                ControlResult::UndoRedo { changed, .. } => Ok(changed),
                other => Err(anyhow!("unexpected answer {other:?}")),
            },
        }
    }

    /// Redo; `false` if there was nothing to redo.
    pub async fn redo(&mut self) -> anyhow::Result<bool> {
        match self {
            Backend::File(f) => {
                let changed = f
                    .history
                    .redo(&mut f.project.scene)
                    .map_err(|e| anyhow!("{e}"))?;
                if changed {
                    f.after_change()?;
                }
                Ok(changed)
            }
            Backend::Live(c) => match c.request(ControlMethod::Redo).await? {
                ControlResult::UndoRedo { changed, .. } => Ok(changed),
                other => Err(anyhow!("unexpected answer {other:?}")),
            },
        }
    }

    /// Starts a new empty project (clears undo history).
    pub async fn new_project(&mut self, name: String, path: Option<PathBuf>) -> anyhow::Result<()> {
        match self {
            Backend::File(f) => {
                f.project = Project::new(name);
                f.history = History::default();
                if path.is_some() {
                    f.path = path;
                }
                f.after_change()
            }
            Backend::Live(c) => c
                .request(ControlMethod::ReplaceScene {
                    scene: Scene::default(),
                })
                .await
                .map(|_| ()),
        }
    }

    /// Saves; returns the path written.
    pub async fn save(&mut self, path: Option<String>) -> anyhow::Result<String> {
        match self {
            Backend::File(f) => f.save(path.map(PathBuf::from)),
            Backend::Live(c) => match c.request(ControlMethod::SaveProject { path }).await? {
                ControlResult::Saved { path } => Ok(path),
                other => Err(anyhow!("unexpected answer {other:?}")),
            },
        }
    }
}
