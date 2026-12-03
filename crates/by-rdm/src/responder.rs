//! Virtual RDM responders: one per patched virtual fixture.
//!
//! A [`ResponderSet`] is built from a plain list of [`ResponderInfo`]
//! descriptions (see [`crate::scene`] for building it from a
//! `by_core::Scene`). It answers RDM requests addressed to its UIDs and
//! reports SET requests as [`RdmChange`] events, which the application turns
//! into scene commands.

use crate::message::{
    CommandClass, NackReason, RdmError, RdmMessage, SUB_DEVICE_ROOT, category,
    encode_discovery_response, get_label, pid, put_label,
};
use crate::uid::Uid;
use by_core::{DmxAddress, UniverseId};

/// RDM protocol version reported in DEVICE_INFO (1.0).
pub const RDM_PROTOCOL_VERSION: u16 = 0x0100;

/// One DMX personality (a GDTF DMX mode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Personality {
    /// Description (GDTF mode name), max. 32 characters on the wire.
    pub description: String,
    /// Number of DMX slots.
    pub footprint: u16,
}

impl Personality {
    pub fn new(description: impl Into<String>, footprint: u16) -> Self {
        Self {
            description: description.into(),
            footprint,
        }
    }
}

/// Description of one virtual responder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponderInfo {
    pub uid: Uid,
    /// Opaque caller id, echoed in [`RdmChange::tag`] (Beamyard uses the
    /// fixture's `ObjectId` as `u128`).
    pub tag: u128,
    /// DEVICE_LABEL (fixture name).
    pub label: String,
    /// MANUFACTURER_LABEL.
    pub manufacturer: String,
    /// DEVICE_MODEL_DESCRIPTION.
    pub model: String,
    /// Device model id in DEVICE_INFO.
    pub model_id: u16,
    /// Product category in DEVICE_INFO (see [`category`]).
    pub category: u16,
    pub software_version_id: u32,
    pub software_version_label: String,
    /// DMX personalities (≥ 1 for a meaningful DEVICE_INFO).
    pub personalities: Vec<Personality>,
    /// Current personality, 1-based (0 if there are none).
    pub personality: u8,
    /// Patch. `None` = unpatched: the responder is on no port, DEVICE_INFO
    /// reports start address 0xFFFF.
    pub address: Option<DmxAddress>,
    /// IDENTIFY_DEVICE state.
    pub identify: bool,
}

impl ResponderInfo {
    /// A responder with a single personality and defaults for the rest.
    pub fn new(uid: Uid, label: impl Into<String>) -> Self {
        Self {
            uid,
            tag: 0,
            label: label.into(),
            manufacturer: "Beamyard".into(),
            model: "Virtual fixture".into(),
            model_id: 0,
            category: category::FIXTURE,
            software_version_id: 1,
            software_version_label: concat!("Beamyard ", env!("CARGO_PKG_VERSION")).into(),
            personalities: Vec::new(),
            personality: 0,
            address: None,
            identify: false,
        }
    }

    /// Current personality.
    pub fn current_personality(&self) -> Option<&Personality> {
        let i = usize::from(self.personality).checked_sub(1)?;
        self.personalities.get(i)
    }

    /// Footprint of the current personality (0 if unknown).
    pub fn footprint(&self) -> u16 {
        self.current_personality().map_or(0, |p| p.footprint)
    }

    /// Universe the responder is patched to.
    pub fn universe(&self) -> Option<UniverseId> {
        self.address.map(|a| a.universe)
    }

    /// DEVICE_INFO parameter data (19 bytes).
    pub fn device_info(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(19);
        b.extend_from_slice(&RDM_PROTOCOL_VERSION.to_be_bytes());
        b.extend_from_slice(&self.model_id.to_be_bytes());
        b.extend_from_slice(&self.category.to_be_bytes());
        b.extend_from_slice(&self.software_version_id.to_be_bytes());
        b.extend_from_slice(&self.footprint().to_be_bytes());
        b.push(self.personality);
        b.push(self.personalities.len().min(255) as u8);
        let start = match self.address {
            Some(a) if self.footprint() > 0 => a.channel,
            _ => 0xFFFF,
        };
        b.extend_from_slice(&start.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes()); // sub-device count
        b.push(0); // sensor count
        b
    }
}

