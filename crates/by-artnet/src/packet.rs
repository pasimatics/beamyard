//! Art-Net 4 packet codec (pure, wasm-compatible).
//!
//! All packets start with the 8-byte ID `"Art-Net\0"` followed by a
//! little-endian OpCode. Most packets then carry the protocol version
//! (big-endian, 14).

use by_core::UniverseId;
use std::net::Ipv4Addr;

/// Art-Net packet ID.
pub const ARTNET_ID: [u8; 8] = *b"Art-Net\0";
/// Art-Net protocol version.
pub const PROTOCOL_VERSION: u16 = 14;
/// Art-Net UDP port.
pub const ARTNET_PORT: u16 = 0x1936;
/// Length of an Art-Net 4 ArtPollReply.
pub const POLL_REPLY_LEN: usize = 239;

/// Art-Net OpCodes handled by this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum OpCode {
    Poll = 0x2000,
    PollReply = 0x2100,
    Dmx = 0x5000,
    Sync = 0x5200,
    Address = 0x6000,
    TodRequest = 0x8000,
    TodData = 0x8100,
    TodControl = 0x8200,
    Rdm = 0x8300,
}

impl OpCode {
    pub fn from_u16(v: u16) -> Option<Self> {
        Some(match v {
            0x2000 => Self::Poll,
            0x2100 => Self::PollReply,
            0x5000 => Self::Dmx,
            0x5200 => Self::Sync,
            0x6000 => Self::Address,
            0x8000 => Self::TodRequest,
            0x8100 => Self::TodData,
            0x8200 => Self::TodControl,
            0x8300 => Self::Rdm,
            _ => return None,
        })
    }
}

/// Codec errors.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ArtNetError {
    #[error("not an Art-Net packet")]
    NotArtNet,
    #[error("packet too short for {0:?}")]
    Truncated(OpCode),
    #[error("unsupported OpCode 0x{0:04x}")]
    UnsupportedOpCode(u16),
    #[error("protocol version {0} too old")]
    OldVersion(u16),
    #[error("invalid DMX length {0}")]
    BadDmxLength(usize),
}

fn header(buf: &mut Vec<u8>, op: OpCode, with_version: bool) {
    buf.extend_from_slice(&ARTNET_ID);
    buf.extend_from_slice(&(op as u16).to_le_bytes());
    if with_version {
        buf.extend_from_slice(&PROTOCOL_VERSION.to_be_bytes());
    }
}

fn be16(b: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([b[i], b[i + 1]])
}

/// Read the OpCode of a packet without parsing the body.
pub fn peek_opcode(bytes: &[u8]) -> Result<u16, ArtNetError> {
    if bytes.len() < 10 || bytes[..8] != ARTNET_ID {
        return Err(ArtNetError::NotArtNet);
    }
    Ok(u16::from_le_bytes([bytes[8], bytes[9]]))
}

fn check(bytes: &[u8], op: OpCode, min_len: usize) -> Result<(), ArtNetError> {
    if bytes.len() < min_len {
        return Err(ArtNetError::Truncated(op));
    }
    Ok(())
}

fn check_version(bytes: &[u8]) -> Result<(), ArtNetError> {
    let v = be16(bytes, 10);
    if v < PROTOCOL_VERSION {
        return Err(ArtNetError::OldVersion(v));
    }
    Ok(())
}

/// Write a NUL-terminated string into a fixed field (truncating so the last
/// byte stays NUL).
fn put_str(dst: &mut [u8], s: &str) {
    dst.fill(0);
    let n = s.len().min(dst.len() - 1);
    dst[..n].copy_from_slice(&s.as_bytes()[..n]);
}

/// Read a NUL-terminated string from a fixed field (lossy UTF-8).
fn get_str(src: &[u8]) -> String {
    let end = src.iter().position(|&b| b == 0).unwrap_or(src.len());
    String::from_utf8_lossy(&src[..end]).into_owned()
}

// ---------------------------------------------------------------------------
// ArtPoll

/// ArtPoll (OpCode 0x2000).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArtPoll {
    /// Flags (bit 1: send ArtPollReply on change, bit 5: targeted mode, ...).
    pub flags: u8,
    /// Minimum diagnostics priority.
    pub diag_priority: u8,
    /// Targeted mode: top of the port-address range.
    pub target_top: u16,
    /// Targeted mode: bottom of the port-address range.
    pub target_bottom: u16,
    pub esta_man: u16,
    pub oem: u16,
}

impl ArtPoll {
    /// Flag: targeted mode enabled.
    pub const FLAG_TARGETED: u8 = 0x20;
    /// Flag: send ArtPollReply whenever node conditions change.
    pub const FLAG_REPLY_ON_CHANGE: u8 = 0x02;

    /// Whether the controller asked for unsolicited ArtPollReplies on
    /// changes.
    pub fn reply_on_change(&self) -> bool {
        self.flags & Self::FLAG_REPLY_ON_CHANGE != 0
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(22);
        header(&mut b, OpCode::Poll, true);
        b.push(self.flags);
        b.push(self.diag_priority);
        b.extend_from_slice(&self.target_top.to_be_bytes());
        b.extend_from_slice(&self.target_bottom.to_be_bytes());
        b.extend_from_slice(&self.esta_man.to_be_bytes());
        b.extend_from_slice(&self.oem.to_be_bytes());
        b
    }

