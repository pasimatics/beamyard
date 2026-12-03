//! Value types shared by GDTF and MVR: DMX values, CIE colors, matrices.

use glam::{Affine3A, Mat3, Vec3, Vec3A};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// A GDTF DMX value such as `"128/1"` (value 128 at 1 byte resolution) or
/// `"65535/2"`.
///
/// When converted to another resolution, *byte mirroring* is used by default
/// (`255/1` in a 16-bit channel becomes `65535`), *byte shifting* when the
/// value carried the `s` suffix (`255/1s` → `65280`), as defined by the GDTF
/// spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct DmxValue {
    pub value: u32,
    /// Byte count the value is expressed in (1..=4). `0` means "native
    /// resolution of the channel" (legacy files without `/n`).
    pub bytes: u8,
    /// `true` for the `s` (byte shifting) suffix.
    pub byte_shift: bool,
}

impl DmxValue {
    pub const ZERO: DmxValue = DmxValue {
        value: 0,
        bytes: 1,
        byte_shift: false,
    };

    pub fn new(value: u32, bytes: u8) -> Self {
        Self {
            value,
            bytes,
            byte_shift: false,
        }
    }

    /// Maximum raw value for a channel with `bytes` bytes.
    pub fn max_for(bytes: u8) -> u32 {
        match bytes {
            0 => 0,
            1..=3 => (1u32 << (8 * bytes as u32)) - 1,
            _ => u32::MAX,
        }
    }

    /// Convert to a raw value at the given channel resolution.
    pub fn to_resolution(self, bytes: u8) -> u32 {
        let bytes = bytes.clamp(1, 4);
        if self.bytes == 0 || self.bytes == bytes {
            return self.value.min(Self::max_for(bytes));
        }
        let from = self.bytes.clamp(1, 4);
        let v = self.value.min(Self::max_for(from)) as u64;
        if bytes > from {
            let shift = 8 * (bytes - from) as u64;
            if self.byte_shift {
                (v << shift) as u32
            } else {
                // Byte mirroring: scale so that the max maps onto the max.
                let num = Self::max_for(bytes) as u64;
                let den = Self::max_for(from) as u64;
                (v * num / den) as u32
            }
        } else {
            (v >> (8 * (from - bytes) as u64)) as u32
        }
    }
}

impl FromStr for DmxValue {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let s = s.trim();
        if let Some((v, b)) = s.split_once('/') {
            let (b, byte_shift) = match b.trim().strip_suffix(['s', 'S']) {
                Some(rest) => (rest, true),
                None => (b.trim(), false),
            };
            let value: u32 = v.trim().parse().map_err(|_| ())?;
            let bytes: u8 = b.parse().map_err(|_| ())?;
            if bytes == 0 || bytes > 4 {
                return Err(());
            }
            Ok(Self {
                value,
                bytes,
                byte_shift,
            })
        } else {
            let value: u32 = s.parse().map_err(|_| ())?;
            Ok(Self {
                value,
                bytes: 0,
                byte_shift: false,
            })
        }
    }
}

impl fmt::Display for DmxValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.bytes == 0 {
            write!(f, "{}", self.value)
        } else {
            write!(
                f,
                "{}/{}{}",
                self.value,
                self.bytes,
                if self.byte_shift { "s" } else { "" }
            )
        }
    }
}

/// CIE 1931 xyY color as used throughout GDTF/MVR (`"x,y,Y"`, Y in 0..100).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorCie {
    pub x: f32,
    pub y: f32,
    #[serde(rename = "Y")]
    pub big_y: f32,
}

impl Default for ColorCie {
    /// D65 white point at full luminance (GDTF default).
    fn default() -> Self {
        Self::WHITE
    }
}

impl ColorCie {
    /// D65 white.
    pub const WHITE: ColorCie = ColorCie {
        x: 0.3127,
        y: 0.3290,
        big_y: 100.0,
    };

    /// Parse `"x,y,Y"` (also tolerates `;`, whitespace and missing Y).
    pub fn parse(s: &str) -> Option<Self> {
        let nums: Vec<f32> = s
            .split([',', ';', ' '])
            .filter(|p| !p.trim().is_empty())
            .map(|p| p.trim().parse::<f32>())
            .collect::<Result<_, _>>()
            .ok()?;
        match nums.as_slice() {
            [x, y] => Some(Self {
                x: *x,
                y: *y,
                big_y: 100.0,
            }),
            [x, y, big_y, ..] => Some(Self {
                x: *x,
                y: *y,
                big_y: *big_y,
            }),
            _ => None,
        }
    }