/// Parsed DEVICE_INFO response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    pub protocol_version: u16,
    pub model_id: u16,
    pub category: u16,
    pub software_version_id: u32,
    pub footprint: u16,
    pub personality: u8,
    pub personality_count: u8,
    /// 0xFFFF = no footprint.
    pub start_address: u16,
    pub sub_device_count: u16,
    pub sensor_count: u8,
}

impl DeviceInfo {
    /// Parse DEVICE_INFO parameter data.
    pub fn parse(b: &[u8]) -> Option<Self> {
        if b.len() < 19 {
            return None;
        }
        let be16 = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
        Some(Self {
            protocol_version: be16(0),
            model_id: be16(2),
            category: be16(4),
            software_version_id: u32::from_be_bytes([b[6], b[7], b[8], b[9]]),
            footprint: be16(10),
            personality: b[12],
            personality_count: b[13],
            start_address: be16(14),
            sub_device_count: be16(16),
            sensor_count: b[18],
        })
    }
}

/// What a SET request changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RdmChangeKind {
    /// New DMX start address (1..=512) within the current universe.
    StartAddress(u16),
    /// New personality: 1-based index and its description (GDTF mode
    /// name).
    Personality { index: u8, description: String },
    /// New device label.
    Label(String),
    /// Identify on/off.
    Identify(bool),
}

/// A change requested via RDM SET, to be applied to the scene by the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdmChange {
    pub uid: Uid,
    /// [`ResponderInfo::tag`] of the responder.
    pub tag: u128,
    /// Universe the responder is patched to.
    pub universe: Option<UniverseId>,
    pub kind: RdmChangeKind,
}

/// One reply of a responder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RdmReply {
    /// A GET/SET/discovery-mute response.
    Message(RdmMessage),
    /// Raw DISC_UNIQUE_BRANCH response bytes (no start code, no break).
    DiscoveryResponse(Vec<u8>),
}

/// Result of handling one request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RdmOutcome {
    /// Replies (none for broadcasts; several only for colliding discovery
    /// responses).
    pub replies: Vec<RdmReply>,
    /// Changes from SET requests.
    pub changes: Vec<RdmChange>,
}

impl RdmOutcome {
    /// The first message reply, if any.
    pub fn message(&self) -> Option<&RdmMessage> {
        self.replies.iter().find_map(|r| match r {
            RdmReply::Message(m) => Some(m),
            RdmReply::DiscoveryResponse(_) => None,
        })
    }
}

/// PIDs listed in SUPPORTED_PARAMETERS (required PIDs are not listed, as
/// per E1.20 10.4.1).
pub const SUPPORTED_PARAMETERS: &[u16] = &[
    pid::DEVICE_MODEL_DESCRIPTION,
    pid::MANUFACTURER_LABEL,
    pid::DEVICE_LABEL,
    pid::DMX_PERSONALITY,
    pid::DMX_PERSONALITY_DESCRIPTION,
];

/// A virtual RDM responder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualResponder {
    pub info: ResponderInfo,
    /// Discovery mute flag.
    pub muted: bool,
}

type Handled = Result<Vec<u8>, NackReason>;

impl VirtualResponder {
    pub fn new(info: ResponderInfo) -> Self {
        Self { info, muted: false }
    }

    pub fn uid(&self) -> Uid {
        self.info.uid
    }