    /// Parse; the targeted-mode and ESTA/OEM fields are optional (older
    /// controllers send only 14 bytes).
    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::Poll, 14)?;
        let opt16 = |i: usize| if b.len() >= i + 2 { be16(b, i) } else { 0 };
        Ok(Self {
            flags: b[12],
            diag_priority: b[13],
            target_top: opt16(14),
            target_bottom: opt16(16),
            esta_man: opt16(18),
            oem: opt16(20),
        })
    }

    /// Whether a port-address is addressed by this poll (always true when
    /// targeted mode is off).
    pub fn targets(&self, universe: UniverseId) -> bool {
        if self.flags & Self::FLAG_TARGETED == 0 {
            return true;
        }
        (self.target_bottom..=self.target_top).contains(&universe.0)
    }
}

// ---------------------------------------------------------------------------
// ArtPollReply

/// ArtPollReply (OpCode 0x2100), full Art-Net 4 layout (239 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtPollReply {
    pub ip: Ipv4Addr,
    pub port: u16,
    pub version_info: u16,
    /// Bits 14-8 of the port-address.
    pub net_switch: u8,
    /// Bits 7-4 of the port-address.
    pub sub_switch: u8,
    pub oem: u16,
    pub ubea_version: u8,
    pub status1: u8,
    pub esta_man: u16,
    /// Short name (max 17 chars).
    pub short_name: String,
    /// Long name (max 63 chars).
    pub long_name: String,
    /// Node report (max 63 chars).
    pub node_report: String,
    /// Number of ports (0..=4).
    pub num_ports: u16,
    pub port_types: [u8; 4],
    pub good_input: [u8; 4],
    pub good_output_a: [u8; 4],
    /// Bits 3-0 of input port-addresses.
    pub sw_in: [u8; 4],
    /// Bits 3-0 of output port-addresses.
    pub sw_out: [u8; 4],
    pub acn_priority: u8,
    pub sw_macro: u8,
    pub sw_remote: u8,
    pub style: u8,
    pub mac: [u8; 6],
    pub bind_ip: Ipv4Addr,
    pub bind_index: u8,
    pub status2: u8,
    pub good_output_b: [u8; 4],
    pub status3: u8,
    pub default_resp_uid: [u8; 6],
    pub user: u16,
    pub refresh_rate: u16,
    pub background_queue_policy: u8,
}

impl Default for ArtPollReply {
    fn default() -> Self {
        Self {
            ip: Ipv4Addr::UNSPECIFIED,
            port: ARTNET_PORT,
            version_info: 0,
            net_switch: 0,
            sub_switch: 0,
            oem: 0x00FF, // "unknown" OEM code
            ubea_version: 0,
            status1: 0,
            esta_man: 0,
            short_name: String::new(),
            long_name: String::new(),
            node_report: String::new(),
            num_ports: 0,
            port_types: [0; 4],
            good_input: [0; 4],
            good_output_a: [0; 4],
            sw_in: [0; 4],
            sw_out: [0; 4],
            acn_priority: 100,
            sw_macro: 0,
            sw_remote: 0,
            style: 0,
            mac: [0; 6],
            bind_ip: Ipv4Addr::UNSPECIFIED,
            bind_index: 1,
            status2: 0,
            good_output_b: [0; 4],
            status3: 0,
            default_resp_uid: [0; 6],
            user: 0,
            refresh_rate: 0,
            background_queue_policy: 0,
        }
    }
}

impl ArtPollReply {
    /// Port type bit: port can output DMX from Art-Net.
    pub const PORT_OUTPUT: u8 = 0x80;
    /// Port type bit: port can input onto Art-Net.
    pub const PORT_INPUT: u8 = 0x40;
    /// Style code: visualiser.
    pub const STYLE_VISUAL: u8 = 0x04;
    /// Style code: a node.
    pub const STYLE_NODE: u8 = 0x00;
    /// GoodOutputA bit: data is being transmitted.
    pub const GOOD_OUTPUT_DATA: u8 = 0x80;
    /// Status2: supports 15-bit port-address (Art-Net 3/4).
    pub const STATUS2_PORT_ADDRESS_15BIT: u8 = 0x08;
    /// Status2: can switch to sACN output.
    pub const STATUS2_SACN: u8 = 0x10;
    /// Status1: device is RDM capable.
    pub const STATUS1_RDM: u8 = 0x02;
    /// GoodOutputB bit: RDM is disabled on this port.
    pub const GOOD_OUTPUT_B_RDM_DISABLED: u8 = 0x80;
    /// GoodOutputB bit: output style continuous.
    pub const GOOD_OUTPUT_B_CONTINUOUS: u8 = 0x40;

