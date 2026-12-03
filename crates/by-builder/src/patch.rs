//! DMX auto-patch.

use crate::{BuildError, BuildOutput};
use by_core::{DmxAddress, ObjectId, ObjectKind, Scene, SceneCommand, UNIVERSE_SIZE};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Parameters of [`auto_patch`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoPatch {
    /// Fixtures to patch, in order.
    pub fixtures: Vec<ObjectId>,
    /// First address to try.
    pub start: DmxAddress,
    /// Free channels between consecutive fixtures.
    pub gap: u16,
    /// Assign consecutive FIDs from here (skipping FIDs in use); `None`
    /// keeps existing FIDs.
    pub start_fid: Option<u32>,
}

/// Parses a user-facing address `"U.CCC"` (e.g. `"1.001"`) or a plain
/// absolute channel (`"513"` = universe 2 channel 1).
///
/// User-facing universes are **1-based** like on lighting consoles and in
/// sACN, so `"1.001"` is `UniverseId(0)` channel 1 (see ADR 0003).
pub fn parse_address(s: &str) -> Result<DmxAddress, BuildError> {
    let s = s.trim();
    let bad = || {
        BuildError::Invalid(format!(
            "invalid DMX address {s:?}; use \"universe.channel\" like \"1.001\""
        ))
    };
    if let Some((u, c)) = s.split_once(['.', '/', ':']) {
        let u: u16 = u.trim().parse().map_err(|_| bad())?;
        let c: u16 = c.trim().parse().map_err(|_| bad())?;
        if u == 0 {
            return Err(BuildError::Invalid(
                "universes are numbered from 1 (\"1.001\" is the first channel)".into(),
            ));
        }
        DmxAddress::new(u - 1, c).map_err(|e| BuildError::Invalid(e.to_string()))
    } else {
        let abs: u32 = s.parse().map_err(|_| bad())?;
        if abs == 0 {
            return Err(bad());
        }
        let u = (abs - 1) / UNIVERSE_SIZE as u32;
        let c = (abs - 1) % UNIVERSE_SIZE as u32 + 1;
        DmxAddress::new(u as u16, c as u16).map_err(|e| BuildError::Invalid(e.to_string()))
    }
}

/// Formats an address in the user-facing 1-based form (`"1.001"`).
pub fn format_address(a: DmxAddress) -> String {
    a.to_string()
}

/// A patched range `[first, last]` in absolute 0-based slots.
fn range(a: DmxAddress, footprint: u16) -> (u32, u32) {
    let first = a.universe.0 as u32 * UNIVERSE_SIZE as u32 + a.slot() as u32;
    (first, first + footprint.max(1) as u32 - 1)
}

/// Patches `p.fixtures` consecutively from `p.start`.
///
/// `footprint(fixture_type, mode)` returns the channel count of a mode.
/// Addresses already used by other patched fixtures in the scene are
/// skipped, and a fixture that does not fit into the rest of a universe
/// starts at channel 1 of the next one.
pub fn auto_patch(
    scene: &Scene,
    p: &AutoPatch,
    footprint: impl Fn(&str, &str) -> Option<u16>,
) -> Result<BuildOutput, BuildError> {
    let targets: HashSet<ObjectId> = p.fixtures.iter().copied().collect();
    let mut warnings = Vec::new();
    // Occupied ranges of fixtures that are not re-patched.
    let mut used: Vec<(u32, u32)> = Vec::new();
    let mut used_fids: HashSet<u32> = HashSet::new();
    for o in scene.fixtures() {
        let ObjectKind::Fixture {
            fixture_type,
            mode,
            address,
            fid,
        } = &o.kind
        else {
            continue;
        };
        if targets.contains(&o.id) {
            continue;
        }
        if let Some(f) = fid {
            used_fids.insert(*f);
        }
        if let Some(a) = address {
            let fp = footprint(fixture_type, mode).unwrap_or_else(|| {
                warnings.push(format!(
                    "unknown footprint for \"{}\" ({fixture_type} {mode}); assuming 1 channel",
                    o.name
                ));
                1
            });
            used.push(range(*a, fp));
        }
    }
    used.sort_unstable();

    let size = UNIVERSE_SIZE as u32;
    let max_abs = (by_core::UniverseId::MAX as u32 + 1) * size;
    let mut cursor = range(p.start, 1).0;
    let mut next_fid = p.start_fid;
    let mut commands = Vec::new();
    let mut lines = Vec::new();
    for id in &p.fixtures {
        let o = scene.get(*id).ok_or(BuildError::NotFound(*id))?;
        let ObjectKind::Fixture {
            fixture_type,
            mode,
            fid,
            ..
        } = &o.kind
        else {
            return Err(BuildError::Invalid(format!(
                "\"{}\" is not a fixture",
                o.name
            )));
        };
        let fp = footprint(fixture_type, mode)
            .ok_or_else(|| {
                BuildError::Invalid(format!(
                    "unknown DMX footprint for {fixture_type} mode {mode:?}"
                ))
            })?
            .max(1) as u32;
        if fp > size {
            return Err(BuildError::Invalid(format!(
                "{fixture_type} {mode} needs {fp} channels (> 512)"
            )));
        }
        // Find the next free range.
        loop {
            if cursor % size + fp > size {
                cursor = (cursor / size + 1) * size;
            }
            let end = cursor + fp - 1;
            match used.iter().find(|(a, b)| *a <= end && *b >= cursor) {
                Some(&(_, b)) => cursor = b + 1,
                None => break,
            }
            if cursor >= max_abs {
                return Err(BuildError::Invalid("ran out of DMX universes".into()));
            }
        }
        let addr =
            DmxAddress::new((cursor / size) as u16, (cursor % size + 1) as u16).expect("in range");
        let new_fid = match next_fid.as_mut() {
            Some(f) => {
                while used_fids.contains(f) {
                    *f += 1;
                }
                let v = *f;
                used_fids.insert(v);
                *f += 1;
                Some(v)
            }
            None => *fid,
        };
        used.push((cursor, cursor + fp - 1));
        lines.push(format!(
            "{}{} → {} ({fp} ch)",
            o.name,
            new_fid.map(|f| format!(" [FID {f}]")).unwrap_or_default(),
            format_address(addr)
        ));
        commands.push(SceneCommand::SetPatch {
            id: *id,
            address: Some(addr),
            fid: new_fid,
        });
        cursor += fp + p.gap as u32;
    }
    let summary = format!("patched {} fixtures: {}", commands.len(), lines.join(", "));
    Ok(BuildOutput {
        command: SceneCommand::Batch {
            label: "auto patch".into(),
            commands,
        },
        group: None,
        created: Vec::new(),
        summary,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::Transform;

    fn fixture(scene: &mut Scene, mode: &str, address: Option<DmxAddress>) -> ObjectId {
        scene.add(
            "fx",
            ObjectKind::Fixture {
                fixture_type: "generic/spot".into(),
                mode: mode.into(),
                address,
                fid: None,
            },
            Transform::default(),
        )
    }

    fn fp(_: &str, mode: &str) -> Option<u16> {
        mode.parse().ok()
    }

    fn patched(scene: &Scene, id: ObjectId) -> DmxAddress {
        match &scene.get(id).unwrap().kind {
            ObjectKind::Fixture { address, .. } => address.unwrap(),
            _ => panic!(),
        }
    }

    #[test]
    fn addresses() {
        assert_eq!(
            parse_address("1.001").unwrap(),
            DmxAddress::new(0, 1).unwrap()
        );
        assert_eq!(
            parse_address("2.512").unwrap(),
            DmxAddress::new(1, 512).unwrap()
        );
        assert_eq!(
            parse_address("513").unwrap(),
            DmxAddress::new(1, 1).unwrap()
        );
        assert_eq!(parse_address("1").unwrap(), DmxAddress::new(0, 1).unwrap());
        assert!(parse_address("0.001").is_err());
        assert!(parse_address("1.513").is_err());
        assert!(parse_address("x").is_err());
        assert_eq!(format_address(DmxAddress::new(0, 7).unwrap()), "1.007");
    }

    #[test]
    fn rollover_at_512() {
        let mut s = Scene::default();
        let ids: Vec<_> = (0..20).map(|_| fixture(&mut s, "30", None)).collect();
        let out = auto_patch(
            &s,
            &AutoPatch {
                fixtures: ids.clone(),
                start: DmxAddress::new(0, 1).unwrap(),
                gap: 0,
                start_fid: Some(1),
            },
            fp,
        )
        .unwrap();
        s.apply(out.command).unwrap();
        // 17 × 30 = 510 fit into universe 0; the 18th rolls over.
        assert_eq!(patched(&s, ids[16]), DmxAddress::new(0, 481).unwrap());
        assert_eq!(patched(&s, ids[17]), DmxAddress::new(1, 1).unwrap());
        assert_eq!(patched(&s, ids[19]), DmxAddress::new(1, 61).unwrap());
    }

    #[test]
    fn exact_fit_and_gap() {
        let mut s = Scene::default();
        let ids: Vec<_> = (0..3).map(|_| fixture(&mut s, "256", None)).collect();
        let out = auto_patch(
            &s,
            &AutoPatch {
                fixtures: ids.clone(),
                start: DmxAddress::new(0, 1).unwrap(),
                gap: 0,
                start_fid: None,
            },
            fp,
        )
        .unwrap();
        s.apply(out.command).unwrap();
        assert_eq!(patched(&s, ids[1]), DmxAddress::new(0, 257).unwrap());
        assert_eq!(patched(&s, ids[2]), DmxAddress::new(1, 1).unwrap());

        let mut s = Scene::default();
        let ids: Vec<_> = (0..2).map(|_| fixture(&mut s, "10", None)).collect();
        let out = auto_patch(
            &s,
            &AutoPatch {
                fixtures: ids.clone(),
                start: DmxAddress::new(0, 1).unwrap(),
                gap: 2,
                start_fid: None,
            },
            fp,
        )
        .unwrap();
        s.apply(out.command).unwrap();
        assert_eq!(patched(&s, ids[1]), DmxAddress::new(0, 13).unwrap());
    }

    #[test]
    fn skips_existing_patch_and_fids() {
        let mut s = Scene::default();
        let existing = fixture(&mut s, "20", Some(DmxAddress::new(0, 11).unwrap()));
        if let ObjectKind::Fixture { fid, .. } = &mut s.get_mut(existing).unwrap().kind {
            *fid = Some(2);
        }
        let ids: Vec<_> = (0..3).map(|_| fixture(&mut s, "10", None)).collect();
        let out = auto_patch(
            &s,
            &AutoPatch {
                fixtures: ids.clone(),
                start: DmxAddress::new(0, 1).unwrap(),
                gap: 0,
                start_fid: Some(1),
            },
            fp,
        )
        .unwrap();
        s.apply(out.command).unwrap();
        assert_eq!(patched(&s, ids[0]), DmxAddress::new(0, 1).unwrap());
        assert_eq!(patched(&s, ids[1]), DmxAddress::new(0, 31).unwrap());
        assert_eq!(patched(&s, ids[2]), DmxAddress::new(0, 41).unwrap());
        let fids: Vec<_> = ids
            .iter()
            .map(|id| match &s.get(*id).unwrap().kind {
                ObjectKind::Fixture { fid, .. } => fid.unwrap(),
                _ => 0,
            })
            .collect();
        assert_eq!(fids, vec![1, 3, 4]);
    }

    #[test]
    fn errors() {
        let mut s = Scene::default();
        let a = fixture(&mut s, "x", None);
        let p = AutoPatch {
            fixtures: vec![a],
            start: DmxAddress::new(0, 1).unwrap(),
            gap: 0,
            start_fid: None,
        };
        assert!(auto_patch(&s, &p, fp).is_err());
        let g = s.add("g", ObjectKind::Group, Transform::default());
        let p = AutoPatch {
            fixtures: vec![g],
            ..p
        };
        assert!(auto_patch(&s, &p, fp).is_err());
    }
}
