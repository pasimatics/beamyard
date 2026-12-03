//! RDM message codec (ANSI E1.20 section 6).
//!
//! Layout of an RDM message (offsets with start code):
//!
//! | Offset | Field |
//! |---|---|
//! | 0 | START Code `0xCC` |
//! | 1 | Sub-START Code `0x01` |
//! | 2 | Message Length (24 + PDL, start code up to the end of the PD) |
//! | 3..9 | Destination UID |
//! | 9..15 | Source UID |
//! | 15 | Transaction Number |
//! | 16 | Port ID (request) / Response Type (response) |
//! | 17 | Message Count |
//! | 18..20 | Sub-Device |
//! | 20 | Command Class |
//! | 21..23 | Parameter ID |
//! | 23 | Parameter Data Length |
//! | 24.. | Parameter Data |
//! | ML..ML+2 | Checksum (16-bit sum of all bytes from the start code) |
//!
//! Art-Net (ArtRdm) carries the message *without* the start code; the
//! checksum is still computed as if the start code was present.
//! [`RdmMessage::decode`] accepts both forms.

use crate::uid::Uid;

/// RDM START Code.
pub const SC_RDM: u8 = 0xCC;
/// RDM Sub-START Code.
pub const SC_SUB_MESSAGE: u8 = 0x01;
/// Maximum parameter data length.
pub const MAX_PDL: usize = 231;
/// Length of the message header (start code up to and including the PDL).
pub const HEADER_LEN: usize = 24;
/// Root device.
pub const SUB_DEVICE_ROOT: u16 = 0x0000;
/// All sub-devices (SET only).
pub const SUB_DEVICE_ALL: u16 = 0xFFFF;

/// Command classes (E1.20 table A-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CommandClass {
    Discovery = 0x10,
    DiscoveryResponse = 0x11,
    Get = 0x20,
    GetResponse = 0x21,
    Set = 0x30,
    SetResponse = 0x31,
}

impl CommandClass {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0x10 => Self::Discovery,
            0x11 => Self::DiscoveryResponse,
            0x20 => Self::Get,
            0x21 => Self::GetResponse,
            0x30 => Self::Set,
            0x31 => Self::SetResponse,
            _ => return None,
        })
    }

    /// The response class to a request class (`None` for responses).
    pub fn response(self) -> Option<Self> {
        match self {
            Self::Discovery => Some(Self::DiscoveryResponse),
            Self::Get => Some(Self::GetResponse),
            Self::Set => Some(Self::SetResponse),
            _ => None,
        }
    }

    /// Whether this is a response class.
    pub fn is_response(self) -> bool {
        (self as u8) & 0x01 != 0
    }
}

/// Response types (E1.20 table A-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ResponseType {
    Ack = 0x00,
    AckTimer = 0x01,
    NackReason = 0x02,
    AckOverflow = 0x03,
}

impl ResponseType {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0x00 => Self::Ack,
            0x01 => Self::AckTimer,
            0x02 => Self::NackReason,
            0x03 => Self::AckOverflow,
            _ => return None,
        })
    }
}

/// NACK reason codes (E1.20 table A-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum NackReason {
    UnknownPid = 0x0000,
    FormatError = 0x0001,
    HardwareFault = 0x0002,
    ProxyReject = 0x0003,
    WriteProtect = 0x0004,
    UnsupportedCommandClass = 0x0005,
    DataOutOfRange = 0x0006,
    BufferFull = 0x0007,
    PacketSizeUnsupported = 0x0008,
    SubDeviceOutOfRange = 0x0009,
    ProxyBufferFull = 0x000A,
}

impl NackReason {
    pub fn from_u16(v: u16) -> Option<Self> {
        Some(match v {
            0x0000 => Self::UnknownPid,
            0x0001 => Self::FormatError,
            0x0002 => Self::HardwareFault,
            0x0003 => Self::ProxyReject,
            0x0004 => Self::WriteProtect,
            0x0005 => Self::UnsupportedCommandClass,
            0x0006 => Self::DataOutOfRange,
            0x0007 => Self::BufferFull,
            0x0008 => Self::PacketSizeUnsupported,
            0x0009 => Self::SubDeviceOutOfRange,
            0x000A => Self::ProxyBufferFull,
            _ => return None,
        })
    }
}

