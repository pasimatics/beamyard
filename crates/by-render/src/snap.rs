//! Snapping math (grid, angles, library connectors) and the connector
//! cache.
//!
//! Everything here works in **core** coordinates (Z-up, meters) on
//! [`by_core::Transform`]s, so it is independent of Bevy's axes.

use bevy::math::{Quat, Vec3};
use bevy::platform::collections::HashMap;
use bevy::prelude::Resource;
use by_core::Transform as CoreTransform;
use by_library::{Catalog, Connector};

/// Rounds `v` to the nearest multiple of `step` (`step <= 0` = no snap).
pub fn snap_value(v: f32, step: f32) -> f32 {
    if step > 0.0 {
        (v / step).round() * step
    } else {
        v
    }
}

/// Snaps the components of `v` selected by `mask` (1 = snap) to `step`.
pub fn snap_components(v: Vec3, step: f32, mask: Vec3) -> Vec3 {
    Vec3::new(
        if mask.x != 0.0 {
            snap_value(v.x, step)
        } else {
            v.x
        },
        if mask.y != 0.0 {
            snap_value(v.y, step)
        } else {
            v.y
        },
        if mask.z != 0.0 {
            snap_value(v.z, step)
        } else {
            v.z
        },
    )
}

/// Rounds an angle (radians) to multiples of `step_deg` degrees.
pub fn snap_angle(rad: f32, step_deg: f32) -> f32 {
    if step_deg > 0.0 {
        let s = step_deg.to_radians();
        (rad / s).round() * s
    } else {
        rad
    }
}

/// A connector in world (core) space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldConnector {
    pub position: Vec3,
    /// Outward unit direction.
    pub direction: Vec3,
}

/// Transforms an item-local connector by the item's world transform.
pub fn connector_to_world(t: &CoreTransform, c: &Connector) -> WorldConnector {
    WorldConnector {
        position: t.translation + t.rotation * (t.scale * c.position),
        direction: (t.rotation * c.direction).normalize_or(Vec3::Z),
    }
}

/// Result of [`mate`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MateResult {
    /// New transform of the moving item.
    pub transform: CoreTransform,
    /// The target connector the item snapped to.
    pub target: WorldConnector,
    /// Index of the moving item's connector that mated.
    pub connector: usize,
    /// Distance between the connectors before snapping (m).
    pub distance: f32,
}

/// Transform that makes connector `c` of an item with transform `t` mate
/// with `target`: positions coincide and directions are opposite. The
/// rotation changes minimally (shortest arc).
pub fn mate_transform(t: &CoreTransform, c: &Connector, target: &WorldConnector) -> CoreTransform {
    let cur = connector_to_world(t, c);
    let q = Quat::from_rotation_arc(cur.direction, -target.direction);
    let rotation = (q * t.rotation).normalize();
    let translation = target.position - rotation * (t.scale * c.position);
    CoreTransform {
        translation,
        rotation,
        scale: t.scale,
    }
}

/// Finds the best connector pair between a moving item (transform `t`,
/// local `connectors`) and `targets` (world connectors of other items).
///
/// A pair qualifies when the connectors are closer than `max_distance`
/// and their directions are at least roughly opposite
/// (`dot <= -min_opposition`, e.g. `0.5` ≈ within 60° of opposite).
/// The closest qualifying pair wins (ties: better aligned).
pub fn mate(
    t: &CoreTransform,
    connectors: &[Connector],
    targets: &[WorldConnector],
    max_distance: f32,
    min_opposition: f32,
) -> Option<MateResult> {
    let mut best: Option<(f32, MateResult)> = None;
    for (i, c) in connectors.iter().enumerate() {
        let wc = connector_to_world(t, c);
        for target in targets {
            let d = wc.position.distance(target.position);
            if d > max_distance {
                continue;
            }
            let dot = wc.direction.dot(target.direction);
            if dot > -min_opposition {
                continue;
            }
            // Distance dominates; alignment breaks ties.
            let score = d + (1.0 + dot) * 0.01;
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((
                    score,
                    MateResult {
                        transform: mate_transform(t, c, target),
                        target: *target,
                        connector: i,
                        distance: d,
                    },
                ));
            }
        }
    }
    best.map(|(_, r)| r)
}

/// Applies the rigid motion that took `from` to `to` to another transform
/// (used to move a whole selection along with its snapped primary item).
pub fn carry_along(
    from: &CoreTransform,
    to: &CoreTransform,
    other: &CoreTransform,
) -> CoreTransform {
    let dq = (to.rotation * from.rotation.inverse()).normalize();
    CoreTransform {
        translation: to.translation + dq * (other.translation - from.translation),
        rotation: (dq * other.rotation).normalize(),
        scale: other.scale,
    }
}

