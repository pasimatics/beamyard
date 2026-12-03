//! Where beams land: the floor and stage surfaces ("receivers").
//!
//! Beams stop at the first receiver along their axis (the floor plane or
//! the box of a stage element such as a deck) and the gobo projection
//! quad ([`crate::beam_material::BeamSpotMaterial`]) is placed on the hit
//! face, clipped to that face. Everything here is plain math on
//! [`BeamReceivers`], rebuilt every frame from the scene.

use crate::stage::FLOOR_HALF_SIZE;
use crate::{ObjectBounds, SceneObjectRef, SceneResource};
use bevy::math::Affine3A;
use bevy::prelude::*;
use by_core::ObjectKind;

/// Library item ids below this prefix receive light (decks, risers …).
pub const RECEIVER_ITEM_PREFIX: &str = "stage/";

/// One receiving box (world transform of its local bounds).
#[derive(Debug, Clone, Copy)]
pub struct ReceiverBox {
    pub world_from_local: Affine3A,
    pub local_from_world: Affine3A,
    pub min: Vec3,
    pub max: Vec3,
}

/// Surfaces beams land on, besides the floor plane `y = 0`.
#[derive(Resource, Debug, Default, Clone)]
pub struct BeamReceivers {
    pub boxes: Vec<ReceiverBox>,
}

/// A rectangular face a beam hits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReceiverHit {
    /// Distance along the ray.
    pub t: f32,
    /// Unit normal of the face (world).
    pub normal: Vec3,
    /// A point on the face plane (the hit point).
    pub point: Vec3,
    /// Face center and its two half-extent vectors (world, in the plane).
    pub face_center: Vec3,
    pub face_u: Vec3,
    pub face_v: Vec3,
}

impl ReceiverHit {
    /// Plane as `(normal, w)` with `normal·p + w = 0` on the face.
    pub fn plane(&self) -> Vec4 {
        self.normal.extend(-self.normal.dot(self.point))
    }
}

/// Collects stage elements as receivers.
pub fn collect_receivers(
    scene: Res<SceneResource>,
    objects: Query<(&SceneObjectRef, &ObjectBounds, &GlobalTransform)>,
    mut receivers: ResMut<BeamReceivers>,
) {
    receivers.boxes.clear();
    for (r, b, gt) in &objects {
        let Some(obj) = scene.0.get(r.0) else {
            continue;
        };
        let ObjectKind::LibraryItem { item } = &obj.kind else {
            continue;
        };
        if !item.starts_with(RECEIVER_ITEM_PREFIX) {
            continue;
        }
        let world_from_local = gt.affine();
        receivers.boxes.push(ReceiverBox {
            world_from_local,
            local_from_world: world_from_local.inverse(),
            min: b.min,
            max: b.max,
        });
    }
}

/// Ray vs. local AABB (slab test). Returns entry distance and the local
/// face normal axis/sign of the entry face.
fn ray_aabb(o: Vec3, d: Vec3, min: Vec3, max: Vec3) -> Option<(f32, usize, f32)> {
    let mut t0 = f32::NEG_INFINITY;
    let mut t1 = f32::INFINITY;
    let mut axis = 0;
    let mut sign = 1.0;
    for i in 0..3 {
        if d[i].abs() < 1e-9 {
            if o[i] < min[i] || o[i] > max[i] {
                return None;
            }
            continue;
        }
        let ta = (min[i] - o[i]) / d[i];
        let tb = (max[i] - o[i]) / d[i];
        let (near, far, s) = if ta < tb {
            (ta, tb, -1.0)
        } else {
            (tb, ta, 1.0)
        };
        if near > t0 {
            t0 = near;
            axis = i;
            sign = s;
        }
        t1 = t1.min(far);
    }
    (t0 <= t1 && t0 > 1e-4).then_some((t0, axis, sign))
}

