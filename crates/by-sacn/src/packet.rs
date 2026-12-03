//! E1.31 (sACN) packet codec (pure, wasm-compatible).
//!
//! Handles data packets (root vector `VECTOR_ROOT_E131_DATA`), universe
//! discovery and synchronization packets (root vector
//! `VECTOR_ROOT_E131_EXTENDED`).

use by_core::UniverseId;

/// sACN UDP port.
pub const SACN_PORT: u16 = 5568;
/// ACN packet identifier.
pub const ACN_PACKET_ID: [u8; 12] = *b"ASC-E1.17\0\0\0";
/// Universe used for universe discovery.
pub const DISCOVERY_UNIVERSE: u16 = 64214;
/// Highest valid data universe.
pub const MAX_UNIVERSE: u16 = 63999;
/// Default priority.
pub const DEFAULT_PRIORITY: u8 = 100;
/// Highest valid priority.
pub const MAX_PRIORITY: u8 = 200;

const VECTOR_ROOT_E131_DATA: u32 = 0x0000_0004;
const VECTOR_ROOT_E131_EXTENDED: u32 = 0x0000_0008;
const VECTOR_E131_DATA_PACKET: u32 = 0x0000_0002;
const VECTOR_E131_EXTENDED_SYNCHRONIZATION: u32 = 0x0000_0001;
const VECTOR_E131_EXTENDED_DISCOVERY: u32 = 0x0000_0002;
const VECTOR_DMP_SET_PROPERTY: u8 = 0x02;
const VECTOR_UNIVERSE_DISCOVERY_UNIVERSE_LIST: u32 = 0x0000_0001;

/// Option flag: preview data (not for live output).
pub const OPT_PREVIEW: u8 = 0x80;
/// Option flag: stream terminated.
pub const OPT_STREAM_TERMINATED: u8 = 0x40;
/// Option flag: force synchronization.
pub const OPT_FORCE_SYNC: u8 = 0x20;

/// Length of the data packet header up to and including the start code.
pub const DATA_HEADER_LEN: usize = 126;

/// Codec errors.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SacnError {
    #[error("not an E1.31 packet")]
    NotSacn,
    #[error("packet truncated")]
    Truncated,
    #[error("unsupported root vector 0x{0:08x}")]
    UnsupportedRootVector(u32),
    #[error("unsupported framing vector 0x{0:08x}")]
    UnsupportedFramingVector(u32),
    #[error("invalid DMP layer")]
    BadDmp,
    #[error("invalid universe {0}")]
    BadUniverse(u16),
}

fn be16(b: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([b[i], b[i + 1]])
}