    /// Full output port-addresses of the active ports of this page.
    pub fn output_universes(&self) -> Vec<UniverseId> {
        (0..(self.num_ports as usize).min(4))
            .filter(|&i| self.port_types[i] & Self::PORT_OUTPUT != 0)
            .map(|i| UniverseId::from_artnet(self.net_switch, self.sub_switch, self.sw_out[i]))
            .collect()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut b = vec![0u8; POLL_REPLY_LEN];
        b[..8].copy_from_slice(&ARTNET_ID);
        b[8..10].copy_from_slice(&(OpCode::PollReply as u16).to_le_bytes());
        b[10..14].copy_from_slice(&self.ip.octets());
        b[14..16].copy_from_slice(&self.port.to_le_bytes());
        b[16..18].copy_from_slice(&self.version_info.to_be_bytes());
        b[18] = self.net_switch;
        b[19] = self.sub_switch;
        b[20..22].copy_from_slice(&self.oem.to_be_bytes());
        b[22] = self.ubea_version;
        b[23] = self.status1;
        b[24..26].copy_from_slice(&self.esta_man.to_le_bytes());
        put_str(&mut b[26..44], &self.short_name);
        put_str(&mut b[44..108], &self.long_name);
        put_str(&mut b[108..172], &self.node_report);
        b[172..174].copy_from_slice(&self.num_ports.to_be_bytes());
        b[174..178].copy_from_slice(&self.port_types);
        b[178..182].copy_from_slice(&self.good_input);
        b[182..186].copy_from_slice(&self.good_output_a);
        b[186..190].copy_from_slice(&self.sw_in);
        b[190..194].copy_from_slice(&self.sw_out);
        b[194] = self.acn_priority;
        b[195] = self.sw_macro;
        b[196] = self.sw_remote;
        // 197..200 spare
        b[200] = self.style;
        b[201..207].copy_from_slice(&self.mac);
        b[207..211].copy_from_slice(&self.bind_ip.octets());
        b[211] = self.bind_index;
        b[212] = self.status2;
        b[213..217].copy_from_slice(&self.good_output_b);
        b[217] = self.status3;
        b[218..224].copy_from_slice(&self.default_resp_uid);
        b[224..226].copy_from_slice(&self.user.to_be_bytes());
        b[226..228].copy_from_slice(&self.refresh_rate.to_be_bytes());
        b[228] = self.background_queue_policy;
        // 229..239 filler
        b
    }

    /// Parse. Older (shorter) replies are accepted down to 207 bytes (up
    /// to the MAC); missing trailing fields default to 0.
    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::PollReply, 207)?;
        let mut full = [0u8; POLL_REPLY_LEN];
        let n = b.len().min(POLL_REPLY_LEN);
        full[..n].copy_from_slice(&b[..n]);
        let b = &full;
        let arr4 = |i: usize| [b[i], b[i + 1], b[i + 2], b[i + 3]];
        let arr6 = |i: usize| [b[i], b[i + 1], b[i + 2], b[i + 3], b[i + 4], b[i + 5]];
        Ok(Self {
            ip: Ipv4Addr::from(arr4(10)),
            port: u16::from_le_bytes([b[14], b[15]]),
            version_info: be16(b, 16),
            net_switch: b[18],
            sub_switch: b[19],
            oem: be16(b, 20),
            ubea_version: b[22],
            status1: b[23],
            esta_man: u16::from_le_bytes([b[24], b[25]]),
            short_name: get_str(&b[26..44]),
            long_name: get_str(&b[44..108]),
            node_report: get_str(&b[108..172]),
            num_ports: be16(b, 172),
            port_types: arr4(174),
            good_input: arr4(178),
            good_output_a: arr4(182),
            sw_in: arr4(186),
            sw_out: arr4(190),
            acn_priority: b[194],
            sw_macro: b[195],
            sw_remote: b[196],
            style: b[200],
            mac: arr6(201),
            bind_ip: Ipv4Addr::from(arr4(207)),
            bind_index: b[211],
            status2: b[212],
            good_output_b: arr4(213),
            status3: b[217],
            default_resp_uid: arr6(218),
            user: be16(b, 224),
            refresh_rate: be16(b, 226),
            background_queue_policy: b[228],
        })
    }
}

// ---------------------------------------------------------------------------
// ArtDmx

/// ArtDmx (OpCode 0x5000), borrowing the slot data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtDmx<'a> {
    /// Sequence number 1..=255, 0 = disabled.
    pub sequence: u8,
    /// Physical input port (informational).
    pub physical: u8,
    /// 15-bit port-address.
    pub universe: UniverseId,
    /// 2..=512 slots.
    pub data: &'a [u8],
}

impl<'a> ArtDmx<'a> {
    /// Encode. Odd lengths are padded with a 0 slot (the spec requires an
    /// even length); data is truncated to 512.
    pub fn encode(&self) -> Vec<u8> {
        let data = &self.data[..self.data.len().min(512)];
        let mut len = data.len().max(2);
        len += len % 2;
        let mut b = Vec::with_capacity(18 + len);
        header(&mut b, OpCode::Dmx, true);
        b.push(self.sequence);
        b.push(self.physical);
        b.push((self.universe.0 & 0xFF) as u8);
        b.push(((self.universe.0 >> 8) & 0x7F) as u8);
        b.extend_from_slice(&(len as u16).to_be_bytes());
        b.extend_from_slice(data);
        b.resize(18 + len, 0);
        b
    }

    /// Parse. Lengths are accepted leniently (1..=512, also odd) but the
    /// packet must contain the announced number of slots.
    pub fn decode(b: &'a [u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::Dmx, 18)?;
        check_version(b)?;
        let len = be16(b, 16) as usize;
        if len == 0 || len > 512 {
            return Err(ArtNetError::BadDmxLength(len));
        }
        let data = b
            .get(18..18 + len)
            .ok_or(ArtNetError::Truncated(OpCode::Dmx))?;
        Ok(Self {
            sequence: b[12],
            physical: b[13],
            universe: UniverseId(u16::from_le_bytes([b[14], b[15] & 0x7F])),
            data,
        })
    }
}

// ---------------------------------------------------------------------------
// ArtSync

/// ArtSync (OpCode 0x5200).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArtSync;

impl ArtSync {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(14);
        header(&mut b, OpCode::Sync, true);
        b.extend_from_slice(&[0, 0]);
        b
    }

    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::Sync, 12)?;
        Ok(Self)
    }
}

