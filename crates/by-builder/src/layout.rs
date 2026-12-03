//! Moving, rotating, aligning and distributing objects.
//!
//! Transforms are world transforms, so all helpers apply to the selected
//! objects **and their descendants** (a moved group takes its children
//! along), each object only once.

use crate::{BuildError, BuildOutput, with_descendants};
use by_core::{ObjectId, Scene, SceneCommand, Transform};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// The selection plus all descendants, without duplicates.
pub fn expand(scene: &Scene, ids: &[ObjectId]) -> Result<Vec<ObjectId>, BuildError> {
    let mut out: Vec<ObjectId> = Vec::new();
    for id in ids {
        if scene.get(*id).is_none() {
            return Err(BuildError::NotFound(*id));
        }
        for d in with_descendants(scene, *id) {
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    Ok(out)
}

fn output(label: &str, commands: Vec<SceneCommand>, summary: String) -> BuildOutput {
    BuildOutput {
        command: SceneCommand::Batch {
            label: label.into(),
            commands,
        },
        group: None,
        created: Vec::new(),
        summary,
        warnings: Vec::new(),
    }
}

/// Moves objects (and descendants) by `delta`.
pub fn translate(scene: &Scene, ids: &[ObjectId], delta: Vec3) -> Result<BuildOutput, BuildError> {
    let all = expand(scene, ids)?;
    let cmds = all
        .iter()
        .map(|id| {
            let mut t = scene.get(*id).expect("expanded").transform;
            t.translation += delta;
            SceneCommand::SetTransform {
                id: *id,
                transform: t,
            }
        })
        .collect();
    Ok(output(
        "move objects",
        cmds,
        format!("moved {} object(s) by {delta}", all.len()),
    ))
}

/// Mean translation of the selected (not expanded) objects.
pub fn centroid(scene: &Scene, ids: &[ObjectId]) -> Option<Vec3> {
    let pts: Vec<Vec3> = ids
        .iter()
        .filter_map(|id| scene.get(*id))
        .map(|o| o.transform.translation)
        .collect();
    (!pts.is_empty()).then(|| pts.iter().sum::<Vec3>() / pts.len() as f32)
}

/// Rotates objects (and descendants) by `rotation` about `pivot`
/// (default: centroid of the selection).
pub fn rotate(
    scene: &Scene,
    ids: &[ObjectId],
    rotation: Quat,
    pivot: Option<Vec3>,
) -> Result<BuildOutput, BuildError> {
    let all = expand(scene, ids)?;
    let pivot = pivot.or_else(|| centroid(scene, ids)).unwrap_or(Vec3::ZERO);
    let cmds = all
        .iter()
        .map(|id| {
            let t = scene.get(*id).expect("expanded").transform;
            SceneCommand::SetTransform {
                id: *id,
                transform: Transform {
                    translation: pivot + rotation * (t.translation - pivot),
                    rotation: (rotation * t.rotation).normalize(),
                    scale: t.scale,
                },
            }
        })
        .collect();
    Ok(output(
        "rotate objects",
        cmds,
        format!("rotated {} object(s) about {pivot}", all.len()),
    ))
}

/// World axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    fn unit(self) -> Vec3 {
        match self {
            Axis::X => Vec3::X,
            Axis::Y => Vec3::Y,
            Axis::Z => Vec3::Z,
        }
    }
}

/// Alignment reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignTo {
    Min,
    Center,
    Max,
}

fn moves(
    scene: &Scene,
    label: &str,
    deltas: Vec<(ObjectId, Vec3)>,
) -> Result<BuildOutput, BuildError> {
    let mut cmds = Vec::new();
    let mut n = 0;
    for (id, d) in deltas {
        if d.length() < 1e-7 {
            continue;
        }
        n += 1;
        if let SceneCommand::Batch { commands, .. } = translate(scene, &[id], d)?.command {
            cmds.extend(commands);
        }
    }
    Ok(output(label, cmds, format!("{label}: {n} object(s) moved")))
}

/// Aligns the origins of the objects on `axis` to the min/center/max of
/// the selection.
pub fn align(
    scene: &Scene,
    ids: &[ObjectId],
    axis: Axis,
    to: AlignTo,
) -> Result<BuildOutput, BuildError> {
    let a = axis.unit();
    let vals: Vec<f32> = ids
        .iter()
        .map(|id| {
            scene
                .get(*id)
                .map(|o| o.transform.translation.dot(a))
                .ok_or(BuildError::NotFound(*id))
        })
        .collect::<Result<_, _>>()?;
    let (lo, hi) = vals
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), v| {
            (l.min(*v), h.max(*v))
        });
    let target = match to {
        AlignTo::Min => lo,
        AlignTo::Center => (lo + hi) / 2.0,
        AlignTo::Max => hi,
    };
    moves(
        scene,
        "align",
        ids.iter()
            .zip(vals)
            .map(|(id, v)| (*id, a * (target - v)))
            .collect(),
    )
}