    /// Handle a request. The caller has checked that the destination
    /// addresses this responder.
    pub fn handle(&mut self, req: &RdmMessage, out: &mut RdmOutcome) {
        let uid = self.info.uid;
        let broadcast = req.dest != uid;
        let reply = |out: &mut RdmOutcome, m: Option<RdmMessage>| {
            if let (false, Some(m)) = (broadcast, m) {
                out.replies.push(RdmReply::Message(m));
            }
        };
        match req.command_class {
            CommandClass::Discovery => match req.pid {
                pid::DISC_UNIQUE_BRANCH => {
                    if req.data.len() >= 12 && !self.muted {
                        let lo = Uid::from_bytes(req.data[..6].try_into().expect("6 bytes"));
                        let hi = Uid::from_bytes(req.data[6..12].try_into().expect("6 bytes"));
                        if (lo..=hi).contains(&uid) {
                            out.replies
                                .push(RdmReply::DiscoveryResponse(encode_discovery_response(uid)));
                        }
                    }
                }
                pid::DISC_MUTE | pid::DISC_UN_MUTE => {
                    self.muted = req.pid == pid::DISC_MUTE;
                    // Control field: no flags.
                    reply(out, req.ack(uid, vec![0, 0]));
                }
                _ => {}
            },
            CommandClass::Get => {
                if broadcast {
                    return; // GET to broadcast addresses is not allowed.
                }
                let r = if req.sub_device != SUB_DEVICE_ROOT {
                    Err(NackReason::SubDeviceOutOfRange)
                } else {
                    self.get(req.pid, &req.data)
                };
                reply(out, respond(req, uid, r));
            }
            CommandClass::Set => {
                let r = if req.sub_device != SUB_DEVICE_ROOT {
                    Err(NackReason::SubDeviceOutOfRange)
                } else {
                    self.set(req.pid, &req.data, &mut out.changes)
                };
                reply(out, respond(req, uid, r));
            }
            _ => {} // responses are ignored
        }
    }

    fn get(&self, p: u16, data: &[u8]) -> Handled {
        let info = &self.info;
        let no_args = |v: Vec<u8>| {
            if data.is_empty() {
                Ok(v)
            } else {
                Err(NackReason::FormatError)
            }
        };
        match p {
            pid::SUPPORTED_PARAMETERS => no_args(
                SUPPORTED_PARAMETERS
                    .iter()
                    .flat_map(|p| p.to_be_bytes())
                    .collect(),
            ),
            pid::DEVICE_INFO => no_args(info.device_info()),
            pid::DEVICE_MODEL_DESCRIPTION => no_args(put_label(&info.model)),
            pid::MANUFACTURER_LABEL => no_args(put_label(&info.manufacturer)),
            pid::DEVICE_LABEL => no_args(put_label(&info.label)),
            pid::SOFTWARE_VERSION_LABEL => no_args(put_label(&info.software_version_label)),
            pid::DMX_START_ADDRESS => {
                let a = match info.address {
                    Some(a) if info.footprint() > 0 => a.channel,
                    _ => 0xFFFF,
                };
                no_args(a.to_be_bytes().to_vec())
            }
            pid::DMX_PERSONALITY => no_args(vec![
                info.personality,
                info.personalities.len().min(255) as u8,
            ]),
            pid::DMX_PERSONALITY_DESCRIPTION => {
                let [n] = data else {
                    return Err(NackReason::FormatError);
                };
                let p = usize::from(*n)
                    .checked_sub(1)
                    .and_then(|i| info.personalities.get(i))
                    .ok_or(NackReason::DataOutOfRange)?;
                let mut v = vec![*n];
                v.extend_from_slice(&p.footprint.to_be_bytes());
                v.extend_from_slice(&put_label(&p.description));
                Ok(v)
            }
            pid::IDENTIFY_DEVICE => no_args(vec![u8::from(info.identify)]),
            _ => Err(NackReason::UnknownPid),
        }
    }