// ---------------------------------------------------------------------------
// ArtAddress

/// ArtAddress (OpCode 0x6000): remote programming of a node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArtAddress {
    /// New Net (bit 7 set = program), 0x7F = no change.
    pub net_switch: u8,
    pub bind_index: u8,
    /// Empty = no change.
    pub short_name: String,
    /// Empty = no change.
    pub long_name: String,
    pub sw_in: [u8; 4],
    pub sw_out: [u8; 4],
    pub sub_switch: u8,
    pub acn_priority: u8,
    pub command: u8,
}

impl ArtAddress {
    pub const LEN: usize = 107;

    /// The net value to program, if bit 7 is set.
    pub fn program_net(&self) -> Option<u8> {
        (self.net_switch & 0x80 != 0).then_some(self.net_switch & 0x7F)
    }

    /// The sub-net value to program, if bit 7 is set.
    pub fn program_sub_net(&self) -> Option<u8> {
        (self.sub_switch & 0x80 != 0).then_some(self.sub_switch & 0x0F)
    }

    /// The output universe (bits 3-0) to program for port `i`, if bit 7 is
    /// set.
    pub fn program_sw_out(&self, i: usize) -> Option<u8> {
        let v = *self.sw_out.get(i)?;
        (v & 0x80 != 0).then_some(v & 0x0F)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(Self::LEN);
        header(&mut b, OpCode::Address, true);
        b.push(self.net_switch);
        b.push(self.bind_index);
        let mut s = [0u8; 18];
        put_str(&mut s, &self.short_name);
        b.extend_from_slice(&s);
        let mut l = [0u8; 64];
        put_str(&mut l, &self.long_name);
        b.extend_from_slice(&l);
        b.extend_from_slice(&self.sw_in);
        b.extend_from_slice(&self.sw_out);
        b.push(self.sub_switch);
        b.push(self.acn_priority);
        b.push(self.command);
        b
    }

    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::Address, Self::LEN)?;
        Ok(Self {
            net_switch: b[12],
            bind_index: b[13],
            short_name: get_str(&b[14..32]),
            long_name: get_str(&b[32..96]),
            sw_in: [b[96], b[97], b[98], b[99]],
            sw_out: [b[100], b[101], b[102], b[103]],
            sub_switch: b[104],
            acn_priority: b[105],
            command: b[106],
        })
    }
}

// ---------------------------------------------------------------------------
// RDM transport (codec only)

/// ArtTodRequest (OpCode 0x8000).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArtTodRequest {
    pub net: u8,
    /// 0x00 = TodFull.
    pub command: u8,
    /// Low bytes of the port-addresses (max 32).
    pub addresses: Vec<u8>,
}

impl ArtTodRequest {
    pub fn encode(&self) -> Vec<u8> {
        let n = self.addresses.len().min(32);
        let mut b = Vec::with_capacity(24 + n);
        header(&mut b, OpCode::TodRequest, true);
        b.extend_from_slice(&[0; 9]); // filler1, filler2, spare1-7
        b.push(self.net);
        b.push(self.command);
        b.push(n as u8);
        b.extend_from_slice(&self.addresses[..n]);
        b
    }

    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::TodRequest, 24)?;
        let n = (b[23] as usize).min(32);
        let addresses = b
            .get(24..24 + n)
            .ok_or(ArtNetError::Truncated(OpCode::TodRequest))?
            .to_vec();
        Ok(Self {
            net: b[21],
            command: b[22],
            addresses,
        })
    }

    /// Full port-addresses requested.
    pub fn universes(&self) -> impl Iterator<Item = UniverseId> + '_ {
        self.addresses
            .iter()
            .map(|&a| UniverseId(((self.net as u16 & 0x7F) << 8) | a as u16))
    }
}

/// ArtTodControl (OpCode 0x8200).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArtTodControl {
    pub net: u8,
    /// See the `ATC_*` constants.
    pub command: u8,
    /// Low byte of the port-address.
    pub address: u8,
}

impl ArtTodControl {
    pub const LEN: usize = 24;
    /// No action.
    pub const ATC_NONE: u8 = 0x00;
    /// Flush the TOD and run full discovery.
    pub const ATC_FLUSH: u8 = 0x01;
    /// End incremental discovery.
    pub const ATC_END: u8 = 0x02;
    /// Enable incremental discovery.
    pub const ATC_INC_ON: u8 = 0x03;
    /// Disable incremental discovery.
    pub const ATC_INC_OFF: u8 = 0x04;

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(Self::LEN);
        header(&mut b, OpCode::TodControl, true);
        b.extend_from_slice(&[0; 9]); // filler1, filler2, spare1-7
        b.push(self.net);
        b.push(self.command);
        b.push(self.address);
        b
    }

    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::TodControl, Self::LEN)?;
        Ok(Self {
            net: b[21],
            command: b[22],
            address: b[23],
        })
    }

    /// Full port-address.
    pub fn universe(&self) -> UniverseId {
        UniverseId(((self.net as u16 & 0x7F) << 8) | self.address as u16)
    }
}

/// A 48-bit RDM UID.
pub type RdmUid = [u8; 6];

/// ArtTodData (OpCode 0x8100).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArtTodData {
    pub rdm_version: u8,
    pub port: u8,
    pub bind_index: u8,
    pub net: u8,
    /// 0x00 = TodFull, 0xFF = TodNak.
    pub command_response: u8,
    /// Low byte of the port-address.
    pub address: u8,
    pub uid_total: u16,
    pub block_count: u8,
    pub uids: Vec<RdmUid>,
}