/// Spaces the objects evenly on `axis` between the two outermost ones
/// (order along the axis is kept).
pub fn distribute(scene: &Scene, ids: &[ObjectId], axis: Axis) -> Result<BuildOutput, BuildError> {
    let a = axis.unit();
    let mut vals: Vec<(ObjectId, f32)> = ids
        .iter()
        .map(|id| {
            scene
                .get(*id)
                .map(|o| (*id, o.transform.translation.dot(a)))
                .ok_or(BuildError::NotFound(*id))
        })
        .collect::<Result<_, _>>()?;
    if vals.len() < 3 {
        return Ok(output(
            "distribute",
            Vec::new(),
            "distribute: need at least 3 objects".into(),
        ));
    }
    vals.sort_by(|x, y| x.1.total_cmp(&y.1));
    let (lo, hi) = (vals[0].1, vals[vals.len() - 1].1);
    let step = (hi - lo) / (vals.len() - 1) as f32;
    moves(
        scene,
        "distribute",
        vals.iter()
            .enumerate()
            .map(|(i, (id, v))| (*id, a * (lo + step * i as f32 - v)))
            .collect(),
    )
}

/// Snaps object origins to a grid of `size` meters on X and Y.
pub fn place_on_grid(
    scene: &Scene,
    ids: &[ObjectId],
    size: f32,
) -> Result<BuildOutput, BuildError> {
    if size <= 0.0 {
        return Err(BuildError::Invalid("grid size must be positive".into()));
    }
    let mut deltas = Vec::new();
    for id in ids {
        let p = scene
            .get(*id)
            .ok_or(BuildError::NotFound(*id))?
            .transform
            .translation;
        let snapped = Vec3::new(
            (p.x / size).round() * size,
            (p.y / size).round() * size,
            p.z,
        );
        deltas.push((*id, snapped - p));
    }
    moves(scene, "snap to grid", deltas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::ObjectKind;

    fn scene3() -> (Scene, Vec<ObjectId>) {
        let mut s = Scene::default();
        let ids = [0.0f32, 1.0, 5.0]
            .iter()
            .map(|x| {
                s.add(
                    "o",
                    ObjectKind::Group,
                    Transform::from_translation(Vec3::new(*x, *x * 0.1, 0.0)),
                )
            })
            .collect();
        (s, ids)
    }

    #[test]
    fn move_group_moves_children() {
        let (mut s, ids) = scene3();
        s.get_mut(ids[1]).unwrap().parent = Some(ids[0]);
        let out = translate(&s, &[ids[0], ids[1]], Vec3::Z).unwrap();
        s.apply(out.command).unwrap();
        assert_eq!(s.get(ids[1]).unwrap().transform.translation.z, 1.0);
        assert_eq!(s.get(ids[2]).unwrap().transform.translation.z, 0.0);
        assert!(translate(&s, &[ObjectId::new()], Vec3::Z).is_err());
    }

    #[test]
    fn rotate_about_pivot() {
        let (mut s, ids) = scene3();
        let out = rotate(
            &s,
            &[ids[2]],
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Some(Vec3::ZERO),
        )
        .unwrap();
        s.apply(out.command).unwrap();
        let p = s.get(ids[2]).unwrap().transform.translation;
        assert!((p - Vec3::new(-0.5, 5.0, 0.0)).length() < 1e-5);
    }

    #[test]
    fn align_distribute_grid() {
        let (mut s, ids) = scene3();
        s.apply(distribute(&s, &ids, Axis::X).unwrap().command)
            .unwrap();
        assert!((s.get(ids[1]).unwrap().transform.translation.x - 2.5).abs() < 1e-5);
        s.apply(align(&s, &ids, Axis::Y, AlignTo::Max).unwrap().command)
            .unwrap();
        assert!(
            ids.iter()
                .all(|id| (s.get(*id).unwrap().transform.translation.y - 0.5).abs() < 1e-5)
        );
        s.apply(place_on_grid(&s, &ids, 1.0).unwrap().command)
            .unwrap();
        assert!((s.get(ids[1]).unwrap().transform.translation.x - 3.0).abs() < 1e-5);
    }
}
