//! Scene editing operations shared by menus, context menus and shortcuts
//! (duplicate, delete, group, ungroup) and the handling of gizmo /
//! placement results.
//!
//! The operations are pure: they read the scene and return one
//! [`SceneCommand::Batch`] (one undo step).

use crate::EditorHistory;
use bevy::prelude::*;
use by_core::{ObjectId, ObjectKind, Scene, SceneCommand, SceneObject, Transform};
use by_render::gizmo::{PlacementFinished, TransformCommit};
use by_render::selection::expand_descendants;
use by_render::{SceneResource, Selection};
use std::collections::HashMap;

/// Executes a command through the history, logging failures.
pub fn execute(scene: &mut SceneResource, history: &mut EditorHistory, cmd: SceneCommand) -> bool {
    match history.0.execute(&mut scene.0, cmd) {
        Ok(()) => true,
        Err(e) => {
            warn!("scene command failed: {e}");
            false
        }
    }
}

/// Copies `ids` (with descendants). Parents inside the copied set are
/// remapped; the copies of top-level objects keep their parent. Returns
/// the command and the ids of the copied roots (the new selection).
pub fn duplicate(scene: &Scene, ids: &[ObjectId]) -> Option<(SceneCommand, Vec<ObjectId>)> {
    let all = expand_descendants(scene, ids);
    if all.is_empty() {
        return None;
    }
    let map: HashMap<ObjectId, ObjectId> = all.iter().map(|id| (*id, ObjectId::new())).collect();
    let mut commands = Vec::new();
    let mut roots = Vec::new();
    for id in &all {
        let o = scene.get(*id)?;
        let parent = o.parent.map(|p| map.get(&p).copied().unwrap_or(p));
        let new_id = map[id];
        if ids.contains(id) {
            roots.push(new_id);
        }
        commands.push(SceneCommand::Add {
            object: SceneObject {
                id: new_id,
                name: copy_name(scene, &o.name),
                kind: o.kind.clone(),
                transform: o.transform,
                parent,
            },
        });
    }
    // Duplicated fixtures would collide in the patch: unpatch the copies.
    for c in commands.iter_mut() {
        if let SceneCommand::Add { object } = c
            && let ObjectKind::Fixture { address, fid, .. } = &mut object.kind
        {
            *address = None;
            *fid = None;
        }
    }
    Some((
        SceneCommand::Batch {
            label: "duplicate".into(),
            commands,
        },
        roots,
    ))
}

/// `"Name"` → `"Name copy"`, `"Name copy"` → `"Name copy 2"`, ...
fn copy_name(scene: &Scene, name: &str) -> String {
    let base = name
        .strip_suffix(" copy")
        .or_else(|| {
            name.rsplit_once(" copy ")
                .filter(|(_, n)| n.parse::<u32>().is_ok())
                .map(|(b, _)| b)
        })
        .unwrap_or(name);
    let mut candidate = format!("{base} copy");
    let mut n = 2;
    while scene.objects.iter().any(|o| o.name == candidate) {
        candidate = format!("{base} copy {n}");
        n += 1;
    }
    candidate
}

/// Removes `ids` and everything inside them.
pub fn delete(scene: &Scene, ids: &[ObjectId]) -> Option<SceneCommand> {
    let all = expand_descendants(scene, ids);
    (!all.is_empty()).then(|| SceneCommand::Batch {
        label: "delete".into(),
        commands: all
            .iter()
            .rev()
            .map(|id| SceneCommand::Remove { id: *id })
            .collect(),
    })
}

/// Puts `ids` into a new group at their centroid. The group gets the
/// common parent of the objects (if they share one). Returns the group id.
pub fn group(scene: &Scene, ids: &[ObjectId], name: &str) -> Option<(SceneCommand, ObjectId)> {
    let objs: Vec<&SceneObject> = ids.iter().filter_map(|id| scene.get(*id)).collect();
    if objs.is_empty() {
        return None;
    }
    let center = objs
        .iter()
        .map(|o| o.transform.translation)
        .sum::<glam::Vec3>()
        / objs.len() as f32;
    let parent = objs[0]
        .parent
        .filter(|p| objs.iter().all(|o| o.parent == Some(*p)) && !ids.contains(p));
    let gid = ObjectId::new();
    let mut commands = vec![SceneCommand::Add {
        object: SceneObject {
            id: gid,
            name: name.into(),
            kind: ObjectKind::Group,
            transform: Transform::from_translation(center),
            parent,
        },
    }];
    // Only re-parent selected objects whose ancestors are not selected too.
    for o in &objs {
        let mut cur = o.parent;
        let mut nested = false;
        while let Some(p) = cur {
            if ids.contains(&p) {
                nested = true;
                break;
            }
            cur = scene.get(p).and_then(|x| x.parent);
        }
        if !nested {
            commands.push(SceneCommand::SetParent {
                id: o.id,
                parent: Some(gid),
            });
        }
    }
    Some((
        SceneCommand::Batch {
            label: "group".into(),
            commands,
        },
        gid,
    ))
}