    /// CIE XYZ with Y scaled to 0..1.
    pub fn to_xyz(self) -> Vec3 {
        let big_y = self.big_y / 100.0;
        if self.y.abs() < 1e-6 {
            return Vec3::ZERO;
        }
        Vec3::new(
            self.x * big_y / self.y,
            big_y,
            (1.0 - self.x - self.y) * big_y / self.y,
        )
    }

    /// Linear sRGB (Rec.709 primaries, D65), including luminance (`Y/100`),
    /// negative components clamped to 0.
    pub fn to_linear_srgb(self) -> [f32; 3] {
        let v = self.to_xyz();
        let r = 3.240_454_2 * v.x - 1.537_138_5 * v.y - 0.498_531_4 * v.z;
        let g = -0.969_266 * v.x + 1.876_010_8 * v.y + 0.041_556 * v.z;
        let b = 0.055_643_4 * v.x - 0.204_025_9 * v.y + 1.057_225_2 * v.z;
        [r.max(0.0), g.max(0.0), b.max(0.0)]
    }

    /// Linear sRGB hue scaled so that the largest component is 1
    /// (luminance ignored). Black stays black.
    pub fn to_linear_srgb_normalized(self) -> [f32; 3] {
        let c = self.to_linear_srgb();
        let m = c[0].max(c[1]).max(c[2]);
        if m <= 1e-6 {
            [0.0; 3]
        } else {
            [c[0] / m, c[1] / m, c[2] / m]
        }
    }
}

/// Parse all `{…}` groups of comma-separated floats.
fn brace_groups(s: &str) -> Option<Vec<Vec<f32>>> {
    let mut groups = Vec::new();
    for part in s.split('{').skip(1) {
        let inner = part.split('}').next()?;
        let nums = inner
            .split([',', ';'])
            .filter(|p| !p.trim().is_empty())
            .map(|p| p.trim().parse::<f32>().ok())
            .collect::<Option<Vec<_>>>()?;
        groups.push(nums);
    }
    if groups.is_empty() {
        None
    } else {
        Some(groups)
    }
}

/// Parse a GDTF 4x4 matrix `"{u1,v1,w1,o1}{u2,v2,w2,o2}{u3,v3,w3,o3}{0,0,0,1}"`
/// (row-major) into an affine transform with translation in **meters**.
///
/// GDTF stores geometry offsets in meters. Some exporters write millimeters
/// or the translation in the last row instead of the last column; both are
/// detected heuristically (translations above 50 are treated as mm).
pub fn parse_gdtf_matrix(s: &str) -> Option<Affine3A> {
    let g = brace_groups(s)?;
    if g.len() < 3 || g.iter().take(3).any(|r| r.len() < 3) {
        return None;
    }
    let row = |i: usize, j: usize| g.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0.0);
    let rot = Mat3::from_cols(
        Vec3::new(row(0, 0), row(1, 0), row(2, 0)),
        Vec3::new(row(0, 1), row(1, 1), row(2, 1)),
        Vec3::new(row(0, 2), row(1, 2), row(2, 2)),
    );
    let mut t = Vec3::new(row(0, 3), row(1, 3), row(2, 3));
    let last_row = Vec3::new(row(3, 0), row(3, 1), row(3, 2));
    if t == Vec3::ZERO && last_row != Vec3::ZERO {
        // Column-major writer: translation in the 4th row.
        t = last_row;
    }
    if t.abs().max_element() > 50.0 {
        t /= 1000.0;
    }
    Some(Affine3A::from_mat3_translation(rot, t))
}

/// Parse a GDTF 3x3 rotation matrix `"{..}{..}{..}"` (row-major).
pub fn parse_gdtf_rotation(s: &str) -> Option<Mat3> {
    let g = brace_groups(s)?;
    if g.len() < 3 || g.iter().take(3).any(|r| r.len() < 3) {
        return None;
    }
    Some(Mat3::from_cols(
        Vec3::new(g[0][0], g[1][0], g[2][0]),
        Vec3::new(g[0][1], g[1][1], g[2][1]),
        Vec3::new(g[0][2], g[1][2], g[2][2]),
    ))
}

/// Parse an MVR matrix `"{u1,u2,u3}{v1,v2,v3}{w1,w2,w3}{o1,o2,o3}"`
/// (column vectors, offset in **millimeters**) into an affine transform with
/// translation in meters.
pub fn parse_mvr_matrix(s: &str) -> Option<Affine3A> {
    let g = brace_groups(s)?;
    let col = |i: usize| -> Option<Vec3A> {
        let c = g.get(i)?;
        Some(Vec3A::new(*c.first()?, *c.get(1)?, *c.get(2)?))
    };
    match g.len() {
        4 => Some(Affine3A::from_cols(
            col(0)?,
            col(1)?,
            col(2)?,
            col(3)? / 1000.0,
        )),
        // Some writers emit a 4x4 GDTF-style matrix in MVR files.
        n if n >= 4 => {
            let m = parse_gdtf_matrix(s)?;
            Some(m)
        }
        3 => Some(Affine3A::from_cols(col(0)?, col(1)?, col(2)?, Vec3A::ZERO)),
        _ => None,
    }
}