fn be32(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Flags (0x7) + 12-bit PDU length counted from `start` to the end.
fn flags_len(total: usize, start: usize) -> [u8; 2] {
    (0x7000u16 | ((total - start) as u16 & 0x0FFF)).to_be_bytes()
}

fn root_layer(buf: &mut Vec<u8>, total: usize, vector: u32, cid: &[u8; 16]) {
    buf.extend_from_slice(&0x0010u16.to_be_bytes());
    buf.extend_from_slice(&0u16.to_be_bytes());
    buf.extend_from_slice(&ACN_PACKET_ID);
    buf.extend_from_slice(&flags_len(total, 16));
    buf.extend_from_slice(&vector.to_be_bytes());
    buf.extend_from_slice(cid);
}

fn put_name(buf: &mut Vec<u8>, name: &str) {
    let mut field = [0u8; 64];
    let n = name.len().min(63);
    field[..n].copy_from_slice(&name.as_bytes()[..n]);
    buf.extend_from_slice(&field);
}

fn get_name(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Convert a 1-based sACN universe into a 0-based [`UniverseId`].
pub fn universe_id(sacn_universe: u16) -> Option<UniverseId> {
    (1..=MAX_UNIVERSE)
        .contains(&sacn_universe)
        .then(|| UniverseId(sacn_universe - 1))
}

/// Convert a 0-based [`UniverseId`] into a 1-based sACN universe.
pub fn sacn_universe(id: UniverseId) -> Option<u16> {
    (id.0 < MAX_UNIVERSE).then_some(id.0 + 1)
}

/// E1.31 data packet, borrowing slot data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPacket<'a> {
    pub cid: [u8; 16],
    pub source_name: String,
    /// 0..=200.
    pub priority: u8,
    /// Synchronization universe (0 = none).
    pub sync_address: u16,
    pub sequence: u8,
    pub options: u8,
    /// 1-based sACN universe (1..=63999).
    pub universe: u16,
    /// DMX start code (only 0 is used for levels).
    pub start_code: u8,
    /// Slot data (0..=512 slots, excluding the start code).
    pub data: &'a [u8],
}

impl<'a> DataPacket<'a> {
    pub fn preview(&self) -> bool {
        self.options & OPT_PREVIEW != 0
    }

    pub fn stream_terminated(&self) -> bool {
        self.options & OPT_STREAM_TERMINATED != 0
    }

    /// The 0-based universe id.
    pub fn universe_id(&self) -> Option<UniverseId> {
        universe_id(self.universe)
    }

    pub fn encode(&self) -> Vec<u8> {
        let data = &self.data[..self.data.len().min(512)];
        let total = DATA_HEADER_LEN + data.len();
        let mut b = Vec::with_capacity(total);
        root_layer(&mut b, total, VECTOR_ROOT_E131_DATA, &self.cid);
        // Framing layer.
        b.extend_from_slice(&flags_len(total, 38));
        b.extend_from_slice(&VECTOR_E131_DATA_PACKET.to_be_bytes());
        put_name(&mut b, &self.source_name);
        b.push(self.priority);
        b.extend_from_slice(&self.sync_address.to_be_bytes());
        b.push(self.sequence);
        b.push(self.options);
        b.extend_from_slice(&self.universe.to_be_bytes());
        // DMP layer.
        b.extend_from_slice(&flags_len(total, 115));
        b.push(VECTOR_DMP_SET_PROPERTY);
        b.push(0xA1);
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&((data.len() + 1) as u16).to_be_bytes());
        b.push(self.start_code);
        b.extend_from_slice(data);
        debug_assert_eq!(b.len(), total);
        b
    }

    fn decode_body(b: &'a [u8], cid: [u8; 16]) -> Result<Self, SacnError> {
        if b.len() < DATA_HEADER_LEN {
            return Err(SacnError::Truncated);
        }
        let fv = be32(b, 40);
        if fv != VECTOR_E131_DATA_PACKET {
            return Err(SacnError::UnsupportedFramingVector(fv));
        }
        if b[117] != VECTOR_DMP_SET_PROPERTY || b[118] != 0xA1 || be16(b, 121) != 1 {
            return Err(SacnError::BadDmp);
        }
        let count = be16(b, 123) as usize;
        if count == 0 || count > 513 {
            return Err(SacnError::BadDmp);
        }
        let data = b.get(126..125 + count).ok_or(SacnError::Truncated)?;
        let universe = be16(b, 113);
        if universe == 0 || universe > MAX_UNIVERSE {
            return Err(SacnError::BadUniverse(universe));
        }
        Ok(Self {
            cid,
            source_name: get_name(&b[44..108]),
            priority: b[108],
            sync_address: be16(b, 109),
            sequence: b[111],
            options: b[112],
            universe,
            start_code: b[125],
            data,
        })
    }
}

/// E1.31 synchronization packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncPacket {
    pub cid: [u8; 16],
    pub sequence: u8,
    pub sync_address: u16,
}

impl SyncPacket {
    pub const LEN: usize = 49;

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(Self::LEN);
        root_layer(&mut b, Self::LEN, VECTOR_ROOT_E131_EXTENDED, &self.cid);
        b.extend_from_slice(&flags_len(Self::LEN, 38));
        b.extend_from_slice(&VECTOR_E131_EXTENDED_SYNCHRONIZATION.to_be_bytes());
        b.push(self.sequence);
        b.extend_from_slice(&self.sync_address.to_be_bytes());
        b.extend_from_slice(&[0, 0]);
        b
    }
}

/// E1.31 universe discovery packet (one page).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryPacket {
    pub cid: [u8; 16],
    pub source_name: String,
    pub page: u8,
    pub last_page: u8,
    /// 1-based sACN universes, sorted (max 512 per page).
    pub universes: Vec<u16>,
}