/// Parameter IDs used by this crate (E1.20 table A-3).
pub mod pid {
    pub const DISC_UNIQUE_BRANCH: u16 = 0x0001;
    pub const DISC_MUTE: u16 = 0x0002;
    pub const DISC_UN_MUTE: u16 = 0x0003;
    pub const QUEUED_MESSAGE: u16 = 0x0020;
    pub const STATUS_MESSAGES: u16 = 0x0030;
    pub const SUPPORTED_PARAMETERS: u16 = 0x0050;
    pub const PARAMETER_DESCRIPTION: u16 = 0x0051;
    pub const DEVICE_INFO: u16 = 0x0060;
    pub const PRODUCT_DETAIL_ID_LIST: u16 = 0x0070;
    pub const DEVICE_MODEL_DESCRIPTION: u16 = 0x0080;
    pub const MANUFACTURER_LABEL: u16 = 0x0081;
    pub const DEVICE_LABEL: u16 = 0x0082;
    pub const FACTORY_DEFAULTS: u16 = 0x0090;
    pub const SOFTWARE_VERSION_LABEL: u16 = 0x00C0;
    pub const DMX_PERSONALITY: u16 = 0x00E0;
    pub const DMX_PERSONALITY_DESCRIPTION: u16 = 0x00E1;
    pub const DMX_START_ADDRESS: u16 = 0x00F0;
    pub const SLOT_INFO: u16 = 0x0120;
    pub const SENSOR_DEFINITION: u16 = 0x0200;
    pub const SENSOR_VALUE: u16 = 0x0201;
    pub const IDENTIFY_DEVICE: u16 = 0x1000;
    pub const RESET_DEVICE: u16 = 0x1001;
}

/// Product categories (E1.20 table A-5, subset).
pub mod category {
    pub const NOT_DECLARED: u16 = 0x0000;
    pub const FIXTURE: u16 = 0x0100;
    pub const FIXTURE_FIXED: u16 = 0x0101;
    pub const FIXTURE_MOVING_YOKE: u16 = 0x0102;
    pub const FIXTURE_MOVING_MIRROR: u16 = 0x0103;
    pub const DIMMER: u16 = 0x0500;
    pub const OTHER: u16 = 0x7FFF;
}

/// Codec errors.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum RdmError {
    #[error("RDM message too short ({0} bytes)")]
    Truncated(usize),
    #[error("not an RDM message (bad start/sub-start code)")]
    BadStartCode,
    #[error("invalid message length {0}")]
    BadLength(u8),
    #[error("checksum mismatch (expected 0x{expected:04x}, got 0x{actual:04x})")]
    Checksum { expected: u16, actual: u16 },
    #[error("unknown command class 0x{0:02x}")]
    BadCommandClass(u8),
    #[error("parameter data too long ({0} > 231)")]
    DataTooLong(usize),
}

/// 16-bit additive checksum.
pub fn checksum(bytes: &[u8]) -> u16 {
    bytes
        .iter()
        .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)))
}

/// An RDM request or response (not a discovery response).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdmMessage {
    pub dest: Uid,
    pub source: Uid,
    pub transaction: u8,
    /// Port ID (requests) or [`ResponseType`] (responses).
    pub port_or_response: u8,
    pub message_count: u8,
    pub sub_device: u16,
    pub command_class: CommandClass,
    pub pid: u16,
    pub data: Vec<u8>,
}

impl RdmMessage {
    /// Build a request.
    pub fn request(
        dest: Uid,
        source: Uid,
        transaction: u8,
        command_class: CommandClass,
        pid: u16,
        data: Vec<u8>,
    ) -> Self {
        Self {
            dest,
            source,
            transaction,
            port_or_response: 1,
            message_count: 0,
            sub_device: SUB_DEVICE_ROOT,
            command_class,
            pid,
            data,
        }
    }

    /// Build a response from `responder` to this request. `None` if this
    /// is not a request.
    pub fn response(&self, responder: Uid, kind: ResponseType, data: Vec<u8>) -> Option<Self> {
        Some(Self {
            dest: self.source,
            source: responder,
            transaction: self.transaction,
            port_or_response: kind as u8,
            message_count: 0,
            sub_device: self.sub_device,
            command_class: self.command_class.response()?,
            pid: self.pid,
            data,
        })
    }

    /// Build an ACK response.
    pub fn ack(&self, responder: Uid, data: Vec<u8>) -> Option<Self> {
        self.response(responder, ResponseType::Ack, data)
    }

    /// Build a NACK response.
    pub fn nack(&self, responder: Uid, reason: NackReason) -> Option<Self> {
        self.response(
            responder,
            ResponseType::NackReason,
            (reason as u16).to_be_bytes().to_vec(),
        )
    }

    /// Response type of a response message.
    pub fn response_type(&self) -> Option<ResponseType> {
        self.command_class
            .is_response()
            .then(|| ResponseType::from_u8(self.port_or_response))
            .flatten()
    }

    /// NACK reason of a NACK response.
    pub fn nack_reason(&self) -> Option<NackReason> {
        if self.response_type()? != ResponseType::NackReason || self.data.len() < 2 {
            return None;
        }
        NackReason::from_u16(u16::from_be_bytes([self.data[0], self.data[1]]))
    }