impl BeamReceivers {
    /// First receiver hit along `origin + t·dir` within `max_t`, the floor
    /// plane included.
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<ReceiverHit> {
        let mut best: Option<ReceiverHit> = None;
        if dir.y < -1e-5 && origin.y > 0.0 {
            let t = origin.y / -dir.y;
            if t <= max_t {
                best = Some(ReceiverHit {
                    t,
                    normal: Vec3::Y,
                    point: origin + dir * t,
                    face_center: Vec3::ZERO,
                    face_u: Vec3::X * FLOOR_HALF_SIZE,
                    face_v: Vec3::Z * FLOOR_HALF_SIZE,
                });
            }
        }
        for b in &self.boxes {
            let lo = b.local_from_world.transform_point3(origin);
            let ld = b.local_from_world.transform_vector3(dir);
            // `ld` is not unit length when scaled; t stays a world parameter.
            let Some((t, axis, sign)) = ray_aabb(lo, ld, b.min, b.max) else {
                continue;
            };
            if t > max_t || best.is_some_and(|h| h.t <= t) {
                continue;
            }
            let mut ln = Vec3::ZERO;
            ln[axis] = sign;
            let (ua, va) = ((axis + 1) % 3, (axis + 2) % 3);
            let center_l = (b.min + b.max) * 0.5;
            let mut face_c = center_l;
            face_c[axis] = if sign > 0.0 { b.max[axis] } else { b.min[axis] };
            let half = (b.max - b.min) * 0.5;
            let mut u = Vec3::ZERO;
            u[ua] = half[ua];
            let mut v = Vec3::ZERO;
            v[va] = half[va];
            let w = &b.world_from_local;
            let normal = w
                .matrix3
                .inverse()
                .transpose()
                .mul_vec3(ln)
                .normalize_or(Vec3::Y);
            best = Some(ReceiverHit {
                t,
                normal,
                point: origin + dir * t,
                face_center: w.transform_point3(face_c),
                face_u: w.transform_vector3(u),
                face_v: w.transform_vector3(v),
            });
        }
        best
    }
}

/// Unit directions on the edge of a cone around `axis` (`right`/`up` span
/// the lateral plane) with half-angle tangent `tan_half`.
pub fn cone_edge_dirs(axis: Vec3, right: Vec3, up: Vec3, tan_half: f32, n: usize) -> Vec<Vec3> {
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            (axis + (right * a.cos() + up * a.sin()) * tan_half).normalize()
        })
        .collect()
}

/// Footprint of a cone on a hit face: the drawn beam length (farthest edge
/// hit, measured along the axis) and the projection quad as
/// `(center, half_u, half_v)` clipped to the face. `None` for the quad when
/// the footprint misses the face.
pub fn footprint(
    hit: &ReceiverHit,
    origin: Vec3,
    axis: Vec3,
    edges: &[Vec3],
    max_len: f32,
) -> (f32, Option<(Vec3, Vec3, Vec3)>) {
    let plane = hit.plane();
    let u_len = hit.face_u.length().max(1e-6);
    let v_len = hit.face_v.length().max(1e-6);
    let u = hit.face_u / u_len;
    let v = hit.face_v / v_len;
    let s0 = plane.truncate().dot(origin) + plane.w;
    let mut len = hit.t;
    let (mut umin, mut umax, mut vmin, mut vmax) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    let mut add = |p: Vec3| {
        let r = p - hit.face_center;
        let (pu, pv) = (r.dot(u), r.dot(v));
        umin = umin.min(pu);
        umax = umax.max(pu);
        vmin = vmin.min(pv);
        vmax = vmax.max(pv);
    };
    add(hit.point);
    for e in edges {
        let sd = plane.truncate().dot(*e);
        // Distance along this edge ray to the plane (or the max length).
        let t = if sd < -1e-5 {
            (-s0 / sd).min(max_len * 2.0)
        } else {
            max_len * 2.0
        };
        let p = origin + *e * t;
        len = len.max(axis.dot(p - origin));
        add(p - plane.truncate() * (plane.truncate().dot(p) + plane.w));
    }
    let len = len.clamp(0.05, max_len);
    umin = umin.max(-u_len);
    umax = umax.min(u_len);
    vmin = vmin.max(-v_len);
    vmax = vmax.min(v_len);
    if umin >= umax || vmin >= vmax {
        return (len, None);
    }
    let c = hit.face_center + u * (umin + umax) * 0.5 + v * (vmin + vmax) * 0.5;
    (
        len,
        Some((c, u * (umax - umin) * 0.5, v * (vmax - vmin) * 0.5)),
    )
}

