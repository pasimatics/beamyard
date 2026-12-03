//! Color helpers: canonical additive primaries and black-body tints.

/// Linear RGB of the canonical color for a GDTF additive color attribute
/// suffix (`ColorAdd_<suffix>` / `ColorRGB_<suffix>`).
pub(crate) fn additive_primary(suffix: &str) -> Option<[f32; 3]> {
    Some(match suffix {
        "R" | "Red" => [1.0, 0.0, 0.0],
        "G" | "Green" => [0.0, 1.0, 0.0],
        "B" | "Blue" => [0.0, 0.0, 1.0],
        "W" | "White" | "CW" | "WW" => [1.0, 1.0, 1.0],
        "C" | "Cyan" => [0.0, 1.0, 1.0],
        "M" | "Magenta" => [1.0, 0.0, 1.0],
        "Y" | "Yellow" => [1.0, 1.0, 0.0],
        "A" | "Amber" => [1.0, 0.45, 0.0],
        "UV" => [0.25, 0.0, 1.0],
        "RY" => [1.0, 0.5, 0.0],
        "GY" | "Lime" => [0.5, 1.0, 0.0],
        "GC" => [0.0, 1.0, 0.5],
        "BC" => [0.0, 0.5, 1.0],
        "BM" | "Indigo" => [0.5, 0.0, 1.0],
        "RM" => [1.0, 0.0, 0.5],
        _ => return None,
    })
}

/// Approximate linear RGB of a black body at `kelvin`, normalized so the
/// largest component is 1 (Tanner Helland's fit, linearized).
pub(crate) fn kelvin_to_rgb(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1000.0, 40000.0) / 100.0;
    let r = if t <= 66.0 {
        255.0
    } else {
        329.698_73 * (t - 60.0).powf(-0.133_204_76)
    };
    let g = if t <= 66.0 {
        99.470_8 * t.ln() - 161.119_57
    } else {
        288.122_16 * (t - 60.0).powf(-0.075_514_85)
    };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.517_73 * (t - 10.0).ln() - 305.044_8
    };
    let lin = |v: f32| (v.clamp(0.0, 255.0) / 255.0).powf(2.2);
    normalize([lin(r), lin(g), lin(b)])
}

/// Tint that shifts light of `native_k` to `target_k`.
pub(crate) fn ct_tint(native_k: f32, target_k: f32) -> [f32; 3] {
    let n = kelvin_to_rgb(native_k);
    let t = kelvin_to_rgb(target_k);
    normalize([
        t[0] / n[0].max(1e-4),
        t[1] / n[1].max(1e-4),
        t[2] / n[2].max(1e-4),
    ])
}

/// Scale so the largest component is 1 (black stays black).
pub(crate) fn normalize(c: [f32; 3]) -> [f32; 3] {
    let m = c[0].max(c[1]).max(c[2]);
    if m <= 1e-6 {
        [0.0; 3]
    } else {
        [c[0] / m, c[1] / m, c[2] / m]
    }
}

pub(crate) fn mul(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kelvin_tints() {
        let w = kelvin_to_rgb(6600.0);
        assert!(w.iter().all(|v| *v > 0.95), "{w:?}");
        let warm = kelvin_to_rgb(3000.0);
        assert_eq!(warm[0], 1.0);
        assert!(warm[2] < 0.5, "{warm:?}");
        let t = ct_tint(6500.0, 6500.0);
        assert!(t.iter().all(|v| (*v - 1.0).abs() < 1e-4));
        let t = ct_tint(6500.0, 3200.0);
        assert!(t[0] > t[1] && t[1] > t[2]);
    }
}
