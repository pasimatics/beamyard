//! RDM UIDs (48 bit: 16-bit ESTA manufacturer id + 32-bit device id).

use std::fmt;
use std::str::FromStr;

/// First manufacturer id of the ESTA prototype/experimental range.
pub const PROTOTYPE_MANUFACTURER_MIN: u16 = 0x7FF0;
/// Last manufacturer id of the ESTA prototype/experimental range.
pub const PROTOTYPE_MANUFACTURER_MAX: u16 = 0x7FFF;
/// Manufacturer id used for Beamyard's virtual responders.
pub const BEAMYARD_MANUFACTURER: u16 = PROTOTYPE_MANUFACTURER_MIN;

/// A 48-bit RDM UID. Ordered numerically (manufacturer, then device), as
/// required by the discovery algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Uid {
    pub manufacturer: u16,
    pub device: u32,
}

impl Uid {
    /// All devices (`FFFF:FFFFFFFF`).
    pub const BROADCAST: Uid = Uid::new(0xFFFF, 0xFFFF_FFFF);
    /// Lowest UID.
    pub const MIN: Uid = Uid::new(0, 0);
    /// Highest non-broadcast UID.
    pub const MAX: Uid = Uid::new(0xFFFF, 0xFFFF_FFFE);

    pub const fn new(manufacturer: u16, device: u32) -> Self {
        Self {
            manufacturer,
            device,
        }
    }

    /// All devices of one manufacturer (`mmmm:FFFFFFFF`).
    pub const fn manufacturer_broadcast(manufacturer: u16) -> Self {
        Self::new(manufacturer, 0xFFFF_FFFF)
    }

    /// Stable UID derived from 16 key bytes (e.g. a fixture's UUID), in the
    /// Beamyard prototype manufacturer range. The device id is a 32-bit
    /// FNV-1a hash of the key, never `0xFFFFFFFF` (broadcast).
    pub fn from_key(key: &[u8]) -> Self {
        let mut h: u32 = 0x811C_9DC5;
        for &b in key {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        if h == 0xFFFF_FFFF {
            h = 0xFFFF_FFFE;
        }
        Self::new(BEAMYARD_MANUFACTURER, h)
    }

    pub fn to_bytes(self) -> [u8; 6] {
        let m = self.manufacturer.to_be_bytes();
        let d = self.device.to_be_bytes();
        [m[0], m[1], d[0], d[1], d[2], d[3]]
    }

    pub fn from_bytes(b: [u8; 6]) -> Self {
        Self::new(
            u16::from_be_bytes([b[0], b[1]]),
            u32::from_be_bytes([b[2], b[3], b[4], b[5]]),
        )
    }

    /// As a 48-bit integer.
    pub fn to_u64(self) -> u64 {
        (u64::from(self.manufacturer) << 32) | u64::from(self.device)
    }

    pub fn from_u64(v: u64) -> Self {
        Self::new((v >> 32) as u16, v as u32)
    }

    /// Whether this is the global or a manufacturer broadcast address.
    pub fn is_broadcast(self) -> bool {
        self.device == 0xFFFF_FFFF
    }

    /// Whether a message addressed to `self` reaches device `uid`.
    pub fn addresses(self, uid: Uid) -> bool {
        self == uid
            || self == Self::BROADCAST
            || (self.is_broadcast() && self.manufacturer == uid.manufacturer)
    }
}

impl fmt::Display for Uid {
    /// Conventional notation `MMMM:DDDDDDDD` (hex).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04X}:{:08X}", self.manufacturer, self.device)
    }
}

/// Error parsing a UID string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid RDM UID {0:?} (expected MMMM:DDDDDDDD)")]
pub struct ParseUidError(pub String);

impl FromStr for Uid {
    type Err = ParseUidError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseUidError(s.to_string());
        let (m, d) = s.trim().split_once(':').ok_or_else(err)?;
        Ok(Self::new(
            u16::from_str_radix(m, 16).map_err(|_| err())?,
            u32::from_str_radix(d, 16).map_err(|_| err())?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_and_text() {
        let u = Uid::new(0x7FF0, 0x0102_0304);
        assert_eq!(u.to_bytes(), [0x7F, 0xF0, 1, 2, 3, 4]);
        assert_eq!(Uid::from_bytes(u.to_bytes()), u);
        assert_eq!(u.to_string(), "7FF0:01020304");
        assert_eq!("7ff0:01020304".parse::<Uid>().unwrap(), u);
        assert!("nope".parse::<Uid>().is_err());
        assert_eq!(Uid::from_u64(u.to_u64()), u);
    }

    #[test]
    fn broadcast_matching() {
        let u = Uid::new(0x7FF0, 5);
        assert!(Uid::BROADCAST.addresses(u));
        assert!(Uid::manufacturer_broadcast(0x7FF0).addresses(u));
        assert!(!Uid::manufacturer_broadcast(0x7FF1).addresses(u));
        assert!(u.addresses(u));
        assert!(!Uid::new(0x7FF0, 6).addresses(u));
    }

    #[test]
    fn from_key_is_stable() {
        let a = Uid::from_key(&[1; 16]);
        assert_eq!(a, Uid::from_key(&[1; 16]));
        assert_ne!(a, Uid::from_key(&[2; 16]));
        assert_eq!(a.manufacturer, BEAMYARD_MANUFACTURER);
        assert!(!a.is_broadcast());
        assert!(Uid::MIN < a && a < Uid::MAX);
    }
}
