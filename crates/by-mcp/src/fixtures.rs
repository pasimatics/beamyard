//! GDTF fixture types available to the MCP server.
//!
//! Fixture types are found by scanning a directory (normally
//! `assets/library/fixtures`) for `*.gdtf` files. A fixture type id is the
//! file path relative to that directory without extension, e.g.
//! `"generic/generic-moving-spot"`.

use by_builder::FixtureInfo;
use serde::Serialize;
use std::path::Path;

/// One DMX mode.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModeInfo {
    pub name: String,
    /// DMX channels.
    pub footprint: u16,
}

/// Summary of one fixture type.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FixtureTypeInfo {
    pub id: String,
    pub name: String,
    pub manufacturer: String,
    pub description: String,
    pub modes: Vec<ModeInfo>,
    pub weight_kg: Option<f32>,
}

impl FixtureTypeInfo {
    /// Mode by name (exact, then case-insensitive). `None` → first mode.
    pub fn mode(&self, name: Option<&str>) -> Option<&ModeInfo> {
        match name {
            None => self.modes.first(),
            Some(n) => self
                .modes
                .iter()
                .find(|m| m.name == n)
                .or_else(|| self.modes.iter().find(|m| m.name.eq_ignore_ascii_case(n))),
        }
    }
}

/// All known fixture types.
#[derive(Debug, Clone, Default)]
pub struct FixtureLibrary {
    pub types: Vec<FixtureTypeInfo>,
    /// Files that failed to parse (path, error).
    pub errors: Vec<(String, String)>,
}

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

impl FixtureLibrary {
    /// Scans `dir` recursively for `.gdtf` files.
    pub fn scan(dir: &Path) -> Self {
        let mut lib = FixtureLibrary::default();
        let mut files = Vec::new();
        collect(dir, &mut files);
        files.sort();
        for f in files {
            let rel = f.strip_prefix(dir).unwrap_or(&f).with_extension("");
            let id = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            match std::fs::read(&f)
                .map_err(|e| e.to_string())
                .and_then(|b| by_gdtf::FixtureType::from_gdtf_bytes(&b).map_err(|e| e.to_string()))
            {
                Ok(ft) => lib.types.push(Self::info(id, &ft)),
                Err(e) => lib.errors.push((f.display().to_string(), e)),
            }
        }
        lib
    }

    /// Summarizes a parsed fixture type.
    pub fn info(id: String, ft: &by_gdtf::FixtureType) -> FixtureTypeInfo {
        let modes = ft
            .dmx_modes
            .iter()
            .map(|m| ModeInfo {
                name: m.name.clone(),
                footprint: ft.mode_footprint(&m.name).unwrap_or(0) as u16,
            })
            .collect();
        FixtureTypeInfo {
            id,
            name: if ft.long_name.is_empty() {
                ft.name.clone()
            } else {
                ft.long_name.clone()
            },
            manufacturer: ft.manufacturer.clone(),
            description: ft.description.clone(),
            modes,
            weight_kg: ft.physical_descriptions.weight,
        }
    }

    /// Finds a fixture type by id, or loosely by id suffix / name
    /// (`"moving-spot"`, `"Generic Moving Spot"`).
    pub fn find(&self, query: &str) -> Option<&FixtureTypeInfo> {
        if let Some(t) = self.types.iter().find(|t| t.id == query) {
            return Some(t);
        }
        let q = normalize(query);
        if q.is_empty() {
            return None;
        }
        let exact: Vec<_> = self
            .types
            .iter()
            .filter(|t| {
                normalize(&t.id) == q
                    || normalize(&t.name) == q
                    || normalize(t.id.rsplit('/').next().unwrap_or("")) == q
            })
            .collect();
        if exact.len() == 1 {
            return Some(exact[0]);
        }
        let partial: Vec<_> = self
            .types
            .iter()
            .filter(|t| normalize(&t.id).contains(&q) || normalize(&t.name).contains(&q))
            .collect();
        (partial.len() == 1).then(|| partial[0])
    }

    /// Footprint of a type/mode as stored in the scene.
    pub fn footprint(&self, fixture_type: &str, mode: &str) -> Option<u16> {
        self.find(fixture_type)?
            .mode(Some(mode))
            .map(|m| m.footprint)
    }

    /// Validator info of a type/mode.
    pub fn fixture_info(&self, fixture_type: &str, mode: &str) -> Option<FixtureInfo> {
        let t = self.find(fixture_type)?;
        Some(FixtureInfo {
            footprint: t.mode(Some(mode)).map(|m| m.footprint),
            weight_kg: t.weight_kg,
        })
    }
}

fn collect(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect(&p, out);
        } else if p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("gdtf"))
        {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> FixtureLibrary {
        FixtureLibrary::scan(&crate::default_assets_dir().join("fixtures"))
    }

    #[test]
    fn scans_generic_fixtures() {
        let lib = lib();
        assert!(lib.errors.is_empty(), "{:?}", lib.errors);
        assert!(
            lib.types.len() >= 5,
            "{:?}",
            lib.types.iter().map(|t| &t.id).collect::<Vec<_>>()
        );
        let spot = lib.find("generic/generic-moving-spot").expect("spot");
        assert!(!spot.modes.is_empty());
        assert!(
            spot.modes.iter().all(|m| m.footprint > 0),
            "{:?}",
            spot.modes
        );
        assert_eq!(lib.find("moving spot").map(|t| &t.id), Some(&spot.id));
        assert!(lib.find("generic").is_none(), "ambiguous");
    }
}
