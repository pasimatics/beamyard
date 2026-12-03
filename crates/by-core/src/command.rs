//! Undoable scene commands.
//!
//! Every change to a [`Scene`] — from the editor UI, the MCP server or a
//! remote control client — goes through a [`SceneCommand`]. Commands are
//! serializable so they can be sent over the wire (see `docs/mcp.md`).

use crate::dmx::DmxAddress;
use crate::scene::{ObjectId, ObjectKind, Scene, SceneObject, Transform};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SceneCommand {
    /// Add an object. `object.id` is kept, so callers can reference it in
    /// later commands of the same batch.
    Add {
        object: SceneObject,
    },
    Remove {
        id: ObjectId,
    },
    SetTransform {
        id: ObjectId,
        transform: Transform,
    },
    Rename {
        id: ObjectId,
        name: String,
    },
    SetParent {
        id: ObjectId,
        parent: Option<ObjectId>,
    },
    /// Patch or unpatch a fixture. Ignored fields stay unchanged.
    SetPatch {
        id: ObjectId,
        address: Option<DmxAddress>,
        fid: Option<u32>,
    },
    /// Switch a fixture to another DMX mode (GDTF mode name / RDM personality).
    SetFixtureMode {
        id: ObjectId,
        mode: String,
    },
    /// Several commands applied (and undone) as one step.
    Batch {
        label: String,
        commands: Vec<SceneCommand>,
    },
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CommandError {
    #[error("object {0:?} not found")]
    NotFound(ObjectId),
    #[error("object {0:?} already exists")]
    DuplicateId(ObjectId),
    #[error("object {0:?} is not a fixture")]
    NotAFixture(ObjectId),
    #[error("parenting {0:?} would create a cycle")]
    Cycle(ObjectId),
}

impl Scene {
    fn index_of(&self, id: ObjectId) -> Result<usize, CommandError> {
        self.objects
            .iter()
            .position(|o| o.id == id)
            .ok_or(CommandError::NotFound(id))
    }

    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut SceneObject> {
        self.objects.iter_mut().find(|o| o.id == id)
    }

    /// Apply a command and return its inverse (for undo).
    /// On error the scene is left unchanged.
    pub fn apply(&mut self, cmd: SceneCommand) -> Result<SceneCommand, CommandError> {
        use SceneCommand::*;
        match cmd {
            Add { object } => {
                if self.get(object.id).is_some() {
                    return Err(CommandError::DuplicateId(object.id));
                }
                let id = object.id;
                self.objects.push(object);
                Ok(Remove { id })
            }
            Remove { id } => {
                let idx = self.index_of(id)?;
                // Children are re-parented to the removed object's parent.
                let parent = self.objects[idx].parent;
                let mut inverse = Vec::new();
                for o in self.objects.iter_mut().filter(|o| o.parent == Some(id)) {
                    inverse.push(SetParent {
                        id: o.id,
                        parent: Some(id),
                    });
                    o.parent = parent;
                }
                let object = self.objects.remove(idx);
                inverse.insert(0, Add { object });
                Ok(Batch {
                    label: "undo remove".into(),
                    commands: inverse,
                })
            }
            SetTransform { id, transform } => {
                let o = self.get_mut(id).ok_or(CommandError::NotFound(id))?;
                let old = std::mem::replace(&mut o.transform, transform);
                Ok(SetTransform { id, transform: old })
            }
            Rename { id, name } => {
                let o = self.get_mut(id).ok_or(CommandError::NotFound(id))?;
                let old = std::mem::replace(&mut o.name, name);
                Ok(Rename { id, name: old })
            }
            SetParent { id, parent } => {
                self.index_of(id)?;
                if let Some(p) = parent {
                    self.index_of(p)?;
                    // Walk up from the new parent; hitting `id` means a cycle.
                    let mut cur = Some(p);
                    while let Some(c) = cur {
                        if c == id {
                            return Err(CommandError::Cycle(id));
                        }
                        cur = self.get(c).and_then(|o| o.parent);
                    }
                }
                let o = self.get_mut(id).expect("checked above");
                let old = std::mem::replace(&mut o.parent, parent);
                Ok(SetParent { id, parent: old })
            }
            SetPatch { id, address, fid } => {
                let o = self.get_mut(id).ok_or(CommandError::NotFound(id))?;
                match &mut o.kind {
                    ObjectKind::Fixture {
                        address: a, fid: f, ..
                    } => {
                        let old_a = std::mem::replace(a, address);
                        let old_f = std::mem::replace(f, fid);
                        Ok(SetPatch {
                            id,
                            address: old_a,
                            fid: old_f,
                        })
                    }
                    _ => Err(CommandError::NotAFixture(id)),
                }
            }
            SetFixtureMode { id, mode } => {
                let o = self.get_mut(id).ok_or(CommandError::NotFound(id))?;
                match &mut o.kind {
                    ObjectKind::Fixture { mode: m, .. } => {
                        let old = std::mem::replace(m, mode);
                        Ok(SetFixtureMode { id, mode: old })
                    }
                    _ => Err(CommandError::NotAFixture(id)),
                }
            }
            Batch { label, commands } => {
                let mut inverses = Vec::with_capacity(commands.len());
                for c in commands {
                    match self.apply(c) {
                        Ok(inv) => inverses.push(inv),
                        Err(e) => {
                            // Roll back what was applied so far.
                            for inv in inverses.into_iter().rev() {
                                let _ = self.apply(inv);
                            }
                            return Err(e);
                        }
                    }
                }
                inverses.reverse();
                Ok(Batch {
                    label,
                    commands: inverses,
                })
            }
        }
    }
}

/// Undo/redo history around a scene.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<SceneCommand>,
    redo: Vec<SceneCommand>,
}

