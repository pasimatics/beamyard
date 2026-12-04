//! Rig validation.

use crate::{fmt_m, patch::format_address, with_descendants};
use by_core::{ObjectId, ObjectKind, Scene, UNIVERSE_SIZE};
use by_library::{Catalog, ItemParams};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What the validator needs to know about a fixture type + mode.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct FixtureInfo {
    /// DMX channels of the mode.
    pub footprint: Option<u16>,
    pub weight_kg: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// One finding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub severity: Severity,
    /// Stable code, e.g. `"patch_overlap"`.
    pub code: String,
    pub message: String,
    pub objects: Vec<ObjectId>,
}

/// Load summary of one group that contains truss.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupLoad {
    pub id: ObjectId,
    pub name: String,
    /// Sum of known weights of all items and fixtures in the group (kg).
    pub total_kg: f32,
    pub truss_kg: f32,
    pub fixtures_kg: f32,
    pub other_kg: f32,
    pub fixtures: usize,
    /// Objects without a known weight.
    pub unknown_weight: usize,
}

/// Result of [`validate`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ValidationReport {
    pub issues: Vec<ValidationIssue>,
    pub loads: Vec<GroupLoad>,
    pub fixtures: usize,
    pub patched: usize,
}

impl ValidationReport {
    /// `true` if there is nothing of severity warning or worse.
    pub fn is_ok(&self) -> bool {
        self.issues.iter().all(|i| i.severity == Severity::Info)
    }

    /// Multi-line human summary.
    pub fn summary(&self) -> String {
        let mut out = format!(
            "{} fixtures ({} patched), {} issue(s)",
            self.fixtures,
            self.patched,
            self.issues.len()
        );
        for i in &self.issues {
            out.push_str(&format!("\n- [{:?}] {}", i.severity, i.message));
        }
        for l in &self.loads {
            out.push_str(&format!(
                "\n- load \"{}\": {} kg (truss {} kg, fixtures {} kg, other {} kg){}",
                l.name,
                fmt_m(l.total_kg),
                fmt_m(l.truss_kg),
                fmt_m(l.fixtures_kg),
                fmt_m(l.other_kg),
                if l.unknown_weight > 0 {
                    format!(", {} object(s) without weight", l.unknown_weight)
                } else {
                    String::new()
                }
            ));
        }
        out
    }
}

fn issue(
    severity: Severity,
    code: &str,
    message: String,
    objects: Vec<ObjectId>,
) -> ValidationIssue {
    ValidationIssue {
        severity,
        code: code.into(),
        message,
        objects,
    }
}

