//! Editor selection (multi-select) and editor-only object visibility.

use crate::{SceneObjectRef, SceneResource};
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use by_core::{ObjectId, Scene};

/// Selected scene objects in selection order. The last one is the
/// *primary* object (shown in the property panel, gizmo pivot / axes).
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct Selection {
    ids: Vec<ObjectId>,
}

impl Selection {
    /// A selection of one object (or nothing).
    pub fn single(id: Option<ObjectId>) -> Self {
        Self {
            ids: id.into_iter().collect(),
        }
    }

    /// The primary (most recently selected) object.
    pub fn primary(&self) -> Option<ObjectId> {
        self.ids.last().copied()
    }

    /// All selected objects in selection order.
    pub fn ids(&self) -> &[ObjectId] {
        &self.ids
    }

    pub fn contains(&self, id: ObjectId) -> bool {
        self.ids.contains(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Replaces the selection by one object (or clears it).
    pub fn set(&mut self, id: Option<ObjectId>) {
        self.ids.clear();
        self.ids.extend(id);
    }

    /// Replaces the selection by `ids` (duplicates removed, last = primary).
    pub fn set_many(&mut self, ids: impl IntoIterator<Item = ObjectId>) {
        self.ids.clear();
        for id in ids {
            self.add(id);
        }
    }

    /// Adds `id` and makes it primary.
    pub fn add(&mut self, id: ObjectId) {
        self.ids.retain(|i| *i != id);
        self.ids.push(id);
    }

    /// Adds `id` if not selected, removes it otherwise.
    pub fn toggle(&mut self, id: ObjectId) {
        if self.contains(id) {
            self.ids.retain(|i| *i != id);
        } else {
            self.ids.push(id);
        }
    }

    pub fn remove(&mut self, id: ObjectId) {
        self.ids.retain(|i| *i != id);
    }

    pub fn clear(&mut self) {
        self.ids.clear();
    }

    pub fn retain(&mut self, f: impl FnMut(&ObjectId) -> bool) {
        self.ids.retain(f);
    }

    /// The selected objects plus all their descendants (each once, in
    /// scene order of discovery). Objects not in `scene` are skipped.
    pub fn with_descendants(&self, scene: &Scene) -> Vec<ObjectId> {
        expand_descendants(scene, &self.ids)
    }
}

/// `roots` plus all their descendants, each once.
pub fn expand_descendants(scene: &Scene, roots: &[ObjectId]) -> Vec<ObjectId> {
    let mut out: Vec<ObjectId> = Vec::new();
    let mut seen: HashSet<ObjectId> = HashSet::default();
    for r in roots {
        if scene.get(*r).is_some() && seen.insert(*r) {
            out.push(*r);
        }
    }
    let mut i = 0;
    while i < out.len() {
        let cur = out[i];
        for o in &scene.objects {
            if o.parent == Some(cur) && seen.insert(o.id) {
                out.push(o.id);
            }
        }
        i += 1;
    }
    out
}

/// Objects hidden in the viewport (editor state, not saved in the scene).
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct HiddenObjects(pub HashSet<ObjectId>);

/// Applies [`HiddenObjects`] to the scene object root entities and drops
/// ids that left the scene.
pub fn apply_hidden(
    scene: Res<SceneResource>,
    mut hidden: ResMut<HiddenObjects>,
    mut roots: Query<(&SceneObjectRef, &mut Visibility)>,
) {
    if scene.is_changed() && !hidden.0.is_empty() {
        let present: HashSet<ObjectId> = scene.0.objects.iter().map(|o| o.id).collect();
        if hidden.0.iter().any(|id| !present.contains(id)) {
            hidden.0.retain(|id| present.contains(id));
        }
    }
    for (r, mut vis) in &mut roots {
        let want = if hidden.0.contains(&r.0) {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *vis != want {
            *vis = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::{ObjectKind, Transform};

    #[test]
    fn selection_ops() {
        let (a, b, c) = (ObjectId::new(), ObjectId::new(), ObjectId::new());
        let mut s = Selection::single(Some(a));
        assert_eq!(s.primary(), Some(a));
        s.toggle(b);
        assert_eq!(s.ids(), &[a, b]);
        s.add(a);
        assert_eq!(s.ids(), &[b, a]);
        s.toggle(a);
        assert_eq!(s.primary(), Some(b));
        s.set_many([c, b, c]);
        assert_eq!(s.ids(), &[b, c]);
        s.set(None);
        assert!(s.is_empty());
    }

    #[test]
    fn descendants() {
        let mut scene = Scene::default();
        let g = scene.add("g", ObjectKind::Group, Transform::default());
        let x = scene.add("x", ObjectKind::Group, Transform::default());
        let y = scene.add("y", ObjectKind::Group, Transform::default());
        scene.get_mut(x).unwrap().parent = Some(g);
        scene.get_mut(y).unwrap().parent = Some(x);
        assert_eq!(expand_descendants(&scene, &[x, g]), vec![x, g, y]);
    }
}