/// Dissolves the selected groups: their children move to the group's
/// parent, the groups are removed. Returns the command and the former
/// children (new selection).
pub fn ungroup(scene: &Scene, ids: &[ObjectId]) -> Option<(SceneCommand, Vec<ObjectId>)> {
    let mut commands = Vec::new();
    let mut children = Vec::new();
    for id in ids {
        let Some(g) = scene.get(*id) else { continue };
        if g.kind != ObjectKind::Group {
            continue;
        }
        for c in scene.objects.iter().filter(|o| o.parent == Some(*id)) {
            commands.push(SceneCommand::SetParent {
                id: c.id,
                parent: g.parent,
            });
            children.push(c.id);
        }
        commands.push(SceneCommand::Remove { id: *id });
    }
    (!commands.is_empty()).then(|| {
        (
            SceneCommand::Batch {
                label: "ungroup".into(),
                commands,
            },
            children,
        )
    })
}

/// Scene objects in tree order with their depth (parents before children).
pub fn tree_order(scene: &Scene) -> Vec<(usize, &SceneObject)> {
    let present: std::collections::HashSet<ObjectId> = scene.objects.iter().map(|o| o.id).collect();
    let mut out = Vec::with_capacity(scene.objects.len());
    fn rec<'a>(
        scene: &'a Scene,
        o: &'a SceneObject,
        depth: usize,
        out: &mut Vec<(usize, &'a SceneObject)>,
    ) {
        out.push((depth, o));
        for c in scene.objects.iter().filter(|c| c.parent == Some(o.id)) {
            rec(scene, c, depth + 1, out);
        }
    }
    for o in &scene.objects {
        if o.parent.is_none_or(|p| !present.contains(&p)) {
            rec(scene, o, 0, &mut out);
        }
    }
    out
}

/// Turns gizmo drags into one undo step each.
pub fn apply_transform_commits(
    mut commits: MessageReader<TransformCommit>,
    mut scene: ResMut<SceneResource>,
    mut history: ResMut<EditorHistory>,
) {
    for c in commits.read() {
        let mut commands = Vec::with_capacity(c.changes.len());
        for (id, before, after) in &c.changes {
            if let Some(o) = scene.0.get_mut(*id) {
                o.transform = *before;
            }
            commands.push(SceneCommand::SetTransform {
                id: *id,
                transform: *after,
            });
        }
        execute(
            &mut scene,
            &mut history,
            SceneCommand::Batch {
                label: c.label.clone(),
                commands,
            },
        );
    }
}

/// Commits (or drops) interactively placed objects.
pub fn apply_placements(
    mut finished: MessageReader<PlacementFinished>,
    mut scene: ResMut<SceneResource>,
    mut history: ResMut<EditorHistory>,
    mut selection: ResMut<Selection>,
) {
    for f in finished.read() {
        let Some(idx) = scene.0.objects.iter().position(|o| o.id == f.id) else {
            continue;
        };
        let object = scene.0.objects.remove(idx);
        if f.placed {
            execute(&mut scene, &mut history, SceneCommand::Add { object });
            selection.set(Some(f.id));
        } else {
            selection.remove(f.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::DmxAddress;

    fn fixture(scene: &mut Scene) -> ObjectId {
        scene.add(
            "Spot",
            ObjectKind::Fixture {
                fixture_type: "generic/generic-moving-spot".into(),
                mode: "Standard".into(),
                address: Some(DmxAddress::new(0, 1).unwrap()),
                fid: Some(1),
            },
            Transform::default(),
        )
    }

    #[test]
    fn duplicate_group_with_children() {
        let mut s = Scene::default();
        let g = s.add("Truss", ObjectKind::Group, Transform::default());
        let f = fixture(&mut s);
        s.get_mut(f).unwrap().parent = Some(g);
        let (cmd, roots) = duplicate(&s, &[g]).unwrap();
        s.apply(cmd).unwrap();
        assert_eq!(s.objects.len(), 4);
        let copy = s.get(roots[0]).unwrap();
        assert_eq!(copy.name, "Truss copy");
        let child = s
            .objects
            .iter()
            .find(|o| o.parent == Some(copy.id))
            .unwrap();
        assert!(matches!(
            child.kind,
            ObjectKind::Fixture {
                address: None,
                fid: None,
                ..
            }
        ));
        let (cmd, _) = duplicate(&s, &[g]).unwrap();
        s.apply(cmd).unwrap();
        assert!(s.objects.iter().any(|o| o.name == "Truss copy 2"));
    }

    #[test]
    fn delete_group_and_ungroup() {
        let mut s = Scene::default();
        let a = fixture(&mut s);
        let b = fixture(&mut s);
        let (cmd, gid) = group(&s, &[a, b], "G").unwrap();
        s.apply(cmd).unwrap();
        assert_eq!(s.get(a).unwrap().parent, Some(gid));
        let order = tree_order(&s);
        assert_eq!(order[0].1.id, gid);
        assert_eq!(order[1].0, 1);
        let (cmd, kids) = ungroup(&s, &[gid]).unwrap();
        s.apply(cmd).unwrap();
        assert_eq!(kids.len(), 2);
        assert!(s.get(gid).is_none());
        assert_eq!(s.get(a).unwrap().parent, None);
        let (cmd, gid) = group(&s, &[a, b], "G").unwrap();
        s.apply(cmd).unwrap();
        s.apply(delete(&s, &[gid]).unwrap()).unwrap();
        assert!(s.objects.is_empty());
    }
}
