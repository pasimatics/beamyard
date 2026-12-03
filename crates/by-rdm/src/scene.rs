//! Building the responder list from a `by_core::Scene`, and turning
//! [`RdmChange`]s back into scene commands.

use crate::message::category;
use crate::responder::{Personality, RdmChange, RdmChangeKind, ResponderInfo};
use crate::uid::Uid;
use by_core::{ObjectId, ObjectKind, Scene, SceneCommand};
use std::collections::BTreeSet;

/// What the responder list needs to know about a fixture type (resolved by
/// the caller, e.g. from the fixture library / GDTF).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureTypeInfo {
    /// MANUFACTURER_LABEL.
    pub manufacturer: String,
    /// DEVICE_MODEL_DESCRIPTION.
    pub model: String,
    /// Product category (see [`category`]).
    pub category: u16,
    /// DMX modes in GDTF order; the description must equal the mode name.
    pub modes: Vec<Personality>,
}

impl FixtureTypeInfo {
    pub fn new(manufacturer: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            manufacturer: manufacturer.into(),
            model: model.into(),
            category: category::FIXTURE,
            modes: Vec::new(),
        }
    }
}

/// The tag Beamyard stores in [`ResponderInfo::tag`] for a scene object.
pub fn tag_of(id: ObjectId) -> u128 {
    id.0.as_u128()
}

/// Find the scene object a [`ResponderInfo::tag`] / [`RdmChange::tag`]
/// refers to.
pub fn object_for_tag(scene: &Scene, tag: u128) -> Option<ObjectId> {
    scene
        .objects
        .iter()
        .find(|o| tag_of(o.id) == tag)
        .map(|o| o.id)
}