    /// Encode with the start code and checksum (DMX line format).
    /// Parameter data is truncated to 231 bytes.
    pub fn encode(&self) -> Vec<u8> {
        let pdl = self.data.len().min(MAX_PDL);
        let mut b = Vec::with_capacity(HEADER_LEN + pdl + 2);
        b.push(SC_RDM);
        b.push(SC_SUB_MESSAGE);
        b.push((HEADER_LEN + pdl) as u8);
        b.extend_from_slice(&self.dest.to_bytes());
        b.extend_from_slice(&self.source.to_bytes());
        b.push(self.transaction);
        b.push(self.port_or_response);
        b.push(self.message_count);
        b.extend_from_slice(&self.sub_device.to_be_bytes());
        b.push(self.command_class as u8);
        b.extend_from_slice(&self.pid.to_be_bytes());
        b.push(pdl as u8);
        b.extend_from_slice(&self.data[..pdl]);
        let sum = checksum(&b);
        b.extend_from_slice(&sum.to_be_bytes());
        b
    }

    /// Encode without the start code (Art-Net ArtRdm payload). The checksum
    /// still includes the start code.
    pub fn encode_without_start_code(&self) -> Vec<u8> {
        let mut b = self.encode();
        b.remove(0);
        b
    }

    /// Parse a message with or without the leading start code. The checksum
    /// is verified when present; a missing checksum is tolerated.
    pub fn decode(bytes: &[u8]) -> Result<Self, RdmError> {
        let b: std::borrow::Cow<'_, [u8]> = match bytes.first() {
            Some(&SC_RDM) => bytes.into(),
            Some(&SC_SUB_MESSAGE) => {
                let mut v = Vec::with_capacity(bytes.len() + 1);
                v.push(SC_RDM);
                v.extend_from_slice(bytes);
                v.into()
            }
            Some(_) => return Err(RdmError::BadStartCode),
            None => return Err(RdmError::Truncated(0)),
        };
        if b.len() < HEADER_LEN {
            return Err(RdmError::Truncated(bytes.len()));
        }
        if b[1] != SC_SUB_MESSAGE {
            return Err(RdmError::BadStartCode);
        }
        let ml = b[2] as usize;
        let pdl = b[23] as usize;
        if ml < HEADER_LEN || ml != HEADER_LEN + pdl {
            return Err(RdmError::BadLength(b[2]));
        }
        if b.len() < ml {
            return Err(RdmError::Truncated(bytes.len()));
        }
        if b.len() >= ml + 2 {
            let expected = checksum(&b[..ml]);
            let actual = u16::from_be_bytes([b[ml], b[ml + 1]]);
            if expected != actual {
                return Err(RdmError::Checksum { expected, actual });
            }
        }
        let uid =
            |i: usize| Uid::from_bytes([b[i], b[i + 1], b[i + 2], b[i + 3], b[i + 4], b[i + 5]]);
        Ok(Self {
            dest: uid(3),
            source: uid(9),
            transaction: b[15],
            port_or_response: b[16],
            message_count: b[17],
            sub_device: u16::from_be_bytes([b[18], b[19]]),
            command_class: CommandClass::from_u8(b[20]).ok_or(RdmError::BadCommandClass(b[20]))?,
            pid: u16::from_be_bytes([b[21], b[22]]),
            data: b[HEADER_LEN..ml].to_vec(),
        })
    }
}

/// Encode a DISC_UNIQUE_BRANCH response (E1.20 7.5): 7 preamble bytes
/// `0xFE`, separator `0xAA`, the UID encoded as 12 bytes (`b | 0xAA`,
/// `b | 0x55`) and the encoded checksum (4 bytes). This is sent without a
/// start code and without break.
pub fn encode_discovery_response(uid: Uid) -> Vec<u8> {
    let mut b = vec![0xFE; 7];
    b.push(0xAA);
    let mut euid = Vec::with_capacity(12);
    for byte in uid.to_bytes() {
        euid.push(byte | 0xAA);
        euid.push(byte | 0x55);
    }
    let sum = checksum(&euid);
    b.extend_from_slice(&euid);
    let [hi, lo] = sum.to_be_bytes();
    b.extend_from_slice(&[hi | 0xAA, hi | 0x55, lo | 0xAA, lo | 0x55]);
    b
}

