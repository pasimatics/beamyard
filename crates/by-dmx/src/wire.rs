//! Compact binary wire format bridge → browser.
//!
//! One WebSocket binary message carries one *frame*:
//!
//! ```text
//! offset size  field
//! 0      4     magic  b"BYD1"
//! 4      2     count  number of universe entries (u16, little-endian)
//! 6      ..    entries, each:
//!          2   universe  (u16 LE, 0-based UniverseId)
//!          2   len       (u16 LE, 0..=512)
//!          len data      slot values starting at slot 1
//! ```
//!
//! Slots beyond `len` are 0. Encoders trim trailing zeros, so a dark
//! universe costs only 4 bytes. Little-endian matches `DataView` defaults
//! in JavaScript (`getUint16(off, true)`).

use crate::{DmxStore, SourceId, UNIVERSE_SIZE, UniverseId};

/// Frame magic.
pub const MAGIC: [u8; 4] = *b"BYD1";
/// Size of the frame header (magic + count).
pub const HEADER_LEN: usize = 6;
/// Size of an entry header (universe + len).
pub const ENTRY_HEADER_LEN: usize = 4;

/// Errors when decoding a wire frame.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WireError {
    #[error("frame too short")]
    Truncated,
    #[error("bad magic")]
    BadMagic,
    #[error("universe entry length {0} exceeds 512")]
    BadLength(u16),
    #[error("{0} trailing bytes after last entry")]
    TrailingBytes(usize),
}

/// One decoded universe entry, borrowing from the frame buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WireUniverse<'a> {
    pub universe: UniverseId,
    /// Slot data (may be shorter than 512; the rest is 0).
    pub data: &'a [u8],
}

impl WireUniverse<'_> {
    /// Expand to a full 512-slot buffer.
    pub fn to_array(&self) -> [u8; UNIVERSE_SIZE] {
        let mut out = [0u8; UNIVERSE_SIZE];
        out[..self.data.len()].copy_from_slice(self.data);
        out
    }
}

fn trimmed(data: &[u8]) -> &[u8] {
    let data = &data[..data.len().min(UNIVERSE_SIZE)];
    let end = data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    &data[..end]
}

/// Incremental frame encoder.
#[derive(Debug, Clone)]
pub struct FrameEncoder {
    buf: Vec<u8>,
    count: u16,
}

impl Default for FrameEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameEncoder {
    pub fn new() -> Self {
        let mut buf = Vec::with_capacity(HEADER_LEN + 4 * (ENTRY_HEADER_LEN + UNIVERSE_SIZE));
        buf.extend_from_slice(&MAGIC);
        buf.extend_from_slice(&0u16.to_le_bytes());
        Self { buf, count: 0 }
    }

    /// Append a universe (data longer than 512 is truncated, trailing zeros
    /// are trimmed). At most 65535 entries per frame; further ones are
    /// ignored.
    pub fn push(&mut self, universe: UniverseId, data: &[u8]) {
        if self.count == u16::MAX {
            return;
        }
        let data = trimmed(data);
        self.buf.extend_from_slice(&universe.0.to_le_bytes());
        self.buf
            .extend_from_slice(&(data.len() as u16).to_le_bytes());
        self.buf.extend_from_slice(data);
        self.count += 1;
    }

    /// Number of entries so far.
    pub fn len(&self) -> usize {
        self.count as usize
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Finish the frame.
    pub fn finish(mut self) -> Vec<u8> {
        self.buf[4..6].copy_from_slice(&self.count.to_le_bytes());
        self.buf
    }
}

/// Encode a frame from a list of universes.
pub fn encode_frame<'a>(universes: impl IntoIterator<Item = (UniverseId, &'a [u8])>) -> Vec<u8> {
    let mut enc = FrameEncoder::new();
    for (u, d) in universes {
        enc.push(u, d);
    }
    enc.finish()
}

/// Encode a single universe.
pub fn encode_universe(universe: UniverseId, data: &[u8]) -> Vec<u8> {
    encode_frame([(universe, data)])
}

/// Encode the merged output of the given universes of a store (unknown
/// universes are skipped).
pub fn encode_store(store: &DmxStore, universes: &[UniverseId]) -> Vec<u8> {
    let mut enc = FrameEncoder::new();
    let mut buf = [0u8; UNIVERSE_SIZE];
    for &u in universes {
        if store.read_into(u, &mut buf) {
            enc.push(u, &buf);
        }
    }
    enc.finish()
}