/// 16-bit model id derived from the fixture type id (FNV-1a folded).
fn model_id(fixture_type: &str) -> u16 {
    let h = fixture_type.bytes().fold(0x811C_9DC5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    (h ^ (h >> 16)) as u16
}

/// Build one responder per fixture of the scene (patched or not; only
/// patched ones appear in a TOD).
///
/// The UID is derived from the fixture's `ObjectId` ([`Uid::from_key`]); on
/// a (rare) hash collision the device id is incremented, so UIDs are unique
/// within the list and stable as long as the scene order is.
/// `lookup` resolves a fixture type id; unknown types get a single
/// personality named after the mode with footprint 0.
pub fn responders_from_scene(
    scene: &Scene,
    mut lookup: impl FnMut(&str) -> Option<FixtureTypeInfo>,
) -> Vec<ResponderInfo> {
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for o in scene.fixtures() {
        let ObjectKind::Fixture {
            fixture_type,
            mode,
            address,
            ..
        } = &o.kind
        else {
            continue;
        };
        let mut uid = Uid::from_key(o.id.0.as_bytes());
        while !used.insert(uid) {
            uid.device = uid.device.wrapping_add(1);
            if uid.is_broadcast() {
                uid.device = 0;
            }
        }
        let ft = lookup(fixture_type).unwrap_or_else(|| FixtureTypeInfo {
            modes: vec![Personality::new(mode.clone(), 0)],
            ..FixtureTypeInfo::new("Beamyard", fixture_type.clone())
        });
        let personality = ft
            .modes
            .iter()
            .position(|m| &m.description == mode)
            .map_or(if ft.modes.is_empty() { 0 } else { 1 }, |i| {
                (i + 1).min(255) as u8
            });
        out.push(ResponderInfo {
            uid,
            tag: tag_of(o.id),
            manufacturer: ft.manufacturer,
            model: ft.model,
            model_id: model_id(fixture_type),
            category: ft.category,
            personalities: ft.modes,
            personality,
            address: *address,
            ..ResponderInfo::new(uid, o.name.clone())
        });
    }
    out
}

/// Convert an [`RdmChange`] into a scene command, where by-core has one:
/// - `StartAddress` → `SetPatch` (same universe and FID),
/// - `Label` → `Rename`,
/// - `Personality` → `SetFixtureMode` (the personality's description is the GDTF mode name).
///
/// `Identify` is a view state, not a scene change, and returns `None`.
pub fn change_to_command(scene: &Scene, change: &RdmChange) -> Option<SceneCommand> {
    let id = object_for_tag(scene, change.tag)?;
    let obj = scene.get(id)?;
    match &change.kind {
        RdmChangeKind::StartAddress(channel) => {
            let ObjectKind::Fixture { address, fid, .. } = &obj.kind else {
                return None;
            };
            let universe = address.map(|a| a.universe).or(change.universe)?;
            let new = by_core::DmxAddress::new(universe.0, *channel).ok()?;
            Some(SceneCommand::SetPatch {
                id,
                address: Some(new),
                fid: *fid,
            })
        }
        RdmChangeKind::Label(name) => Some(SceneCommand::Rename {
            id,
            name: name.clone(),
        }),
        RdmChangeKind::Personality { description, .. } => Some(SceneCommand::SetFixtureMode {
            id,
            mode: description.clone(),
        }),
        RdmChangeKind::Identify(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{CommandClass, RdmMessage, pid};
    use crate::responder::ResponderSet;
    use by_core::{DmxAddress, Transform, UniverseId};

    fn scene() -> (Scene, ObjectId, ObjectId) {
        let mut s = Scene::default();
        let a = s.add(
            "Spot 1",
            ObjectKind::Fixture {
                fixture_type: "generic/generic-moving-spot".into(),
                mode: "Extended".into(),
                address: Some(DmxAddress::new(0, 10).unwrap()),
                fid: Some(101),
            },
            Transform::default(),
        );
        let b = s.add(
            "Unknown",
            ObjectKind::Fixture {
                fixture_type: "x/y".into(),
                mode: "M".into(),
                address: None,
                fid: None,
            },
            Transform::default(),
        );
        s.add(
            "Truss",
            ObjectKind::LibraryItem {
                item: "truss".into(),
            },
            Transform::default(),
        );
        (s, a, b)
    }

    fn lookup(t: &str) -> Option<FixtureTypeInfo> {
        (t == "generic/generic-moving-spot").then(|| FixtureTypeInfo {
            modes: vec![
                Personality::new("Basic", 8),
                Personality::new("Extended", 16),
            ],
            ..FixtureTypeInfo::new("Generic", "Moving Spot")
        })
    }

    #[test]
    fn builds_responders() {
        let (s, a, b) = scene();
        let list = responders_from_scene(&s, lookup);
        assert_eq!(list.len(), 2);
        let r = &list[0];
        assert_eq!(r.uid, Uid::from_key(a.0.as_bytes()));
        assert_eq!(r.label, "Spot 1");
        assert_eq!(r.personality, 2);
        assert_eq!(r.footprint(), 16);
        assert_eq!(r.manufacturer, "Generic");
        assert_eq!(object_for_tag(&s, r.tag), Some(a));
        let u = &list[1];
        assert_eq!(object_for_tag(&s, u.tag), Some(b));
        assert_eq!(u.personalities[0].description, "M");
        assert_eq!(u.address, None);
        // Stable.
        assert_eq!(responders_from_scene(&s, lookup), list);
    }

    #[test]
    fn changes_become_commands() {
        let (mut s, a, _) = scene();
        let mut set = ResponderSet::new(responders_from_scene(&s, lookup));
        let uid = Uid::from_key(a.0.as_bytes());
        let req = RdmMessage::request(
            uid,
            Uid::new(1, 1),
            0,
            CommandClass::Set,
            pid::DMX_START_ADDRESS,
            vec![0, 200],
        );
        let out = set.handle(Some(UniverseId(0)), &req);
        let cmd = change_to_command(&s, &out.changes[0]).unwrap();
        s.apply(cmd).unwrap();
        let ObjectKind::Fixture { address, fid, .. } = &s.get(a).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(*address, Some(DmxAddress::new(0, 200).unwrap()));
        assert_eq!(*fid, Some(101));

        let req = RdmMessage::request(
            uid,
            Uid::new(1, 1),
            0,
            CommandClass::Set,
            pid::DEVICE_LABEL,
            b"Renamed".to_vec(),
        );
        let out = set.handle(None, &req);
        s.apply(change_to_command(&s, &out.changes[0]).unwrap())
            .unwrap();
        assert_eq!(s.get(a).unwrap().name, "Renamed");
    }
}