/// Decode a DISC_UNIQUE_BRANCH response (preamble of 0..=7 `0xFE`
/// bytes). `None` on collision/checksum error.
pub fn decode_discovery_response(bytes: &[u8]) -> Option<Uid> {
    let start = bytes.iter().position(|&b| b == 0xAA)?;
    if start > 7 || bytes[..start].iter().any(|&b| b != 0xFE) {
        return None;
    }
    let body = bytes.get(start + 1..start + 17)?;
    let (euid, ecs) = body.split_at(12);
    let mut uid = [0u8; 6];
    for (i, pair) in euid.as_chunks::<2>().0.iter().enumerate() {
        uid[i] = pair[0] & pair[1];
    }
    let cs = u16::from_be_bytes([ecs[0] & ecs[1], ecs[2] & ecs[3]]);
    (cs == checksum(euid)).then(|| Uid::from_bytes(uid))
}

/// Encode an RDM string (max 32 bytes, no terminator).
pub fn put_label(s: &str) -> Vec<u8> {
    let mut end = s.len().min(32);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.as_bytes()[..end].to_vec()
}

/// Decode an RDM string (stops at the first NUL, lossy UTF-8).
pub fn get_label(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end.min(32)]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: Uid = Uid::new(0x4142, 0x0000_0001);
    const DEV: Uid = Uid::new(0x7FF0, 0x1234_5678);

    #[test]
    fn encode_layout_and_checksum() {
        let m = RdmMessage::request(DEV, CTRL, 7, CommandClass::Get, pid::DEVICE_INFO, vec![]);
        let b = m.encode();
        assert_eq!(b.len(), 26);
        assert_eq!(&b[..3], &[0xCC, 0x01, 24]);
        assert_eq!(&b[3..9], &[0x7F, 0xF0, 0x12, 0x34, 0x56, 0x78]);
        assert_eq!(b[20], 0x20);
        assert_eq!(&b[21..23], &[0x00, 0x60]);
        let sum = checksum(&b[..24]);
        assert_eq!(&b[24..], &sum.to_be_bytes());
        assert_eq!(RdmMessage::decode(&b).unwrap(), m);
        // Without start code (Art-Net).
        let nsc = m.encode_without_start_code();
        assert_eq!(nsc[0], 0x01);
        assert_eq!(RdmMessage::decode(&nsc).unwrap(), m);
        // Without checksum.
        assert_eq!(RdmMessage::decode(&b[..24]).unwrap(), m);
    }

    #[test]
    fn decode_errors() {
        let m = RdmMessage::request(
            DEV,
            CTRL,
            1,
            CommandClass::Set,
            pid::DEVICE_LABEL,
            b"abc".to_vec(),
        );
        let mut b = m.encode();
        let n = b.len();
        b[n - 1] ^= 1;
        assert!(matches!(
            RdmMessage::decode(&b),
            Err(RdmError::Checksum { .. })
        ));
        assert_eq!(RdmMessage::decode(&[0x55]), Err(RdmError::BadStartCode));
        assert!(matches!(
            RdmMessage::decode(&[0xCC, 0x01, 24]),
            Err(RdmError::Truncated(_))
        ));
        let mut bad = m.encode();
        bad[2] = 30;
        assert_eq!(RdmMessage::decode(&bad), Err(RdmError::BadLength(30)));
        let mut cc = m.encode();
        cc[20] = 0x99;
        let ml = cc[2] as usize;
        let s = checksum(&cc[..ml]);
        cc[ml..ml + 2].copy_from_slice(&s.to_be_bytes());
        assert_eq!(
            RdmMessage::decode(&cc),
            Err(RdmError::BadCommandClass(0x99))
        );
    }

    #[test]
    fn responses() {
        let req = RdmMessage::request(DEV, CTRL, 9, CommandClass::Get, pid::DEVICE_LABEL, vec![]);
        let ack = req.ack(DEV, b"x".to_vec()).unwrap();
        assert_eq!(ack.command_class, CommandClass::GetResponse);
        assert_eq!(ack.dest, CTRL);
        assert_eq!(ack.transaction, 9);
        assert_eq!(ack.response_type(), Some(ResponseType::Ack));
        let nack = req.nack(DEV, NackReason::DataOutOfRange).unwrap();
        assert_eq!(nack.nack_reason(), Some(NackReason::DataOutOfRange));
        assert!(ack.ack(DEV, vec![]).is_none());
    }

    #[test]
    fn discovery_response_roundtrip() {
        let b = encode_discovery_response(DEV);
        assert_eq!(b.len(), 24);
        assert_eq!(decode_discovery_response(&b), Some(DEV));
        assert_eq!(decode_discovery_response(&b[3..]), Some(DEV));
        let mut bad = b.clone();
        bad[10] = 0;
        assert_eq!(decode_discovery_response(&bad), None);
    }

    #[test]
    fn labels() {
        assert_eq!(put_label(&"a".repeat(40)).len(), 32);
        assert_eq!(put_label("äöü").len(), 6);
        assert_eq!(get_label(b"abc\0def"), "abc");
    }
}