/// World transform of a unit `Plane3d` quad (normal +Y, size 1 × 1) for a
/// projection rectangle, lifted slightly off the surface.
pub fn quad_transform(center: Vec3, half_u: Vec3, half_v: Vec3, normal: Vec3) -> Transform {
    let n = normal.normalize_or(Vec3::Y);
    let x = half_u.normalize_or(Vec3::X);
    let z = x.cross(n);
    let rot = Quat::from_mat3(&Mat3::from_cols(x, n, z));
    // `half_v` may point along −z; the extent is symmetric so only length matters.
    Transform {
        translation: center + n * 0.004,
        rotation: rot,
        scale: Vec3::new(2.0 * half_u.length(), 1.0, 2.0 * half_v.length()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck() -> BeamReceivers {
        // 2 × 1 m deck, 1 m high, local origin at its top center (like the
        // library decks: geometry below the origin).
        let w = Affine3A::from_translation(Vec3::new(0.0, 1.0, -1.0));
        BeamReceivers {
            boxes: vec![ReceiverBox {
                world_from_local: w,
                local_from_world: w.inverse(),
                min: Vec3::new(-1.0, -1.0, -0.5),
                max: Vec3::new(1.0, 0.0, 0.5),
            }],
        }
    }

    #[test]
    fn hits_floor_without_receivers() {
        let r = BeamReceivers::default();
        let h = r
            .raycast(Vec3::new(0.0, 6.0, 0.0), Vec3::NEG_Y, 30.0)
            .unwrap();
        assert!((h.t - 6.0).abs() < 1e-5);
        assert_eq!(h.normal, Vec3::Y);
        assert!(r.raycast(Vec3::new(0.0, 6.0, 0.0), Vec3::Y, 30.0).is_none());
    }

    #[test]
    fn hits_deck_top_before_floor() {
        let r = deck();
        let h = r
            .raycast(Vec3::new(0.2, 6.0, -1.0), Vec3::NEG_Y, 30.0)
            .unwrap();
        assert!((h.t - 5.0).abs() < 1e-4, "{h:?}");
        assert!((h.normal - Vec3::Y).length() < 1e-5);
        assert!((h.face_center - Vec3::new(0.0, 1.0, -1.0)).length() < 1e-5);
        // Beside the deck: floor.
        let h = r
            .raycast(Vec3::new(3.0, 6.0, -1.0), Vec3::NEG_Y, 30.0)
            .unwrap();
        assert!((h.t - 6.0).abs() < 1e-4);
    }

    #[test]
    fn footprint_is_clipped_to_face() {
        let r = deck();
        let o = Vec3::new(0.0, 6.0, -1.0);
        let h = r.raycast(o, Vec3::NEG_Y, 30.0).unwrap();
        // 30° half angle → radius ~2.9 m at 5 m: wider than the deck.
        let edges = cone_edge_dirs(Vec3::NEG_Y, Vec3::X, Vec3::Z, 30f32.to_radians().tan(), 16);
        let (len, quad) = footprint(&h, o, Vec3::NEG_Y, &edges, 30.0);
        assert!((len - 5.0).abs() < 1e-3);
        let (c, u, v) = quad.unwrap();
        assert!((c - Vec3::new(0.0, 1.0, -1.0)).length() < 1e-3);
        assert!((u.length() - 1.0).abs() < 1e-3 || (u.length() - 0.5).abs() < 1e-3);
        assert!(u.length() + v.length() <= 1.5 + 1e-3);
    }

    #[test]
    fn oblique_footprint_extends_length() {
        let r = BeamReceivers::default();
        let o = Vec3::new(0.0, 6.0, 0.0);
        let axis = Vec3::new(0.0, -1.0, 1.0).normalize();
        let right = Vec3::X;
        let up = right.cross(axis);
        let h = r.raycast(o, axis, 30.0).unwrap();
        let edges = cone_edge_dirs(axis, right, up, 0.15, 16);
        let (len, quad) = footprint(&h, o, axis, &edges, 30.0);
        assert!(len > h.t, "far edge is farther than the axis hit");
        assert!(quad.is_some());
    }

    #[test]
    fn quad_transform_lies_on_plane() {
        let t = quad_transform(Vec3::new(1.0, 0.0, 2.0), Vec3::X * 2.0, Vec3::Z, Vec3::Y);
        assert!((t.rotation * Vec3::Y - Vec3::Y).length() < 1e-5);
        assert!((t.scale - Vec3::new(4.0, 1.0, 2.0)).length() < 1e-5);
    }
}