impl ArtTodData {
    pub fn encode(&self) -> Vec<u8> {
        let n = self.uids.len().min(200);
        let mut b = Vec::with_capacity(28 + 6 * n);
        header(&mut b, OpCode::TodData, true);
        b.push(self.rdm_version);
        b.push(self.port);
        b.extend_from_slice(&[0; 6]);
        b.push(self.bind_index);
        b.push(self.net);
        b.push(self.command_response);
        b.push(self.address);
        b.extend_from_slice(&self.uid_total.to_be_bytes());
        b.push(self.block_count);
        b.push(n as u8);
        for uid in &self.uids[..n] {
            b.extend_from_slice(uid);
        }
        b
    }

    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::TodData, 28)?;
        let n = b[27] as usize;
        let body = b
            .get(28..28 + 6 * n)
            .ok_or(ArtNetError::Truncated(OpCode::TodData))?;
        Ok(Self {
            rdm_version: b[12],
            port: b[13],
            bind_index: b[20],
            net: b[21],
            command_response: b[22],
            address: b[23],
            uid_total: be16(b, 24),
            block_count: b[26],
            uids: body.as_chunks::<6>().0.to_vec(),
        })
    }

    /// Full port-address.
    pub fn universe(&self) -> UniverseId {
        UniverseId(((self.net as u16 & 0x7F) << 8) | self.address as u16)
    }
}

/// ArtRdm (OpCode 0x8300). `rdm` is the RDM packet without the start code.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArtRdm {
    pub rdm_version: u8,
    pub fifo_avail: u8,
    pub fifo_max: u8,
    pub net: u8,
    /// 0x00 = ArProcess.
    pub command: u8,
    /// Low byte of the port-address.
    pub address: u8,
    pub rdm: Vec<u8>,
}

impl ArtRdm {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(24 + self.rdm.len());
        header(&mut b, OpCode::Rdm, true);
        b.push(self.rdm_version);
        b.push(0); // filler2
        b.extend_from_slice(&[0; 5]); // spare1-5
        b.push(self.fifo_avail);
        b.push(self.fifo_max);
        b.push(self.net);
        b.push(self.command);
        b.push(self.address);
        b.extend_from_slice(&self.rdm);
        b
    }

    pub fn decode(b: &[u8]) -> Result<Self, ArtNetError> {
        check(b, OpCode::Rdm, 24)?;
        Ok(Self {
            rdm_version: b[12],
            fifo_avail: b[19],
            fifo_max: b[20],
            net: b[21],
            command: b[22],
            address: b[23],
            rdm: b[24..].to_vec(),
        })
    }

    /// Full port-address.
    pub fn universe(&self) -> UniverseId {
        UniverseId(((self.net as u16 & 0x7F) << 8) | self.address as u16)
    }
}

// ---------------------------------------------------------------------------
// Generic packet

/// Any parsed Art-Net packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtNetPacket<'a> {
    Poll(ArtPoll),
    PollReply(Box<ArtPollReply>),
    Dmx(ArtDmx<'a>),
    Sync(ArtSync),
    Address(Box<ArtAddress>),
    TodRequest(ArtTodRequest),
    TodData(ArtTodData),
    TodControl(ArtTodControl),
    Rdm(ArtRdm),
}

impl<'a> ArtNetPacket<'a> {
    /// Parse any supported packet.
    pub fn decode(b: &'a [u8]) -> Result<Self, ArtNetError> {
        let raw = peek_opcode(b)?;
        let op = OpCode::from_u16(raw).ok_or(ArtNetError::UnsupportedOpCode(raw))?;
        Ok(match op {
            OpCode::Poll => Self::Poll(ArtPoll::decode(b)?),
            OpCode::PollReply => Self::PollReply(Box::new(ArtPollReply::decode(b)?)),
            OpCode::Dmx => Self::Dmx(ArtDmx::decode(b)?),
            OpCode::Sync => Self::Sync(ArtSync::decode(b)?),
            OpCode::Address => Self::Address(Box::new(ArtAddress::decode(b)?)),
            OpCode::TodRequest => Self::TodRequest(ArtTodRequest::decode(b)?),
            OpCode::TodData => Self::TodData(ArtTodData::decode(b)?),
            OpCode::Rdm => Self::Rdm(ArtRdm::decode(b)?),
            OpCode::TodControl => Self::TodControl(ArtTodControl::decode(b)?),
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Poll(p) => p.encode(),
            Self::PollReply(p) => p.encode(),
            Self::Dmx(p) => p.encode(),
            Self::Sync(p) => p.encode(),
            Self::Address(p) => p.encode(),
            Self::TodRequest(p) => p.encode(),
            Self::TodData(p) => p.encode(),
            Self::TodControl(p) => p.encode(),
            Self::Rdm(p) => p.encode(),
        }
    }
}

// ---------------------------------------------------------------------------
// Node description → ArtPollReply pages

/// Description of a (virtual) Art-Net node, used to build ArtPollReply
/// pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeInfo {
    pub short_name: String,
    pub long_name: String,
    /// Output port-addresses (the universes this node "listens" to).
    pub ports: Vec<UniverseId>,
    pub mac: [u8; 6],
    pub oem: u16,
    pub esta_man: u16,
    pub style: u8,
    pub version_info: u16,
    /// Advertise RDM support (Status1 bit 1, GoodOutputB RDM enabled).
    pub rdm: bool,
}