    fn set(&mut self, p: u16, data: &[u8], changes: &mut Vec<RdmChange>) -> Handled {
        let kind = match p {
            pid::DEVICE_LABEL => {
                if data.len() > 32 {
                    return Err(NackReason::FormatError);
                }
                let label = get_label(data);
                self.info.label = label.clone();
                RdmChangeKind::Label(label)
            }
            pid::DMX_START_ADDRESS => {
                let [hi, lo] = data else {
                    return Err(NackReason::FormatError);
                };
                let a = u16::from_be_bytes([*hi, *lo]);
                if !(1..=512).contains(&a) {
                    return Err(NackReason::DataOutOfRange);
                }
                if let Some(addr) = &mut self.info.address {
                    addr.channel = a;
                }
                RdmChangeKind::StartAddress(a)
            }
            pid::DMX_PERSONALITY => {
                let [n] = data else {
                    return Err(NackReason::FormatError);
                };
                let desc = usize::from(*n)
                    .checked_sub(1)
                    .and_then(|i| self.info.personalities.get(i))
                    .ok_or(NackReason::DataOutOfRange)?
                    .description
                    .clone();
                self.info.personality = *n;
                RdmChangeKind::Personality {
                    index: *n,
                    description: desc,
                }
            }
            pid::IDENTIFY_DEVICE => {
                let on = match data {
                    [0] => false,
                    [1] => true,
                    [_] => return Err(NackReason::DataOutOfRange),
                    _ => return Err(NackReason::FormatError),
                };
                self.info.identify = on;
                RdmChangeKind::Identify(on)
            }
            pid::SUPPORTED_PARAMETERS
            | pid::DEVICE_INFO
            | pid::DEVICE_MODEL_DESCRIPTION
            | pid::MANUFACTURER_LABEL
            | pid::SOFTWARE_VERSION_LABEL
            | pid::DMX_PERSONALITY_DESCRIPTION => {
                return Err(NackReason::UnsupportedCommandClass);
            }
            _ => return Err(NackReason::UnknownPid),
        };
        changes.push(RdmChange {
            uid: self.info.uid,
            tag: self.info.tag,
            universe: self.info.universe(),
            kind,
        });
        Ok(Vec::new())
    }
}

fn respond(req: &RdmMessage, uid: Uid, r: Handled) -> Option<RdmMessage> {
    match r {
        Ok(data) => req.ack(uid, data),
        Err(reason) => req.nack(uid, reason),
    }
}

/// The set of virtual responders, sorted by UID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResponderSet {
    responders: Vec<VirtualResponder>,
}

impl ResponderSet {
    pub fn new(list: Vec<ResponderInfo>) -> Self {
        let mut s = Self::default();
        s.set(list);
        s
    }

    /// Replace the responder list (e.g. after the patch changed). The mute
    /// state of UIDs that stay is kept. Duplicate UIDs: the first wins.
    pub fn set(&mut self, mut list: Vec<ResponderInfo>) {
        list.sort_by_key(|i| i.uid);
        list.dedup_by_key(|i| i.uid);
        let old = std::mem::take(&mut self.responders);
        self.responders = list
            .into_iter()
            .map(|info| {
                let muted = old
                    .binary_search_by_key(&info.uid, |r| r.info.uid)
                    .is_ok_and(|i| old[i].muted);
                VirtualResponder { info, muted }
            })
            .collect();
    }