/// Library connectors per item id (generated once per item).
#[derive(Resource, Debug, Default)]
pub struct ConnectorCache {
    items: HashMap<String, Vec<Connector>>,
}

impl ConnectorCache {
    /// Connectors of a library item (empty for unknown items).
    pub fn get(&mut self, catalog: &Catalog, item: &str) -> &[Connector] {
        if !self.items.contains_key(item) {
            let conns = catalog
                .get(item)
                .map(|i| i.connectors())
                .unwrap_or_default();
            self.items.insert(item.to_string(), conns);
        }
        &self.items[item]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn grid_and_angle() {
        assert_eq!(snap_value(1.13, 0.25), 1.25);
        assert_eq!(snap_value(-0.6, 0.5), -0.5);
        assert_eq!(snap_value(0.37, 0.0), 0.37);
        assert_eq!(
            snap_components(Vec3::new(0.3, 0.7, 1.1), 1.0, Vec3::new(1.0, 0.0, 1.0)),
            Vec3::new(0.0, 0.7, 1.0)
        );
        assert!((snap_angle(0.30, 15.0) - 15f32.to_radians()).abs() < 1e-6);
        assert!((snap_angle(-0.14, 15.0) + 15f32.to_radians()).abs() < 1e-6);
    }

    fn truss_conns(len: f32) -> Vec<Connector> {
        vec![
            Connector::new("start", Vec3::ZERO, Vec3::NEG_X),
            Connector::new("end", Vec3::new(len, 0.0, 0.0), Vec3::X),
        ]
    }

    #[test]
    fn mates_two_truss_ends() {
        // Fixed segment from x=0..2.
        let fixed = CoreTransform::default();
        let targets: Vec<_> = truss_conns(2.0)
            .iter()
            .map(|c| connector_to_world(&fixed, c))
            .collect();
        // Moving segment roughly after it, slightly rotated and offset.
        let moving = CoreTransform {
            translation: Vec3::new(2.1, 0.05, 0.02),
            rotation: Quat::from_rotation_z(0.2),
            scale: Vec3::ONE,
        };
        let r = mate(&moving, &truss_conns(2.0), &targets, 0.3, 0.5).unwrap();
        assert_eq!(r.connector, 0);
        assert!(close(r.transform.translation, Vec3::new(2.0, 0.0, 0.0)));
        assert!(close(r.transform.rotation * Vec3::X, Vec3::X));
        // Mated: positions coincide, directions opposite.
        let wc = connector_to_world(&r.transform, &truss_conns(2.0)[0]);
        assert!(close(wc.position, r.target.position));
        assert!((wc.direction.dot(r.target.direction) + 1.0).abs() < 1e-4);
    }

    #[test]
    fn rejects_far_or_same_direction() {
        let fixed = CoreTransform::default();
        let targets: Vec<_> = truss_conns(2.0)
            .iter()
            .map(|c| connector_to_world(&fixed, c))
            .collect();
        let far = CoreTransform::from_translation(Vec3::new(3.0, 0.0, 0.0));
        assert!(mate(&far, &truss_conns(2.0), &targets, 0.3, 0.5).is_none());
        // Reversed segment ending at x=2 with its end pointing +X too:
        // the "end" connectors point the same way and must not mate.
        let reversed = CoreTransform {
            translation: Vec3::new(4.0, 0.0, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::PI),
            scale: Vec3::ONE,
        };
        // Its "end" is at x=2 pointing −X → opposite of fixed "end" (+X): ok.
        let r = mate(&reversed, &truss_conns(2.0), &targets, 0.3, 0.5).unwrap();
        assert_eq!(r.connector, 1);
        let pointing_same = CoreTransform {
            translation: Vec3::new(2.0, 0.0, 0.0),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::ONE,
        };
        // start at x=2 pointing −Y: perpendicular to +X → rejected.
        assert!(
            mate(
                &pointing_same,
                &truss_conns(2.0)[..1],
                &targets[1..],
                0.3,
                0.5
            )
            .is_none()
        );
    }

    #[test]
    fn carry_keeps_relative_pose() {
        let from = CoreTransform::from_translation(Vec3::new(1.0, 0.0, 0.0));
        let to = CoreTransform {
            translation: Vec3::new(1.0, 1.0, 0.0),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            scale: Vec3::ONE,
        };
        let other = CoreTransform::from_translation(Vec3::new(2.0, 0.0, 0.0));
        let moved = carry_along(&from, &to, &other);
        assert!(close(moved.translation, Vec3::new(1.0, 2.0, 0.0)));
    }

    #[test]
    fn cache_uses_catalog() {
        let catalog = Catalog::builtin();
        let mut cache = ConnectorCache::default();
        assert!(!cache.get(&catalog, "truss/f34/2000").is_empty());
        assert!(cache.get(&catalog, "nope").is_empty());
    }
}
