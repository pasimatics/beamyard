//! DMX addressing primitives.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Number of slots in a DMX512 universe.
pub const UNIVERSE_SIZE: usize = 512;

/// 0-based universe number.
///
/// Maps 1:1 onto the Art-Net 15-bit Port-Address (Net/Sub-Net/Universe).
/// sACN universes are 1-based on the wire; `by-sacn` converts with
/// `UniverseId(sacn_universe - 1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UniverseId(pub u16);

impl UniverseId {
    pub const MAX: u16 = 0x7FFF;

    /// Art-Net Net (7 bit), Sub-Net (4 bit), Universe (4 bit).
    pub fn from_artnet(net: u8, sub_net: u8, universe: u8) -> Self {
        Self(((net as u16 & 0x7F) << 8) | ((sub_net as u16 & 0x0F) << 4) | (universe as u16 & 0x0F))
    }

    pub fn artnet_parts(self) -> (u8, u8, u8) {
        (
            ((self.0 >> 8) & 0x7F) as u8,
            ((self.0 >> 4) & 0x0F) as u8,
            (self.0 & 0x0F) as u8,
        )
    }
}

impl fmt::Display for UniverseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "U{}", self.0)
    }
}

/// A DMX start address: universe + 1-based channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DmxAddress {
    pub universe: UniverseId,
    /// 1..=512
    pub channel: u16,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("DMX channel {0} out of range 1..=512")]
pub struct InvalidChannel(pub u16);

impl DmxAddress {
    pub fn new(universe: u16, channel: u16) -> Result<Self, InvalidChannel> {
        if !(1..=UNIVERSE_SIZE as u16).contains(&channel) {
            return Err(InvalidChannel(channel));
        }
        Ok(Self {
            universe: UniverseId(universe),
            channel,
        })
    }

    /// 0-based slot index into a 512-byte universe buffer.
    pub fn slot(self) -> usize {
        self.channel as usize - 1
    }
}

/// User-facing notation `U.CCC` with a **1-based** universe, as consoles show it:
/// `UniverseId(0)`, channel 1 is printed as `1.001`.
impl fmt::Display for DmxAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{:03}", self.universe.0 as u32 + 1, self.channel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artnet_roundtrip() {
        let u = UniverseId::from_artnet(3, 2, 7);
        assert_eq!(u.0, 0x0327);
        assert_eq!(u.artnet_parts(), (3, 2, 7));
    }

    #[test]
    fn address_bounds() {
        assert!(DmxAddress::new(0, 0).is_err());
        assert!(DmxAddress::new(0, 513).is_err());
        assert_eq!(DmxAddress::new(1, 512).unwrap().slot(), 511);
        assert_eq!(DmxAddress::new(0, 1).unwrap().to_string(), "1.001");
    }
}