impl Default for NodeInfo {
    fn default() -> Self {
        Self {
            short_name: "Beamyard".into(),
            long_name: "Beamyard stage visualizer".into(),
            ports: vec![UniverseId(0)],
            mac: [0; 6],
            oem: 0x00FF,
            esta_man: 0,
            style: ArtPollReply::STYLE_VISUAL,
            version_info: 1,
            rdm: false,
        }
    }
}

impl NodeInfo {
    /// Ports grouped into ArtPollReply pages: sorted, deduplicated, up to 4
    /// ports per page sharing the same Net and Sub-Net. Page `i` has
    /// BindIndex `i + 1`. Always at least one (possibly empty) page.
    pub fn pages(&self) -> Vec<Vec<UniverseId>> {
        let mut ports = self.ports.clone();
        ports.sort();
        ports.dedup();
        let mut pages: Vec<Vec<UniverseId>> = Vec::new();
        for u in ports {
            let (net, sub, _) = u.artnet_parts();
            match pages.last_mut() {
                Some(p)
                    if p.len() < 4
                        && p[0].artnet_parts().0 == net
                        && p[0].artnet_parts().1 == sub =>
                {
                    p.push(u)
                }
                _ => pages.push(vec![u]),
            }
        }
        if pages.is_empty() {
            pages.push(Vec::new());
        }
        pages
    }

    /// Where a port-address appears in the ArtPollReply pages:
    /// `(bind_index, port_number)` with BindIndex 1.. and port number 1..=4.
    pub fn port_of(&self, universe: UniverseId) -> Option<(u8, u8)> {
        self.pages().iter().enumerate().find_map(|(i, p)| {
            p.iter()
                .position(|u| *u == universe)
                .map(|j| ((i + 1).min(255) as u8, j as u8 + 1))
        })
    }

    /// Apply an ArtAddress: short/long name (when non-empty) and
    /// Net/Sub-Net/output universe programming of the page selected by
    /// `BindIndex` (0 or 1 = first page). Returns `true` if anything
    /// changed. Input ports and commands (merge modes, indicators, ...) are
    /// not modelled.
    pub fn apply_address(&mut self, a: &ArtAddress) -> bool {
        let before = self.clone();
        if !a.short_name.is_empty() {
            self.short_name = a.short_name.clone();
        }
        if !a.long_name.is_empty() {
            self.long_name = a.long_name.clone();
        }
        let pages = self.pages();
        let page_index = usize::from(a.bind_index.max(1)) - 1;
        if let Some(page) = pages.get(page_index) {
            let (old_net, old_sub) = page
                .first()
                .map(|u| {
                    let (n, s, _) = u.artnet_parts();
                    (n, s)
                })
                .unwrap_or((0, 0));
            let net = a.program_net().unwrap_or(old_net);
            let sub = a.program_sub_net().unwrap_or(old_sub);
            let mut new_page = Vec::with_capacity(4);
            for (i, u) in page.iter().enumerate() {
                let uni = a.program_sw_out(i).unwrap_or(u.artnet_parts().2);
                new_page.push(UniverseId::from_artnet(net, sub, uni));
            }
            // A port-less page can get its first port programmed.
            if page.is_empty()
                && let Some(uni) = a.program_sw_out(0)
            {
                new_page.push(UniverseId::from_artnet(net, sub, uni));
            }
            if new_page != *page {
                self.ports.retain(|u| !page.contains(u));
                self.ports.extend(new_page);
            }
        }
        *self != before
    }