impl DiscoveryPacket {
    pub fn encode(&self) -> Vec<u8> {
        let n = self.universes.len().min(512);
        let total = 120 + 2 * n;
        let mut b = Vec::with_capacity(total);
        root_layer(&mut b, total, VECTOR_ROOT_E131_EXTENDED, &self.cid);
        b.extend_from_slice(&flags_len(total, 38));
        b.extend_from_slice(&VECTOR_E131_EXTENDED_DISCOVERY.to_be_bytes());
        put_name(&mut b, &self.source_name);
        b.extend_from_slice(&[0; 4]); // reserved
        b.extend_from_slice(&flags_len(total, 112));
        b.extend_from_slice(&VECTOR_UNIVERSE_DISCOVERY_UNIVERSE_LIST.to_be_bytes());
        b.push(self.page);
        b.push(self.last_page);
        for u in &self.universes[..n] {
            b.extend_from_slice(&u.to_be_bytes());
        }
        b
    }

    /// Build all discovery pages for a set of sACN universes.
    pub fn pages(cid: [u8; 16], source_name: &str, universes: &[u16]) -> Vec<Self> {
        let mut sorted = universes.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let chunks: Vec<&[u16]> = if sorted.is_empty() {
            vec![&[]]
        } else {
            sorted.chunks(512).collect()
        };
        let last = (chunks.len() - 1).min(255) as u8;
        chunks
            .into_iter()
            .take(256)
            .enumerate()
            .map(|(i, c)| Self {
                cid,
                source_name: source_name.to_string(),
                page: i as u8,
                last_page: last,
                universes: c.to_vec(),
            })
            .collect()
    }
}

/// Any parsed E1.31 packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SacnPacket<'a> {
    Data(DataPacket<'a>),
    Sync(SyncPacket),
    Discovery(DiscoveryPacket),
}

impl<'a> SacnPacket<'a> {
    pub fn decode(b: &'a [u8]) -> Result<Self, SacnError> {
        if b.len() < 38 || be16(b, 0) != 0x0010 || b[4..16] != ACN_PACKET_ID {
            return Err(SacnError::NotSacn);
        }
        let mut cid = [0u8; 16];
        cid.copy_from_slice(&b[22..38]);
        match be32(b, 18) {
            VECTOR_ROOT_E131_DATA => DataPacket::decode_body(b, cid).map(Self::Data),
            VECTOR_ROOT_E131_EXTENDED => {
                if b.len() < 44 {
                    return Err(SacnError::Truncated);
                }
                match be32(b, 40) {
                    VECTOR_E131_EXTENDED_SYNCHRONIZATION => {
                        if b.len() < 47 {
                            return Err(SacnError::Truncated);
                        }
                        Ok(Self::Sync(SyncPacket {
                            cid,
                            sequence: b[44],
                            sync_address: be16(b, 45),
                        }))
                    }
                    VECTOR_E131_EXTENDED_DISCOVERY => {
                        if b.len() < 120 {
                            return Err(SacnError::Truncated);
                        }
                        if be32(b, 114) != VECTOR_UNIVERSE_DISCOVERY_UNIVERSE_LIST {
                            return Err(SacnError::BadDmp);
                        }
                        let universes = b[120..]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_be_bytes(*c))
                            .collect();
                        Ok(Self::Discovery(DiscoveryPacket {
                            cid,
                            source_name: get_name(&b[44..108]),
                            page: b[118],
                            last_page: b[119],
                            universes,
                        }))
                    }
                    v => Err(SacnError::UnsupportedFramingVector(v)),
                }
            }
            v => Err(SacnError::UnsupportedRootVector(v)),
        }
    }
}

