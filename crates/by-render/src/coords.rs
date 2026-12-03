//! Conversion between the core coordinate system and Bevy's.
//!
//! Core (`by-core`, MVR, GDTF): meters, **Z-up, right-handed**.
//! Bevy: meters, **Y-up, right-handed**.
//!
//! The conversion is a rotation of −90° about the X axis (ADR 0003):
//! `(x, y, z)_core → (x, z, −y)_bevy`. Core +Y ("upstage") becomes Bevy −Z
//! (Bevy's forward), core +Z (up) becomes Bevy +Y.
//!
//! This is the **only** place where the two systems meet.

use bevy::math::{Quat, Vec3};
use bevy::prelude::Transform;
use std::f32::consts::FRAC_PI_2;

/// Rotation that maps core space into Bevy space.
pub fn core_to_bevy_rotation() -> Quat {
    Quat::from_rotation_x(-FRAC_PI_2)
}

/// Convert a point or direction from core (Z-up) to Bevy (Y-up).
#[inline]
pub fn vec_to_bevy(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

/// Convert a point or direction from Bevy (Y-up) to core (Z-up).
#[inline]
pub fn vec_to_core(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.z, v.y)
}

/// Convert an array position (as found in mesh data) from core to Bevy.
#[inline]
pub fn arr_to_bevy(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], -v[1]]
}

/// Convert an orientation from core to Bevy (change of basis `C q C⁻¹`).
pub fn quat_to_bevy(q: Quat) -> Quat {
    let c = core_to_bevy_rotation();
    (c * q * c.inverse()).normalize()
}

/// Convert an orientation from Bevy to core.
pub fn quat_to_core(q: Quat) -> Quat {
    let c = core_to_bevy_rotation();
    (c.inverse() * q * c).normalize()
}

/// Convert a core transform into a Bevy [`Transform`].
///
/// Scale is applied along the object's own (core-local) axes, so the
/// per-axis scale has to be permuted as well (Y and Z swap; signs are
/// irrelevant for scale magnitudes).
pub fn transform_to_bevy(t: &by_core::Transform) -> Transform {
    Transform {
        translation: vec_to_bevy(t.translation),
        rotation: quat_to_bevy(t.rotation),
        scale: Vec3::new(t.scale.x, t.scale.z, t.scale.y),
    }
}

/// Convert a Bevy [`Transform`] back into a core transform.
pub fn transform_to_core(t: &Transform) -> by_core::Transform {
    by_core::Transform {
        translation: vec_to_core(t.translation),
        rotation: quat_to_core(t.rotation),
        scale: Vec3::new(t.scale.x, t.scale.z, t.scale.y),
    }
}

/// Core rotation from Euler angles in degrees (applied X, then Y, then Z,
/// i.e. `Rz * Ry * Rx`), as commonly shown in property editors.
pub fn core_rotation_from_euler_deg(euler: Vec3) -> Quat {
    Quat::from_euler(
        bevy::math::EulerRot::ZYX,
        euler.z.to_radians(),
        euler.y.to_radians(),
        euler.x.to_radians(),
    )
}

/// Inverse of [`core_rotation_from_euler_deg`].
pub fn core_rotation_to_euler_deg(q: Quat) -> Vec3 {
    let (z, y, x) = q.to_euler(bevy::math::EulerRot::ZYX);
    Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn axes_map_as_documented() {
        assert!(close(vec_to_bevy(Vec3::Z), Vec3::Y));
        assert!(close(vec_to_bevy(Vec3::Y), Vec3::NEG_Z));
        assert!(close(vec_to_bevy(Vec3::X), Vec3::X));
    }

    #[test]
    fn vec_matches_rotation() {
        let c = core_to_bevy_rotation();
        for v in [Vec3::new(1.0, 2.0, 3.0), Vec3::new(-4.0, 0.5, -2.0)] {
            assert!(close(c * v, vec_to_bevy(v)));
            assert!(close(vec_to_core(vec_to_bevy(v)), v));
        }
        assert_eq!(arr_to_bevy([1.0, 2.0, 3.0]), [1.0, 3.0, -2.0]);
    }

    #[test]
    fn rotation_change_of_basis() {
        // A 90° yaw in core (about Z) is a 90° yaw in Bevy (about Y).
        let q = Quat::from_rotation_z(FRAC_PI_2);
        let qb = quat_to_bevy(q);
        let expected = Quat::from_rotation_y(FRAC_PI_2);
        assert!(qb.angle_between(expected) < 1e-3);
        // Rotating a core vector then converting == converting then rotating.
        let v = Vec3::new(1.0, 2.0, 3.0);
        assert!(close(vec_to_bevy(q * v), qb * vec_to_bevy(v)));
        assert!(quat_to_core(qb).angle_between(q) < 1e-3);
    }

    #[test]
    fn transform_roundtrip() {
        let t = by_core::Transform {
            translation: Vec3::new(1.0, 2.0, 6.0),
            rotation: Quat::from_rotation_z(0.3) * Quat::from_rotation_x(0.2),
            scale: Vec3::new(1.0, 2.0, 3.0),
        };
        let b = transform_to_bevy(&t);
        assert!(close(b.translation, Vec3::new(1.0, 6.0, -2.0)));
        assert!(close(b.scale, Vec3::new(1.0, 3.0, 2.0)));
        let back = transform_to_core(&b);
        assert!(close(back.translation, t.translation));
        assert!(close(back.scale, t.scale));
        assert!(back.rotation.angle_between(t.rotation) < 1e-3);
    }

    #[test]
    fn euler_roundtrip() {
        let e = Vec3::new(10.0, -20.0, 45.0);
        let q = core_rotation_from_euler_deg(e);
        assert!(close(core_rotation_to_euler_deg(q), e));
    }
}
