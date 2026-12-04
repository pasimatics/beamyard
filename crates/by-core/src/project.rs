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
use std::collections::BTreeMap;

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
    /// Binary resources referenced by the scene, keyed by name: mesh files
    /// of [`crate::ObjectKind::Mesh`] objects (`.glb`: glTF binary, meters,
    /// Y-up as glTF defines; `.3ds`: millimeters, Z-up, as in MVR).
    /// Stored base64-encoded in the JSON; omitted when empty, and missing
    /// in older files.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        with = "base64_map"
    )]
    pub resources: BTreeMap<String, Vec<u8>>,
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
            resources: BTreeMap::new(),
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

/// Base64 (RFC 4648, standard alphabet, padded) for resource maps.
mod base64_map {
    use serde::{Deserialize, Deserializer, Serializer, de::Error, ser::SerializeMap};
    use std::collections::BTreeMap;

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(data: &[u8]) -> String {
        let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
        for chunk in data.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    pub fn decode(text: &str) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(text.len() / 4 * 3);
        let (mut acc, mut bits) = (0u32, 0u32);
        for c in text.bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
                _ => return Err(format!("invalid base64 character {:?}", c as char)),
            };
            acc = acc << 6 | v as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1 << bits) - 1;
            }
        }
        Ok(out)
    }

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<String, Vec<u8>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(map.len()))?;
        for (k, v) in map {
            m.serialize_entry(k, &encode(v))?;
        }
        m.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<String, Vec<u8>>, D::Error> {
        BTreeMap::<String, String>::deserialize(d)?
            .into_iter()
            .map(|(k, v)| decode(&v).map(|b| (k, b)).map_err(D::Error::custom))
            .collect()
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

    #[test]
    fn base64_roundtrip() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            let e = base64_map::encode(data);
            assert_eq!(base64_map::decode(&e).unwrap(), data);
        }
        assert_eq!(base64_map::encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_map::encode(b"fo"), "Zm8=");
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(base64_map::decode(&base64_map::encode(&all)).unwrap(), all);
        assert!(base64_map::decode("Zm9v!").is_err());
    }

    #[test]
    fn resources_roundtrip_and_old_files_load() {
        let mut p = sample();
        p.resources
            .insert("mvr/box.glb".into(), vec![0, 1, 2, 255, 128]);
        p.scene.add(
            "Box",
            ObjectKind::Mesh {
                resource: "mvr/box.glb".into(),
            },
            Transform::default(),
        );
        let json = p.to_json();
        assert!(json.contains("\"resources\""));
        assert!(json.contains("AAEC/4A="));
        assert_eq!(Project::from_json(json.as_bytes()).unwrap(), p);
        // A project written before resources / mesh objects existed.
        let old = r#"{"version":1,"name":"Old","scene":{"objects":[{"id":"6f1c0b9e-3a51-4d2a-9a4e-0d5c3e2b1a10","name":"Spot","kind":{"Fixture":{"fixture_type":"generic/generic-moving-spot","mode":"Standard","address":null,"fid":1}},"transform":{"translation":[0.0,0.0,6.0],"rotation":[0.0,0.0,0.0,1.0],"scale":[1.0,1.0,1.0]},"parent":null}]},"settings":{"floor_z":0.0,"grid_size":0.5,"notes":""}}"#;
        let p = Project::from_json(old.as_bytes()).unwrap();
        assert!(p.resources.is_empty());
        assert_eq!(p.scene.objects.len(), 1);
        // Empty resources are not written.
        assert!(!p.to_json().contains("resources"));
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