    /// Build the ArtPollReply pages for this node reporting address `ip`.
    ///
    /// Ports are grouped into pages of up to 4 sharing the same Net and
    /// Sub-Net (as required by the ArtPollReply layout); pages are numbered
    /// via BindIndex starting at 1. A node without ports sends one page with
    /// zero ports.
    pub fn poll_replies(&self, ip: Ipv4Addr, node_report: &str) -> Vec<ArtPollReply> {
        let pages = self.pages();
        let multi = pages.len() > 1;
        pages
            .iter()
            .enumerate()
            .map(|(i, page)| {
                let (net, sub) = page
                    .first()
                    .map(|u| {
                        let (n, s, _) = u.artnet_parts();
                        (n, s)
                    })
                    .unwrap_or((0, 0));
                let mut r = ArtPollReply {
                    ip,
                    bind_ip: if multi { ip } else { Ipv4Addr::UNSPECIFIED },
                    bind_index: (i + 1).min(255) as u8,
                    version_info: self.version_info,
                    net_switch: net,
                    sub_switch: sub,
                    oem: self.oem,
                    esta_man: self.esta_man,
                    short_name: self.short_name.clone(),
                    long_name: self.long_name.clone(),
                    node_report: node_report.to_string(),
                    num_ports: page.len() as u16,
                    style: self.style,
                    mac: self.mac,
                    // Status1: indicators normal, port-address programmed by
                    // network.
                    status1: 0b1110_0000
                        | if self.rdm {
                            ArtPollReply::STATUS1_RDM
                        } else {
                            0
                        },
                    status2: ArtPollReply::STATUS2_PORT_ADDRESS_15BIT,
                    ..Default::default()
                };
                for (j, u) in page.iter().enumerate() {
                    r.port_types[j] = ArtPollReply::PORT_OUTPUT;
                    r.good_output_a[j] = ArtPollReply::GOOD_OUTPUT_DATA;
                    r.sw_out[j] = u.artnet_parts().2;
                    r.good_output_b[j] = ArtPollReply::GOOD_OUTPUT_B_CONTINUOUS
                        | if self.rdm {
                            0
                        } else {
                            ArtPollReply::GOOD_OUTPUT_B_RDM_DISABLED
                        };
                }
                r
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_roundtrip() {
        let p = ArtPoll {
            flags: 0x22,
            diag_priority: 0x10,
            target_top: 300,
            target_bottom: 10,
            esta_man: 0x1234,
            oem: 0x5678,
        };
        let b = p.encode();
        assert_eq!(&b[..8], b"Art-Net\0");
        assert_eq!(&b[8..12], &[0x00, 0x20, 0, 14]);
        assert_eq!(ArtPoll::decode(&b).unwrap(), p);
        assert!(p.targets(UniverseId(10)));
        assert!(!p.targets(UniverseId(301)));
        // Short legacy poll.
        let short = &b[..14];
        let d = ArtPoll::decode(short).unwrap();
        assert_eq!(d.flags, 0x22);
        assert_eq!(d.target_top, 0);
    }

    #[test]
    fn poll_reply_layout() {
        let r = ArtPollReply {
            ip: Ipv4Addr::new(10, 0, 0, 5),
            net_switch: 0x12,
            sub_switch: 0x3,
            short_name: "Beamyard".into(),
            long_name: "A long name".into(),
            node_report: "#0001 [0000] ok".into(),
            num_ports: 2,
            port_types: [0x80, 0x80, 0, 0],
            sw_out: [1, 2, 0, 0],
            mac: [1, 2, 3, 4, 5, 6],
            bind_index: 3,
            refresh_rate: 44,
            ..Default::default()
        };
        let b = r.encode();
        assert_eq!(b.len(), 239);
        assert_eq!(&b[8..10], &[0x00, 0x21]);
        assert_eq!(&b[10..14], &[10, 0, 0, 5]);
        assert_eq!(&b[14..16], &[0x36, 0x19]);
        assert_eq!(b[18], 0x12);
        assert_eq!(&b[26..35], b"Beamyard\0");
        assert_eq!(&b[172..174], &[0, 2]);
        assert_eq!(b[190], 1);
        assert_eq!(&b[201..207], &[1, 2, 3, 4, 5, 6]);
        assert_eq!(b[211], 3);
        assert_eq!(&b[226..228], &[0, 44]);
        let d = ArtPollReply::decode(&b).unwrap();
        assert_eq!(d, r);
        assert_eq!(
            d.output_universes(),
            vec![UniverseId(0x1231), UniverseId(0x1232)]
        );
    }

    #[test]
    fn long_names_truncated() {
        let r = ArtPollReply {
            short_name: "x".repeat(40),
            ..Default::default()
        };
        let d = ArtPollReply::decode(&r.encode()).unwrap();
        assert_eq!(d.short_name.len(), 17);
    }

    #[test]
    fn dmx_roundtrip() {
        let data: Vec<u8> = (0..=255).collect();
        let p = ArtDmx {
            sequence: 7,
            physical: 1,
            universe: UniverseId(0x7FFF),
            data: &data,
        };
        let b = p.encode();
        assert_eq!(b.len(), 18 + 256);
        assert_eq!(&b[14..18], &[0xFF, 0x7F, 0x01, 0x00]);
        assert_eq!(ArtDmx::decode(&b).unwrap(), p);
    }

    #[test]
    fn dmx_odd_length_padded() {
        let b = ArtDmx {
            sequence: 0,
            physical: 0,
            universe: UniverseId(1),
            data: &[9, 8, 7],
        }
        .encode();
        let d = ArtDmx::decode(&b).unwrap();
        assert_eq!(d.data, &[9, 8, 7, 0]);
    }

    #[test]
    fn dmx_errors() {
        let mut b = ArtDmx {
            sequence: 0,
            physical: 0,
            universe: UniverseId(1),
            data: &[1, 2],
        }
        .encode();
        b.pop();
        assert_eq!(ArtDmx::decode(&b), Err(ArtNetError::Truncated(OpCode::Dmx)));
        assert_eq!(peek_opcode(b"hello world!"), Err(ArtNetError::NotArtNet));
        let mut old = ArtSync.encode();
        old[8..10].copy_from_slice(&0x5000u16.to_le_bytes());
        old[11] = 13;
        old.extend_from_slice(&[0, 2, 1, 1]);
        assert!(matches!(
            ArtDmx::decode(&old),
            Err(ArtNetError::OldVersion(_)) | Err(ArtNetError::Truncated(_))
        ));
    }

    #[test]
    fn sync_and_generic() {
        let b = ArtSync.encode();
        assert_eq!(b.len(), 14);
        assert_eq!(
            ArtNetPacket::decode(&b).unwrap(),
            ArtNetPacket::Sync(ArtSync)
        );
        let mut unk = b.clone();
        unk[8..10].copy_from_slice(&0x9999u16.to_le_bytes());
        assert_eq!(
            ArtNetPacket::decode(&unk),
            Err(ArtNetError::UnsupportedOpCode(0x9999))
        );
    }

    #[test]
    fn address_roundtrip() {
        let a = ArtAddress {
            net_switch: 0x80 | 5,
            bind_index: 1,
            short_name: "New".into(),
            long_name: "New long".into(),
            sw_in: [0x7F; 4],
            sw_out: [0x83, 0x7F, 0, 0],
            sub_switch: 0x82,
            acn_priority: 255,
            command: 0x04,
        };
        let b = a.encode();
        assert_eq!(b.len(), 107);
        let d = ArtAddress::decode(&b).unwrap();
        assert_eq!(d, a);
        assert_eq!(d.program_net(), Some(5));
        assert_eq!(d.program_sub_net(), Some(2));
        assert_eq!(d.program_sw_out(0), Some(3));
        assert_eq!(d.program_sw_out(1), None);
    }

    #[test]
    fn rdm_packets_roundtrip() {
        let t = ArtTodRequest {
            net: 1,
            command: 0,
            addresses: vec![0x10, 0x11],
        };
        let b = t.encode();
        assert_eq!(b.len(), 26);
        let d = ArtTodRequest::decode(&b).unwrap();
        assert_eq!(d, t);
        assert_eq!(
            d.universes().collect::<Vec<_>>(),
            vec![UniverseId(0x110), UniverseId(0x111)]
        );

        let td = ArtTodData {
            rdm_version: 1,
            port: 1,
            bind_index: 1,
            net: 0,
            command_response: 0,
            address: 3,
            uid_total: 2,
            block_count: 0,
            uids: vec![[1, 2, 3, 4, 5, 6], [6, 5, 4, 3, 2, 1]],
        };
        let d = ArtTodData::decode(&td.encode()).unwrap();
        assert_eq!(d, td);
        assert_eq!(d.universe(), UniverseId(3));

        let r = ArtRdm {
            rdm_version: 1,
            fifo_avail: 0,
            fifo_max: 0,
            net: 0,
            command: 0,
            address: 1,
            rdm: vec![0x01, 0x18, 0xAA],
        };
        let b = r.encode();
        assert_eq!(b.len(), 27);
        assert_eq!(
            ArtNetPacket::decode(&b).unwrap(),
            ArtNetPacket::Rdm(r.clone())
        );
    }

    #[test]
    fn node_info_pages() {
        let info = NodeInfo {
            ports: vec![
                UniverseId(0),
                UniverseId(1),
                UniverseId(2),
                UniverseId(3),
                UniverseId(4),
                UniverseId(0x20),
            ],
            ..Default::default()
        };
        let pages = info.poll_replies(Ipv4Addr::new(192, 168, 1, 2), "");
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0].num_ports, 4);
        assert_eq!(pages[0].bind_index, 1);
        assert_eq!(pages[1].bind_index, 2);
        assert_eq!(pages[1].output_universes(), vec![UniverseId(4)]);
        assert_eq!(pages[2].sub_switch, 2);
        assert_eq!(pages[2].output_universes(), vec![UniverseId(0x20)]);
        assert_eq!(pages[0].short_name, "Beamyard");

        let empty = NodeInfo {
            ports: vec![],
            ..Default::default()
        };
        let p = empty.poll_replies(Ipv4Addr::LOCALHOST, "");
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].num_ports, 0);
    }

    #[test]
    fn tod_control_roundtrip() {
        let c = ArtTodControl {
            net: 2,
            command: ArtTodControl::ATC_FLUSH,
            address: 0x13,
        };
        let b = c.encode();
        assert_eq!(b.len(), 24);
        assert_eq!(
            ArtNetPacket::decode(&b).unwrap(),
            ArtNetPacket::TodControl(c)
        );
        assert_eq!(c.universe(), UniverseId(0x213));
    }

    #[test]
    fn port_location_and_rdm_flags() {
        let info = NodeInfo {
            ports: (0..6).map(UniverseId).collect(),
            rdm: true,
            ..Default::default()
        };
        assert_eq!(info.port_of(UniverseId(0)), Some((1, 1)));
        assert_eq!(info.port_of(UniverseId(5)), Some((2, 2)));
        assert_eq!(info.port_of(UniverseId(9)), None);
        let p = &info.poll_replies(Ipv4Addr::LOCALHOST, "")[0];
        assert_ne!(p.status1 & ArtPollReply::STATUS1_RDM, 0);
        assert_eq!(
            p.good_output_b[0] & ArtPollReply::GOOD_OUTPUT_B_RDM_DISABLED,
            0
        );
    }

    #[test]
    fn apply_address_programs_node() {
        let mut info = NodeInfo {
            ports: vec![UniverseId(0), UniverseId(1), UniverseId(0x20)],
            ..Default::default()
        };
        // No change.
        assert!(!info.apply_address(&ArtAddress {
            net_switch: 0x7F,
            sub_switch: 0x7F,
            sw_in: [0x7F; 4],
            sw_out: [0x7F; 4],
            ..Default::default()
        }));
        // Rename + re-program port 2 of page 1 to universe 5 and the
        // sub-net to 3.
        assert!(info.apply_address(&ArtAddress {
            net_switch: 0x7F,
            bind_index: 1,
            short_name: "Renamed".into(),
            long_name: "Renamed node".into(),
            sw_out: [0x7F, 0x85, 0x7F, 0x7F],
            sub_switch: 0x83,
            ..Default::default()
        }));
        assert_eq!(info.short_name, "Renamed");
        assert_eq!(info.long_name, "Renamed node");
        let mut ports = info.ports.clone();
        ports.sort();
        assert_eq!(
            ports,
            vec![UniverseId(0x20), UniverseId(0x30), UniverseId(0x35)]
        );
        // Page 2 (now the universes of sub-net 3 sort after 0x20).
        assert!(info.apply_address(&ArtAddress {
            net_switch: 0x81,
            bind_index: 1,
            sw_out: [0x7F; 4],
            sub_switch: 0x7F,
            ..Default::default()
        }));
        assert!(info.ports.contains(&UniverseId(0x120)));
    }
}
