//! Project files (`.byard`).
//!
//! For now a project is a single pretty-printed JSON document holding the
//! scene and a few settings. Packaging as a zip/MVR container may follow
//! later; [`Project::version`] allows migrating old files.
//!
//! Parsing works on strings/bytes so it is usable from WASM; the
//! [`Project::save`]/[`Project::load`] helpers are native only.

use crate::scene::Scene;
use serde::{Deserialize, Serialize};

/// Current project format version written by [`Project::to_json`].
pub const PROJECT_FORMAT_VERSION: u32 = 1;

/// Recommended file extension (without dot).
pub const PROJECT_EXTENSION: &str = "byard";

/// Project-wide settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectSettings {
    /// Height of the venue floor in world space (m). Objects below it are
    /// reported by rig validation.
    pub floor_z: f32,
    /// Snapping grid size used by the editor (m).
    pub grid_size: f32,
    /// Free-form notes (venue, show, author).
    pub notes: String,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            floor_z: 0.0,
            grid_size: 0.5,
            notes: String::new(),
        }
    }
}

/// A Beamyard project: scene plus metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// File format version, see [`PROJECT_FORMAT_VERSION`].
    pub version: u32,
    /// Display name of the project / show.
    pub name: String,
    pub scene: Scene,
    #[serde(default)]
    pub settings: ProjectSettings,
}

impl Default for Project {
    fn default() -> Self {
        Self::new("Untitled")
    }
}

/// Errors reading or writing a project.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("invalid project JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("project format version {found} is newer than supported version {supported}")]
    UnsupportedVersion { found: u32, supported: u32 },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl Project {
    /// An empty project with the given name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            version: PROJECT_FORMAT_VERSION,
            name: name.into(),
            scene: Scene::default(),
            settings: ProjectSettings::default(),
        }
    }

    /// Serializes as pretty JSON (the `.byard` format).
    pub fn to_json(&self) -> String {
        let mut p = self.clone();
        p.version = PROJECT_FORMAT_VERSION;
        serde_json::to_string_pretty(&p).expect("project serializes")
    }

    /// Parses a project from JSON bytes.
    pub fn from_json(bytes: &[u8]) -> Result<Self, ProjectError> {
        let p: Project = serde_json::from_slice(bytes)?;
        if p.version > PROJECT_FORMAT_VERSION {
            return Err(ProjectError::UnsupportedVersion {
                found: p.version,
                supported: PROJECT_FORMAT_VERSION,
            });
        }
        Ok(p)
    }

    /// Writes the project to `path` (atomically via a temporary file).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&self, path: impl AsRef<std::path::Path>) -> Result<(), ProjectError> {
        let path = path.as_ref();
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = std::path::PathBuf::from(tmp);
        std::fs::write(&tmp, self.to_json())?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Reads a project from `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, ProjectError> {
        Self::from_json(&std::fs::read(path)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{ObjectKind, Transform};
    use crate::{DmxAddress, ObjectId};
    use glam::Vec3;

    fn sample() -> Project {
        let mut p = Project::new("Test show");
        let g = p
            .scene
            .add("Front truss", ObjectKind::Group, Transform::default());
        let id = p.scene.add(
            "Spot 1",
            ObjectKind::Fixture {
                fixture_type: "generic/moving-spot".into(),
                mode: "Standard".into(),
                address: Some(DmxAddress::new(0, 1).unwrap()),
                fid: Some(101),
            },
            Transform::from_translation(Vec3::new(1.0, 0.0, 7.0)),
        );
        p.scene.get_mut(id).unwrap().parent = Some(g);
        p
    }

    #[test]
    fn json_roundtrip() {
        let p = sample();
        let json = p.to_json();
        let back = Project::from_json(json.as_bytes()).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn rejects_newer_version() {
        let mut v: serde_json::Value = serde_json::from_str(&sample().to_json()).unwrap();
        v["version"] = 999.into();
        let err = Project::from_json(v.to_string().as_bytes()).unwrap_err();
        assert!(matches!(
            err,
            ProjectError::UnsupportedVersion { found: 999, .. }
        ));
    }

    #[test]
    fn settings_default_when_missing() {
        let json = r#"{"version":1,"name":"x","scene":{"objects":[]},"settings":{"floor_z":-1.0}}"#;
        let p = Project::from_json(json.as_bytes()).unwrap();
        assert_eq!(p.settings.floor_z, -1.0);
        assert_eq!(p.settings.grid_size, 0.5);
        let _ = ObjectId::new();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn save_and_load_file() {
        let dir = std::env::temp_dir().join(format!("byard-test-{}", ObjectId::new().0));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("show.byard");
        let p = sample();
        p.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap(), p);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