/// Lenient float parsing (accepts `,` as decimal separator).
pub(crate) fn parse_f32(s: &str) -> Option<f32> {
    let s = s.trim();
    s.parse::<f32>()
        .ok()
        .or_else(|| s.replace(',', ".").parse::<f32>().ok())
        .filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dmx_value_parsing_and_conversion() {
        let v: DmxValue = "128/1".parse().unwrap();
        assert_eq!(v, DmxValue::new(128, 1));
        assert_eq!(v.to_resolution(1), 128);
        assert_eq!(v.to_resolution(2), 128 * 257);
        let v: DmxValue = "255/1".parse().unwrap();
        assert_eq!(v.to_resolution(2), 65535);
        assert_eq!(v.to_resolution(3), 0xFF_FFFF);
        let v: DmxValue = "255/1s".parse().unwrap();
        assert!(v.byte_shift);
        assert_eq!(v.to_resolution(2), 65280);
        let v: DmxValue = "65535/2".parse().unwrap();
        assert_eq!(v.to_resolution(1), 255);
        assert_eq!(v.to_resolution(2), 65535);
        let v: DmxValue = "32768/2".parse().unwrap();
        assert_eq!(v.to_resolution(1), 128);
        let v: DmxValue = "42".parse().unwrap();
        assert_eq!(v.bytes, 0);
        assert_eq!(v.to_resolution(2), 42);
        assert!("x/1".parse::<DmxValue>().is_err());
        assert!("1/9".parse::<DmxValue>().is_err());
        assert_eq!(DmxValue::new(5, 2).to_string(), "5/2");
    }

    #[test]
    fn cie_white_is_white() {
        let c = ColorCie::parse("0.3127,0.3290,100").unwrap();
        let rgb = c.to_linear_srgb();
        for v in rgb {
            assert!((v - 1.0).abs() < 0.01, "{rgb:?}");
        }
        assert!(ColorCie::parse("nope").is_none());
    }

    #[test]
    fn cie_red_primary_maps_to_red() {
        // sRGB red primary.
        let rgb = ColorCie::parse("0.64,0.33,21.26")
            .unwrap()
            .to_linear_srgb_normalized();
        assert!((rgb[0] - 1.0).abs() < 1e-3);
        assert!(rgb[1] < 0.01 && rgb[2] < 0.01, "{rgb:?}");
    }

    #[test]
    fn gdtf_matrix_translation_and_rotation() {
        let m = parse_gdtf_matrix("{1,0,0,0}{0,1,0,0.5}{0,0,1,-0.25}{0,0,0,1}").unwrap();
        assert_eq!(m.translation, Vec3A::new(0.0, 0.5, -0.25));
        // 90 degrees about Z, row-major.
        let m = parse_gdtf_matrix("{0,-1,0,0}{1,0,0,0}{0,0,1,0}{0,0,0,1}").unwrap();
        let p = m.transform_point3(Vec3::X);
        assert!((p - Vec3::Y).length() < 1e-6);
        // mm heuristic.
        let m = parse_gdtf_matrix("{1,0,0,0}{0,1,0,0}{0,0,1,-250}{0,0,0,1}").unwrap();
        assert!((m.translation.z + 0.25).abs() < 1e-6);
        // translation in last row.
        let m = parse_gdtf_matrix("{1,0,0,0}{0,1,0,0}{0,0,1,0}{0.1,0.2,0.3,1}").unwrap();
        assert_eq!(m.translation, Vec3A::new(0.1, 0.2, 0.3));
        assert!(parse_gdtf_matrix("garbage").is_none());
    }

    #[test]
    fn mvr_matrix_mm_to_m() {
        let m = parse_mvr_matrix("{1,0,0}{0,1,0}{0,0,1}{1000,2000,-500}").unwrap();
        assert_eq!(m.translation, Vec3A::new(1.0, 2.0, -0.5));
        let m = parse_mvr_matrix("{0,1,0}{-1,0,0}{0,0,1}{0,0,0}").unwrap();
        assert!((m.transform_vector3(Vec3::X) - Vec3::Y).length() < 1e-6);
    }
}