    pub fn len(&self) -> usize {
        self.responders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.responders.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &VirtualResponder> {
        self.responders.iter()
    }

    pub fn get(&self, uid: Uid) -> Option<&VirtualResponder> {
        self.responders
            .binary_search_by_key(&uid, |r| r.info.uid)
            .ok()
            .map(|i| &self.responders[i])
    }

    /// Table of devices: sorted UIDs of the responders patched to
    /// `universe`.
    pub fn tod(&self, universe: UniverseId) -> Vec<Uid> {
        self.responders
            .iter()
            .filter(|r| r.info.universe() == Some(universe))
            .map(|r| r.info.uid)
            .collect()
    }

    /// All universes with at least one responder, sorted.
    pub fn universes(&self) -> Vec<UniverseId> {
        let mut v: Vec<_> = self
            .responders
            .iter()
            .filter_map(|r| r.info.universe())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Handle a request arriving on `universe` (`None`: reach responders on
    /// any universe, e.g. for a direct API call).
    pub fn handle(&mut self, universe: Option<UniverseId>, req: &RdmMessage) -> RdmOutcome {
        let mut out = RdmOutcome::default();
        if req.command_class.is_response() {
            return out;
        }
        for r in &mut self.responders {
            if req.dest.addresses(r.info.uid)
                && universe.is_none_or(|u| r.info.universe() == Some(u))
            {
                r.handle(req, &mut out);
            }
        }
        out
    }

    /// Decode and handle a request (with or without start code).
    pub fn handle_bytes(
        &mut self,
        universe: Option<UniverseId>,
        bytes: &[u8],
    ) -> Result<RdmOutcome, RdmError> {
        let req = RdmMessage::decode(bytes)?;
        Ok(self.handle(universe, &req))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::ResponseType;

    const CTRL: Uid = Uid::new(0x4142, 1);

    fn info(dev: u32, universe: u16, channel: u16) -> ResponderInfo {
        ResponderInfo {
            tag: dev as u128,
            personalities: vec![
                Personality::new("Basic", 8),
                Personality::new("Extended", 16),
            ],
            personality: 1,
            address: Some(DmxAddress::new(universe, channel).unwrap()),
            model: "Moving Spot".into(),
            ..ResponderInfo::new(Uid::new(0x7FF0, dev), format!("Spot {dev}"))
        }
    }

    fn set() -> ResponderSet {
        ResponderSet::new(vec![info(3, 0, 1), info(1, 0, 9), info(2, 1, 1)])
    }

    fn get(s: &mut ResponderSet, dev: u32, p: u16, data: Vec<u8>) -> RdmMessage {
        let req = RdmMessage::request(Uid::new(0x7FF0, dev), CTRL, 1, CommandClass::Get, p, data);
        s.handle(Some(UniverseId(0)), &req)
            .message()
            .cloned()
            .unwrap()
    }

    fn set_cmd(s: &mut ResponderSet, dest: Uid, p: u16, data: Vec<u8>) -> RdmOutcome {
        let req = RdmMessage::request(dest, CTRL, 2, CommandClass::Set, p, data);
        s.handle(None, &req)
    }

    #[test]
    fn tod_per_universe() {
        let s = set();
        assert_eq!(
            s.tod(UniverseId(0)),
            vec![Uid::new(0x7FF0, 1), Uid::new(0x7FF0, 3)]
        );
        assert_eq!(s.tod(UniverseId(1)), vec![Uid::new(0x7FF0, 2)]);
        assert!(s.tod(UniverseId(2)).is_empty());
        assert_eq!(s.universes(), vec![UniverseId(0), UniverseId(1)]);
    }

    #[test]
    fn device_info() {
        let mut s = set();
        let r = get(&mut s, 1, pid::DEVICE_INFO, vec![]);
        assert_eq!(r.response_type(), Some(ResponseType::Ack));
        assert_eq!(r.source, Uid::new(0x7FF0, 1));
        let di = DeviceInfo::parse(&r.data).unwrap();
        assert_eq!(di.protocol_version, 0x0100);
        assert_eq!(di.footprint, 8);
        assert_eq!(di.personality, 1);
        assert_eq!(di.personality_count, 2);
        assert_eq!(di.start_address, 9);
        assert_eq!(di.sub_device_count, 0);
        // Wrong universe: no reply.
        let req = RdmMessage::request(
            Uid::new(0x7FF0, 2),
            CTRL,
            1,
            CommandClass::Get,
            pid::DEVICE_INFO,
            vec![],
        );
        assert!(s.handle(Some(UniverseId(0)), &req).replies.is_empty());
    }

    #[test]
    fn labels_and_personalities() {
        let mut s = set();
        assert_eq!(get(&mut s, 1, pid::DEVICE_LABEL, vec![]).data, b"Spot 1");
        assert_eq!(
            get(&mut s, 1, pid::DEVICE_MODEL_DESCRIPTION, vec![]).data,
            b"Moving Spot"
        );
        assert_eq!(
            get(&mut s, 1, pid::MANUFACTURER_LABEL, vec![]).data,
            b"Beamyard"
        );
        assert!(
            get(&mut s, 1, pid::SOFTWARE_VERSION_LABEL, vec![])
                .data
                .starts_with(b"Beamyard")
        );
        assert_eq!(
            get(&mut s, 1, pid::DMX_PERSONALITY, vec![]).data,
            vec![1, 2]
        );
        let d = get(&mut s, 1, pid::DMX_PERSONALITY_DESCRIPTION, vec![2]).data;
        assert_eq!(&d[..3], &[2, 0, 16]);
        assert_eq!(&d[3..], b"Extended");
        let n = get(&mut s, 1, pid::DMX_PERSONALITY_DESCRIPTION, vec![3]);
        assert_eq!(n.nack_reason(), Some(NackReason::DataOutOfRange));
        let sp = get(&mut s, 1, pid::SUPPORTED_PARAMETERS, vec![]).data;
        assert_eq!(sp.len(), SUPPORTED_PARAMETERS.len() * 2);
        assert_eq!(
            get(&mut s, 1, 0x7777, vec![]).nack_reason(),
            Some(NackReason::UnknownPid)
        );
        assert_eq!(
            get(&mut s, 1, pid::DEVICE_INFO, vec![1]).nack_reason(),
            Some(NackReason::FormatError)
        );
    }

    #[test]
    fn set_emits_changes() {
        let mut s = set();
        let uid = Uid::new(0x7FF0, 1);
        let o = set_cmd(
            &mut s,
            uid,
            pid::DMX_START_ADDRESS,
            100u16.to_be_bytes().to_vec(),
        );
        assert_eq!(
            o.message().unwrap().command_class,
            CommandClass::SetResponse
        );
        assert_eq!(
            o.message().unwrap().response_type(),
            Some(ResponseType::Ack)
        );
        assert_eq!(
            o.changes,
            vec![RdmChange {
                uid,
                tag: 1,
                universe: Some(UniverseId(0)),
                kind: RdmChangeKind::StartAddress(100),
            }]
        );
        assert_eq!(
            get(&mut s, 1, pid::DMX_START_ADDRESS, vec![]).data,
            vec![0, 100]
        );

        let o = set_cmd(&mut s, uid, pid::DMX_START_ADDRESS, vec![0, 0]);
        assert_eq!(
            o.message().unwrap().nack_reason(),
            Some(NackReason::DataOutOfRange)
        );
        assert!(o.changes.is_empty());

        let o = set_cmd(&mut s, uid, pid::DMX_PERSONALITY, vec![2]);
        assert_eq!(
            o.changes[0].kind,
            RdmChangeKind::Personality {
                index: 2,
                description: "Extended".into()
            }
        );
        assert_eq!(
            DeviceInfo::parse(&get(&mut s, 1, pid::DEVICE_INFO, vec![]).data)
                .unwrap()
                .footprint,
            16
        );

        let o = set_cmd(&mut s, uid, pid::DEVICE_LABEL, b"New".to_vec());
        assert_eq!(o.changes[0].kind, RdmChangeKind::Label("New".into()));
        let o = set_cmd(&mut s, uid, pid::IDENTIFY_DEVICE, vec![1]);
        assert_eq!(o.changes[0].kind, RdmChangeKind::Identify(true));
        assert_eq!(get(&mut s, 1, pid::IDENTIFY_DEVICE, vec![]).data, vec![1]);
        let o = set_cmd(&mut s, uid, pid::DEVICE_INFO, vec![]);
        assert_eq!(
            o.message().unwrap().nack_reason(),
            Some(NackReason::UnsupportedCommandClass)
        );
    }

    #[test]
    fn broadcast_set_applies_without_reply() {
        let mut s = set();
        let o = set_cmd(&mut s, Uid::BROADCAST, pid::IDENTIFY_DEVICE, vec![1]);
        assert!(o.replies.is_empty());
        assert_eq!(o.changes.len(), 3);
        let req = RdmMessage::request(
            Uid::BROADCAST,
            CTRL,
            1,
            CommandClass::Get,
            pid::DEVICE_INFO,
            vec![],
        );
        assert!(s.handle(None, &req).replies.is_empty());
    }

    #[test]
    fn sub_devices_nacked() {
        let mut s = set();
        let mut req = RdmMessage::request(
            Uid::new(0x7FF0, 1),
            CTRL,
            1,
            CommandClass::Get,
            pid::DEVICE_INFO,
            vec![],
        );
        req.sub_device = 1;
        let o = s.handle(None, &req);
        assert_eq!(
            o.message().unwrap().nack_reason(),
            Some(NackReason::SubDeviceOutOfRange)
        );
    }

    #[test]
    fn discovery() {
        let mut s = set();
        let branch = |lo: Uid, hi: Uid| {
            let mut d = lo.to_bytes().to_vec();
            d.extend_from_slice(&hi.to_bytes());
            RdmMessage::request(
                Uid::BROADCAST,
                CTRL,
                0,
                CommandClass::Discovery,
                pid::DISC_UNIQUE_BRANCH,
                d,
            )
        };
        let o = s.handle(None, &branch(Uid::MIN, Uid::MAX));
        assert_eq!(o.replies.len(), 3); // collision
        let o = s.handle(None, &branch(Uid::new(0x7FF0, 2), Uid::new(0x7FF0, 2)));
        let [RdmReply::DiscoveryResponse(b)] = o.replies.as_slice() else {
            panic!("expected one discovery response");
        };
        assert_eq!(
            crate::message::decode_discovery_response(b),
            Some(Uid::new(0x7FF0, 2))
        );
        // Mute 2 -> it stops answering.
        let mute = RdmMessage::request(
            Uid::new(0x7FF0, 2),
            CTRL,
            0,
            CommandClass::Discovery,
            pid::DISC_MUTE,
            vec![],
        );
        let o = s.handle(None, &mute);
        assert_eq!(
            o.message().unwrap().command_class,
            CommandClass::DiscoveryResponse
        );
        assert_eq!(s.handle(None, &branch(Uid::MIN, Uid::MAX)).replies.len(), 2);
        // Mute state survives a responder list update.
        s.set(vec![info(2, 1, 1), info(4, 1, 20)]);
        assert!(s.get(Uid::new(0x7FF0, 2)).unwrap().muted);
        assert!(!s.get(Uid::new(0x7FF0, 4)).unwrap().muted);
        // Broadcast unmute: no reply.
        let unmute = RdmMessage::request(
            Uid::BROADCAST,
            CTRL,
            0,
            CommandClass::Discovery,
            pid::DISC_UN_MUTE,
            vec![],
        );
        assert!(s.handle(None, &unmute).replies.is_empty());
        assert!(s.iter().all(|r| !r.muted));
    }

    #[test]
    fn unpatched_reports_no_address() {
        let mut i = info(9, 0, 1);
        i.address = None;
        let mut s = ResponderSet::new(vec![i]);
        assert!(s.tod(UniverseId(0)).is_empty());
        let req = RdmMessage::request(
            Uid::new(0x7FF0, 9),
            CTRL,
            1,
            CommandClass::Get,
            pid::DMX_START_ADDRESS,
            vec![],
        );
        assert_eq!(
            s.handle(None, &req).message().unwrap().data,
            vec![0xFF, 0xFF]
        );
    }
}