/// Decode a frame.
pub fn decode_frame(bytes: &[u8]) -> Result<Vec<WireUniverse<'_>>, WireError> {
    if bytes.len() < HEADER_LEN {
        return Err(WireError::Truncated);
    }
    if bytes[..4] != MAGIC {
        return Err(WireError::BadMagic);
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let mut out = Vec::with_capacity(count);
    let mut pos = HEADER_LEN;
    for _ in 0..count {
        let hdr = bytes
            .get(pos..pos + ENTRY_HEADER_LEN)
            .ok_or(WireError::Truncated)?;
        let universe = UniverseId(u16::from_le_bytes([hdr[0], hdr[1]]));
        let len = u16::from_le_bytes([hdr[2], hdr[3]]);
        if len as usize > UNIVERSE_SIZE {
            return Err(WireError::BadLength(len));
        }
        pos += ENTRY_HEADER_LEN;
        let data = bytes
            .get(pos..pos + len as usize)
            .ok_or(WireError::Truncated)?;
        pos += len as usize;
        out.push(WireUniverse { universe, data });
    }
    if pos != bytes.len() {
        return Err(WireError::TrailingBytes(bytes.len() - pos));
    }
    Ok(out)
}

/// Decode a frame and submit every universe into `store` as `source`
/// (typically [`SourceId::Bridge`]) with `priority`. Returns the number of
/// universes applied.
pub fn apply_frame(
    store: &DmxStore,
    source: SourceId,
    priority: u8,
    bytes: &[u8],
) -> Result<usize, WireError> {
    let entries = decode_frame(bytes)?;
    for e in &entries {
        store.submit(source, e.universe, e.data, priority);
    }
    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_multiple() {
        let mut a = [0u8; 512];
        a[0] = 1;
        a[511] = 255;
        let b = [7u8, 8, 0, 0];
        let frame = encode_frame([(UniverseId(0), &a[..]), (UniverseId(300), &b[..])]);
        let dec = decode_frame(&frame).unwrap();
        assert_eq!(dec.len(), 2);
        assert_eq!(dec[0].universe, UniverseId(0));
        assert_eq!(dec[0].to_array(), a);
        assert_eq!(dec[1].universe, UniverseId(300));
        assert_eq!(dec[1].data, &[7, 8]);
    }

    #[test]
    fn layout_is_stable() {
        let frame = encode_universe(UniverseId(0x0102), &[0xAA, 0, 0xBB, 0, 0]);
        assert_eq!(
            frame,
            vec![
                b'B', b'Y', b'D', b'1', 1, 0, 0x02, 0x01, 3, 0, 0xAA, 0, 0xBB
            ]
        );
        // Dark universe: just the entry header.
        let dark = encode_universe(UniverseId(1), &[0; 512]);
        assert_eq!(dark.len(), HEADER_LEN + ENTRY_HEADER_LEN);
        assert_eq!(decode_frame(&dark).unwrap()[0].to_array(), [0; 512]);
    }

    #[test]
    fn empty_frame() {
        let f = FrameEncoder::new().finish();
        assert_eq!(decode_frame(&f).unwrap(), vec![]);
    }

    #[test]
    fn decode_errors() {
        assert_eq!(decode_frame(b"BYD"), Err(WireError::Truncated));
        assert_eq!(decode_frame(b"XXXX\0\0"), Err(WireError::BadMagic));
        let mut f = encode_universe(UniverseId(0), &[1, 2, 3]);
        f.pop();
        assert_eq!(decode_frame(&f), Err(WireError::Truncated));
        let mut f = encode_universe(UniverseId(0), &[1]);
        f.push(9);
        assert_eq!(decode_frame(&f), Err(WireError::TrailingBytes(1)));
        let bad = [b'B', b'Y', b'D', b'1', 1, 0, 0, 0, 0x01, 0x02];
        assert_eq!(decode_frame(&bad), Err(WireError::BadLength(0x0201)));
    }

    #[test]
    fn store_roundtrip() {
        let src = DmxStore::new();
        src.submit(SourceId::Local(0), UniverseId(2), &[1, 2, 3], 100);
        src.submit(SourceId::Local(0), UniverseId(4), &[9], 100);
        let frame = encode_store(&src, &src.universes());
        let dst = DmxStore::new();
        assert_eq!(apply_frame(&dst, SourceId::Bridge, 100, &frame), Ok(2));
        assert_eq!(dst.snapshot(UniverseId(2)), src.snapshot(UniverseId(2)));
        assert_eq!(dst.snapshot(UniverseId(4)), src.snapshot(UniverseId(4)));
    }
}