impl History {
    pub fn execute(&mut self, scene: &mut Scene, cmd: SceneCommand) -> Result<(), CommandError> {
        let inv = scene.apply(cmd)?;
        self.undo.push(inv);
        self.redo.clear();
        Ok(())
    }

    pub fn undo(&mut self, scene: &mut Scene) -> Result<bool, CommandError> {
        let Some(cmd) = self.undo.pop() else {
            return Ok(false);
        };
        let inv = scene.apply(cmd)?;
        self.redo.push(inv);
        Ok(true)
    }

    pub fn redo(&mut self, scene: &mut Scene) -> Result<bool, CommandError> {
        let Some(cmd) = self.redo.pop() else {
            return Ok(false);
        };
        let inv = scene.apply(cmd)?;
        self.undo.push(inv);
        Ok(true)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn obj(name: &str) -> SceneObject {
        SceneObject {
            id: ObjectId::new(),
            name: name.into(),
            kind: ObjectKind::Fixture {
                fixture_type: "generic/led-par".into(),
                mode: "Default".into(),
                address: None,
                fid: None,
            },
            transform: Transform::default(),
            parent: None,
        }
    }

    #[test]
    fn add_move_undo_redo() {
        let mut scene = Scene::default();
        let mut h = History::default();
        let o = obj("par");
        let id = o.id;
        h.execute(&mut scene, SceneCommand::Add { object: o })
            .unwrap();
        let t = Transform::from_translation(Vec3::new(1.0, 2.0, 3.0));
        h.execute(&mut scene, SceneCommand::SetTransform { id, transform: t })
            .unwrap();
        assert_eq!(scene.get(id).unwrap().transform, t);
        h.undo(&mut scene).unwrap();
        assert_eq!(scene.get(id).unwrap().transform, Transform::default());
        h.undo(&mut scene).unwrap();
        assert!(scene.get(id).is_none());
        h.redo(&mut scene).unwrap();
        h.redo(&mut scene).unwrap();
        assert_eq!(scene.get(id).unwrap().transform, t);
    }

    #[test]
    fn batch_rolls_back_on_error() {
        let mut scene = Scene::default();
        let o = obj("a");
        let missing = ObjectId::new();
        let err = scene.apply(SceneCommand::Batch {
            label: "x".into(),
            commands: vec![
                SceneCommand::Add { object: o },
                SceneCommand::Remove { id: missing },
            ],
        });
        assert!(err.is_err());
        assert!(scene.objects.is_empty());
    }

    #[test]
    fn remove_reparents_children_and_undo_restores() {
        let mut scene = Scene::default();
        let (p, c) = (obj("parent"), obj("child"));
        let (pid, cid) = (p.id, c.id);
        scene.apply(SceneCommand::Add { object: p }).unwrap();
        scene.apply(SceneCommand::Add { object: c }).unwrap();
        scene
            .apply(SceneCommand::SetParent {
                id: cid,
                parent: Some(pid),
            })
            .unwrap();
        let inv = scene.apply(SceneCommand::Remove { id: pid }).unwrap();
        assert_eq!(scene.get(cid).unwrap().parent, None);
        scene.apply(inv).unwrap();
        assert_eq!(scene.get(cid).unwrap().parent, Some(pid));
    }

    #[test]
    fn set_fixture_mode_and_undo() {
        let mut scene = Scene::default();
        let o = obj("spot");
        let id = o.id;
        scene.apply(SceneCommand::Add { object: o }).unwrap();
        let inv = scene
            .apply(SceneCommand::SetFixtureMode {
                id,
                mode: "Basic".into(),
            })
            .unwrap();
        let mode_of = |s: &Scene| match &s.get(id).unwrap().kind {
            ObjectKind::Fixture { mode, .. } => mode.clone(),
            _ => unreachable!(),
        };
        assert_eq!(mode_of(&scene), "Basic");
        scene.apply(inv).unwrap();
        assert_eq!(mode_of(&scene), "Default");
    }

    #[test]
    fn parent_cycle_rejected() {
        let mut scene = Scene::default();
        let (a, b) = (obj("a"), obj("b"));
        let (aid, bid) = (a.id, b.id);
        scene.apply(SceneCommand::Add { object: a }).unwrap();
        scene.apply(SceneCommand::Add { object: b }).unwrap();
        scene
            .apply(SceneCommand::SetParent {
                id: bid,
                parent: Some(aid),
            })
            .unwrap();
        assert_eq!(
            scene.apply(SceneCommand::SetParent {
                id: aid,
                parent: Some(bid)
            }),
            Err(CommandError::Cycle(aid))
        );
    }
}
