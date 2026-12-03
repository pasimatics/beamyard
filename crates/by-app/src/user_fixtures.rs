//! User fixture types: GDTF files imported by the user (or embedded in an
//! imported MVR), registered as fixture types `user/<name>`.
//!
//! Natively imported files are copied into the user library directory
//! (`<data dir>/beamyard/fixtures/user/`) and registered again at the next
//! start. In the browser they live for the session only.

use bevy::prelude::*;
use by_render::SceneResource;
use by_render::fixture::{Fixture, FixtureProfiles};
use by_render::integration::FixtureProfile;
use by_render::scene_sync::SceneEntities;
use std::sync::Arc;

/// A registered user fixture type.
#[derive(Debug, Clone, PartialEq)]
pub struct UserFixtureType {
    /// Fixture type id, `user/<slug>`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// DMX modes with their footprints.
    pub modes: Vec<(String, usize)>,
}

/// All registered user fixture types.
#[derive(Resource, Debug, Default)]
pub struct UserFixtures {
    pub types: Vec<UserFixtureType>,
    /// Types whose spawned fixtures must be rebuilt (profile replaced).
    rebuild: Vec<String>,
}

impl UserFixtures {
    /// Parses a GDTF and registers it as fixture type `id` (if `None`:
    /// derived from `file_name`). Returns the type id.
    pub fn register(
        &mut self,
        profiles: &mut FixtureProfiles,
        file_name: &str,
        id: Option<&str>,
        bytes: &[u8],
    ) -> Result<String, String> {
        let ft = by_gdtf::FixtureType::from_gdtf_bytes(bytes)
            .map_err(|e| format!("{file_name}: {e}"))?;
        let id = id
            .map(str::to_string)
            .unwrap_or_else(|| by_builder::mvr_import::fixture_type_id(file_name));
        let ft = Arc::new(ft);
        let mut modes = Vec::new();
        for m in &ft.dmx_modes {
            let p = FixtureProfile::from_gdtf(&id, &m.name, ft.clone());
            modes.push((m.name.clone(), p.footprint));
            profiles.insert(p);
        }
        if modes.is_empty() {
            return Err(format!("{file_name}: GDTF has no DMX modes"));
        }
        let name = if ft.long_name.is_empty() {
            ft.name.clone()
        } else {
            ft.long_name.clone()
        };
        let name = if name.is_empty() {
            id.trim_start_matches("user/").to_string()
        } else {
            name
        };
        let entry = UserFixtureType {
            id: id.clone(),
            name,
            modes,
        };
        match self.types.iter_mut().find(|t| t.id == id) {
            Some(t) => *t = entry,
            None => self.types.push(entry),
        }
        self.rebuild.push(id.clone());
        Ok(id)
    }
}

/// Despawns fixtures whose type was (re-)registered so the scene sync
/// rebuilds them with the new profile.
pub fn rebuild_registered(
    mut commands: Commands,
    mut user: ResMut<UserFixtures>,
    fixtures: Query<(Entity, &Fixture)>,
    mut entities: ResMut<SceneEntities>,
    mut scene: ResMut<SceneResource>,
) {
    if user.rebuild.is_empty() {
        return;
    }
    let ids = std::mem::take(&mut user.rebuild);
    let mut any = false;
    for (e, f) in &fixtures {
        if ids.contains(&f.fixture_type) {
            commands.entity(e).despawn();
            entities.map.retain(|_, v| *v != e);
            any = true;
        }
    }
    if any {
        scene.set_changed();
    }
}

/// Native user library directory for imported GDTF files.
#[cfg(not(target_arch = "wasm32"))]
pub fn user_library_dir() -> Option<std::path::PathBuf> {
    crate::project::data_dir().map(|d| d.join("fixtures").join("user"))
}

/// Copies a GDTF into the user library (native) so it is registered again
/// at the next start. Returns the stored path.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_in_library(id: &str, bytes: &[u8]) -> Result<std::path::PathBuf, String> {
    let dir = user_library_dir().ok_or("no user data directory")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{}.gdtf", id.trim_start_matches("user/")));
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Registers all GDTF files of the user library (native startup).
#[cfg(not(target_arch = "wasm32"))]
pub fn load_user_library(mut user: ResMut<UserFixtures>, mut profiles: ResMut<FixtureProfiles>) {
    let Some(dir) = user_library_dir() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("gdtf"))
        {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            match std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|b| user.register(&mut profiles, &name, None, &b))
            {
                Ok(id) => info!("registered user fixture type {id}"),
                Err(e) => warn!("user fixture {}: {e}", path.display()),
            }
        }
    }
}