/// Checks the scene: unknown library items, unpatched fixtures, patch
/// overlaps, duplicate FIDs, objects below the floor, and sums weights of
/// every top-level group that contains truss.
pub fn validate(
    scene: &Scene,
    catalog: &Catalog,
    fixture_info: impl Fn(&str, &str) -> Option<FixtureInfo>,
    floor_z: f32,
) -> ValidationReport {
    let mut r = ValidationReport::default();
    let mut bounds_cache: HashMap<String, (Vec3, Vec3)> = HashMap::new();
    let mut ranges: Vec<(u32, u32, ObjectId)> = Vec::new();
    let mut fids: HashMap<u32, Vec<ObjectId>> = HashMap::new();
    let mut unpatched = Vec::new();
    let mut unknown_types: Vec<String> = Vec::new();

    for o in &scene.objects {
        let t = &o.transform;
        let mut min_z = t.translation.z;
        match &o.kind {
            ObjectKind::LibraryItem { item } => match catalog.get(item) {
                Some(li) => {
                    let (lo, hi) = *bounds_cache
                        .entry(item.clone())
                        .or_insert_with(|| li.mesh().bounds());
                    min_z = (0..8)
                        .map(|i| {
                            let c = Vec3::new(
                                if i & 1 == 0 { lo.x } else { hi.x },
                                if i & 2 == 0 { lo.y } else { hi.y },
                                if i & 4 == 0 { lo.z } else { hi.z },
                            );
                            (t.translation + t.rotation * (c * t.scale)).z
                        })
                        .fold(f32::INFINITY, f32::min);
                }
                None => r.issues.push(issue(
                    Severity::Error,
                    "unknown_item",
                    format!("\"{}\" references unknown library item {item:?}", o.name),
                    vec![o.id],
                )),
            },
            ObjectKind::Fixture {
                fixture_type,
                mode,
                address,
                fid,
            } => {
                r.fixtures += 1;
                let info = fixture_info(fixture_type, mode);
                if info.is_none() && !unknown_types.contains(fixture_type) {
                    unknown_types.push(fixture_type.clone());
                }
                if let Some(f) = fid {
                    fids.entry(*f).or_default().push(o.id);
                }
                match address {
                    Some(a) => {
                        r.patched += 1;
                        let fp = info.and_then(|i| i.footprint).unwrap_or(1).max(1) as u32;
                        let first = a.universe.0 as u32 * UNIVERSE_SIZE as u32 + a.slot() as u32;
                        if a.slot() as u32 + fp > UNIVERSE_SIZE as u32 {
                            r.issues.push(issue(
                                Severity::Error,
                                "patch_crosses_universe",
                                format!(
                                    "\"{}\" at {} ({fp} ch) runs past channel 512",
                                    o.name,
                                    format_address(*a)
                                ),
                                vec![o.id],
                            ));
                        }
                        ranges.push((first, first + fp - 1, o.id));
                    }
                    None => unpatched.push(o.id),
                }
            }
            ObjectKind::Group => continue,
            // Custom meshes: no catalog bounds; the origin is checked.
            ObjectKind::Mesh { .. } => {}
        }
        if min_z < floor_z - 0.005 {
            r.issues.push(issue(
                Severity::Warning,
                "below_floor",
                format!(
                    "\"{}\" reaches {} m below the floor",
                    o.name,
                    fmt_m(floor_z - min_z)
                ),
                vec![o.id],
            ));
        }
    }

    for t in unknown_types {
        r.issues.push(issue(
            Severity::Info,
            "unknown_fixture_type",
            format!("fixture type {t:?} is unknown; footprint and weight not checked"),
            Vec::new(),
        ));
    }
    if !unpatched.is_empty() {
        r.issues.push(issue(
            Severity::Warning,
            "unpatched",
            format!("{} fixture(s) are not patched", unpatched.len()),
            unpatched,
        ));
    }
    ranges.sort_unstable_by_key(|r| r.0);
    let name = |id: ObjectId| scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
    for i in 0..ranges.len() {
        for j in i + 1..ranges.len() {
            if ranges[j].0 > ranges[i].1 {
                break;
            }
            r.issues.push(issue(
                Severity::Error,
                "patch_overlap",
                format!(
                    "patch overlap: \"{}\" and \"{}\"",
                    name(ranges[i].2),
                    name(ranges[j].2)
                ),
                vec![ranges[i].2, ranges[j].2],
            ));
        }
    }
    let mut dup: Vec<_> = fids.into_iter().filter(|(_, v)| v.len() > 1).collect();
    dup.sort_by_key(|d| d.0);
    for (fid, ids) in dup {
        r.issues.push(issue(
            Severity::Warning,
            "duplicate_fid",
            format!("FID {fid} is used by {} fixtures", ids.len()),
            ids,
        ));
    }

    // Loads: top-level groups that contain truss.
    for g in scene
        .objects
        .iter()
        .filter(|o| o.parent.is_none() && o.kind == ObjectKind::Group)
    {
        let mut load = GroupLoad {
            id: g.id,
            name: g.name.clone(),
            total_kg: 0.0,
            truss_kg: 0.0,
            fixtures_kg: 0.0,
            other_kg: 0.0,
            fixtures: 0,
            unknown_weight: 0,
        };
        let mut has_truss = false;
        for id in with_descendants(scene, g.id) {
            let o = scene.get(id).expect("exists");
            match &o.kind {
                ObjectKind::LibraryItem { item } => {
                    let Some(li) = catalog.get(item) else {
                        continue;
                    };
                    let truss = matches!(
                        li.params,
                        ItemParams::Truss(_) | ItemParams::GroundSupport(_)
                    );
                    has_truss |= matches!(li.params, ItemParams::Truss(_));
                    match li.weight_kg {
                        Some(w) if truss => load.truss_kg += w,
                        Some(w) => load.other_kg += w,
                        None => load.unknown_weight += 1,
                    }
                }
                ObjectKind::Fixture {
                    fixture_type, mode, ..
                } => {
                    load.fixtures += 1;
                    match fixture_info(fixture_type, mode).and_then(|i| i.weight_kg) {
                        Some(w) => load.fixtures_kg += w,
                        None => load.unknown_weight += 1,
                    }
                }
                ObjectKind::Group | ObjectKind::Mesh { .. } => {}
            }
        }
        if has_truss {
            load.total_kg = load.truss_kg + load.fixtures_kg + load.other_kg;
            r.loads.push(load);
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{HangFixtures, HangLayout, hang_fixtures};
    use crate::truss::truss_span;
    use by_core::{DmxAddress, Transform};

    fn info(_: &str, mode: &str) -> Option<FixtureInfo> {
        Some(FixtureInfo {
            footprint: mode.parse().ok(),
            weight_kg: Some(20.0),
        })
    }

    #[test]
    fn finds_problems_and_loads() {
        let cat = Catalog::builtin();
        let mut s = Scene::default();
        let (span, _) = truss_span(
            &cat,
            "f34",
            Vec3::new(0.0, 0.0, 6.0),
            Vec3::new(4.0, 0.0, 6.0),
            Some("Front"),
        )
        .unwrap();
        s.apply(span.command).unwrap();
        let g = span.group.unwrap();
        let out = hang_fixtures(
            &s,
            &cat,
            &HangFixtures::new(g, "generic/spot", "16", HangLayout::Count(3)),
        )
        .unwrap();
        s.apply(out.command).unwrap();
        let fx: Vec<ObjectId> = s.fixtures().map(|f| f.id).collect();
        for (i, ch) in [(0, 1u16), (1, 10)] {
            if let ObjectKind::Fixture { address, fid, .. } = &mut s.get_mut(fx[i]).unwrap().kind {
                *address = Some(DmxAddress::new(0, ch).unwrap());
                *fid = Some(1);
            }
        }
        // A deck sunk into the floor.
        s.add(
            "sunk deck",
            ObjectKind::LibraryItem {
                item: "stage/deck/2000x1000/1000".into(),
            },
            Transform::from_translation(Vec3::new(0.0, 0.0, -0.5)),
        );
        s.add(
            "ghost",
            ObjectKind::LibraryItem {
                item: "nope/x".into(),
            },
            Transform::default(),
        );

        let r = validate(&s, &cat, info, 0.0);
        let codes: Vec<&str> = r.issues.iter().map(|i| i.code.as_str()).collect();
        assert!(codes.contains(&"patch_overlap"), "{codes:?}");
        assert!(codes.contains(&"unpatched"));
        assert!(codes.contains(&"duplicate_fid"));
        assert!(codes.contains(&"below_floor"));
        assert!(codes.contains(&"unknown_item"));
        assert!(!r.is_ok());
        assert_eq!(r.fixtures, 3);
        assert_eq!(r.patched, 2);
        assert_eq!(r.loads.len(), 1);
        let l = &r.loads[0];
        assert_eq!(l.fixtures, 3);
        assert_eq!(l.fixtures_kg, 60.0);
        // 4 m of f34 (5 kg/m + 0.6 per piece) is at least 20 kg.
        assert!(l.truss_kg >= 20.0, "{l:?}");
        assert!(r.summary().contains("Front"));
    }

    #[test]
    fn clean_scene_is_ok() {
        let cat = Catalog::builtin();
        let mut s = Scene::default();
        s.add(
            "deck",
            ObjectKind::LibraryItem {
                item: "stage/deck/2000x1000/1000".into(),
            },
            Transform::default(),
        );
        let r = validate(&s, &cat, info, 0.0);
        assert!(r.is_ok(), "{:?}", r.issues);
    }
}