/// E1.31 sequence check (section 6.7.2): returns `true` if a packet with
/// `new` should be accepted after `last`.
pub fn sequence_ok(last: u8, new: u8) -> bool {
    let diff = new.wrapping_sub(last) as i8;
    !(diff <= 0 && diff > -20)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CID: [u8; 16] = [0xAB; 16];

    fn sample(data: &[u8]) -> DataPacket<'_> {
        DataPacket {
            cid: CID,
            source_name: "Beamyard test".into(),
            priority: 150,
            sync_address: 0,
            sequence: 42,
            options: OPT_PREVIEW,
            universe: 1,
            start_code: 0,
            data,
        }
    }

    #[test]
    fn data_roundtrip_and_layout() {
        let data = [0xFFu8; 512];
        let p = sample(&data);
        let b = p.encode();
        assert_eq!(b.len(), 638);
        assert_eq!(&b[0..4], &[0x00, 0x10, 0x00, 0x00]);
        assert_eq!(&b[4..16], b"ASC-E1.17\0\0\0");
        assert_eq!(&b[16..18], &[0x72, 0x6E]); // 638 - 16 = 622
        assert_eq!(&b[18..22], &[0, 0, 0, 4]);
        assert_eq!(&b[38..40], &[0x72, 0x58]); // 600
        assert_eq!(&b[115..117], &[0x72, 0x0B]); // 523
        assert_eq!(b[108], 150);
        assert_eq!(&b[113..115], &[0, 1]);
        assert_eq!(&b[123..125], &[0x02, 0x01]); // 513
        let d = SacnPacket::decode(&b).unwrap();
        assert_eq!(d, SacnPacket::Data(p.clone()));
        let SacnPacket::Data(d) = d else { panic!() };
        assert!(d.preview());
        assert!(!d.stream_terminated());
        assert_eq!(d.universe_id(), Some(UniverseId(0)));
    }

    #[test]
    fn short_data() {
        let p = sample(&[1, 2, 3]);
        let b = p.encode();
        assert_eq!(b.len(), 129);
        let SacnPacket::Data(d) = SacnPacket::decode(&b).unwrap() else {
            panic!()
        };
        assert_eq!(d.data, &[1, 2, 3]);
    }

    #[test]
    fn decode_errors() {
        assert_eq!(SacnPacket::decode(b"nope"), Err(SacnError::NotSacn));
        let mut b = sample(&[1, 2]).encode();
        b.truncate(127);
        assert_eq!(SacnPacket::decode(&b), Err(SacnError::Truncated));
        let mut b = sample(&[1, 2]).encode();
        b[113] = 0;
        b[114] = 0;
        assert_eq!(SacnPacket::decode(&b), Err(SacnError::BadUniverse(0)));
        let mut b = sample(&[1]).encode();
        b[21] = 9;
        assert_eq!(
            SacnPacket::decode(&b),
            Err(SacnError::UnsupportedRootVector(9))
        );
    }

    #[test]
    fn sync_roundtrip() {
        let s = SyncPacket {
            cid: CID,
            sequence: 3,
            sync_address: 7,
        };
        let b = s.encode();
        assert_eq!(b.len(), 49);
        assert_eq!(SacnPacket::decode(&b).unwrap(), SacnPacket::Sync(s));
    }

    #[test]
    fn discovery_roundtrip() {
        let unis: Vec<u16> = (1..=600).rev().collect();
        let pages = DiscoveryPacket::pages(CID, "src", &unis);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].universes.len(), 512);
        assert_eq!(pages[0].universes[0], 1);
        assert_eq!(pages[1].last_page, 1);
        let b = pages[1].encode();
        assert_eq!(b.len(), 120 + 2 * 88);
        assert_eq!(
            SacnPacket::decode(&b).unwrap(),
            SacnPacket::Discovery(pages[1].clone())
        );
    }

    #[test]
    fn sequence_rules() {
        assert!(sequence_ok(10, 11));
        assert!(!sequence_ok(10, 10));
        assert!(!sequence_ok(10, 5));
        assert!(sequence_ok(10, 246)); // -20: accepted (treated as reset)
        assert!(sequence_ok(255, 0)); // wrap
        assert!(!sequence_ok(0, 250));
    }

    #[test]
    fn universe_mapping() {
        assert_eq!(universe_id(1), Some(UniverseId(0)));
        assert_eq!(universe_id(0), None);
        assert_eq!(universe_id(64000), None);
        assert_eq!(sacn_universe(UniverseId(0)), Some(1));
        assert_eq!(sacn_universe(UniverseId(63999)), None);
    }
}
