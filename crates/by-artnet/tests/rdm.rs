//! Native loopback tests: RDM over Art-Net (TOD, GET, SET), ArtAddress and
//! unsolicited ArtPollReplies.
#![cfg(not(target_arch = "wasm32"))]

use by_artnet::{
    ArtAddress, ArtNetPacket, ArtNetReceiver, ArtPoll, ArtRdm, ArtTodControl, ArtTodData,
    ArtTodRequest, NodeInfo, RdmHandler, ReceiverConfig,
};
use by_core::{DmxAddress, UniverseId};
use by_dmx::DmxStore;
use by_rdm::{
    CommandClass, DeviceInfo, Personality, RdmChangeKind, RdmMessage, ResponderInfo, Uid, pid,
};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const CTRL: Uid = Uid::new(0x4142, 0x0000_0001);

fn responder(dev: u32, universe: u16, channel: u16) -> ResponderInfo {
    ResponderInfo {
        tag: u128::from(dev),
        personalities: vec![
            Personality::new("Basic", 8),
            Personality::new("Extended", 16),
        ],
        personality: 1,
        address: Some(DmxAddress::new(universe, channel).unwrap()),
        ..ResponderInfo::new(Uid::new(0x7FF0, dev), format!("Fixture {dev}"))
    }
}

fn start(rdm: RdmHandler) -> ArtNetReceiver {
    ArtNetReceiver::start(
        ReceiverConfig {
            bind_ip: LOCAL,
            port: 0,
            rdm: Some(rdm),
            node: NodeInfo {
                ports: vec![UniverseId(0), UniverseId(1)],
                ..Default::default()
            },
            ..Default::default()
        },
        DmxStore::new(),
    )
    .expect("bind receiver")
}

fn controller() -> UdpSocket {
    let s = UdpSocket::bind((LOCAL, 0)).unwrap();
    s.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    s
}

/// Receive packets until `pick` returns something (or 5 s pass).
fn recv_until<T>(s: &UdpSocket, mut pick: impl FnMut(ArtNetPacket<'_>) -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buf = [0u8; 1500];
    while Instant::now() < deadline {
        if let Ok((n, _)) = s.recv_from(&mut buf)
            && let Ok(p) = ArtNetPacket::decode(&buf[..n])
            && let Some(t) = pick(p)
        {
            return Some(t);
        }
    }
    None
}

fn rdm_request(to: SocketAddr, s: &UdpSocket, universe: u16, msg: &RdmMessage) -> RdmMessage {
    let req = ArtRdm {
        rdm_version: 1,
        net: (universe >> 8) as u8,
        address: universe as u8,
        rdm: msg.encode_without_start_code(),
        ..Default::default()
    };
    s.send_to(&req.encode(), to).unwrap();
    recv_until(s, |p| match p {
        ArtNetPacket::Rdm(r) => {
            assert_eq!(r.universe(), UniverseId(universe));
            Some(RdmMessage::decode(&r.rdm).expect("valid RDM response"))
        }
        _ => None,
    })
    .expect("ArtRdm response")
}

#[test]
fn tod_request_returns_uids() {
    let rx = start(RdmHandler::new(vec![
        responder(2, 0, 1),
        responder(1, 0, 20),
        responder(3, 1, 1),
    ]));
    let s = controller();
    let req = ArtTodRequest {
        net: 0,
        command: 0,
        addresses: vec![0, 1],
    };
    s.send_to(&req.encode(), rx.local_addr()).unwrap();
    let mut got: Vec<ArtTodData> = Vec::new();
    recv_until(&s, |p| {
        if let ArtNetPacket::TodData(d) = p {
            got.push(d);
        }
        (got.len() == 2).then_some(())
    })
    .expect("two ArtTodData");
    got.sort_by_key(|d| d.address);
    assert_eq!(got[0].universe(), UniverseId(0));
    assert_eq!(got[0].uid_total, 2);
    assert_eq!(
        got[0].uids,
        vec![
            Uid::new(0x7FF0, 1).to_bytes(),
            Uid::new(0x7FF0, 2).to_bytes()
        ]
    );
    assert_eq!((got[0].bind_index, got[0].port), (1, 1));
    assert_eq!(got[1].uids, vec![Uid::new(0x7FF0, 3).to_bytes()]);
    assert_eq!(got[1].port, 2);

    // TodControl flush answers with the TOD as well.
    let ctl = ArtTodControl {
        net: 0,
        command: ArtTodControl::ATC_FLUSH,
        address: 1,
    };
    s.send_to(&ctl.encode(), rx.local_addr()).unwrap();
    let d = recv_until(&s, |p| match p {
        ArtNetPacket::TodData(d) => Some(d),
        _ => None,
    })
    .unwrap();
    assert_eq!(d.uid_total, 1);
    assert!(rx.stats().rdm >= 2);
}

#[test]
fn get_device_info() {
    let rx = start(RdmHandler::new(vec![responder(1, 1, 100)]));
    let s = controller();
    let get = RdmMessage::request(
        Uid::new(0x7FF0, 1),
        CTRL,
        42,
        CommandClass::Get,
        pid::DEVICE_INFO,
        vec![],
    );
    let resp = rdm_request(rx.local_addr(), &s, 1, &get);
    assert_eq!(resp.command_class, CommandClass::GetResponse);
    assert_eq!(resp.transaction, 42);
    assert_eq!(resp.source, Uid::new(0x7FF0, 1));
    assert_eq!(resp.dest, CTRL);
    let info = DeviceInfo::parse(&resp.data).unwrap();
    assert_eq!(info.footprint, 8);
    assert_eq!(info.start_address, 100);
    assert_eq!(info.personality_count, 2);

    let label = RdmMessage::request(
        Uid::new(0x7FF0, 1),
        CTRL,
        43,
        CommandClass::Get,
        pid::DEVICE_LABEL,
        vec![],
    );
    assert_eq!(
        rdm_request(rx.local_addr(), &s, 1, &label).data,
        b"Fixture 1"
    );
}

#[test]
fn set_start_address_emits_change() {
    let handler = RdmHandler::new(vec![responder(7, 0, 1)]);
    let rx = start(handler.clone());
    let s = controller();
    let set = RdmMessage::request(
        Uid::new(0x7FF0, 7),
        CTRL,
        1,
        CommandClass::Set,
        pid::DMX_START_ADDRESS,
        300u16.to_be_bytes().to_vec(),
    );
    let resp = rdm_request(rx.local_addr(), &s, 0, &set);
    assert_eq!(resp.command_class, CommandClass::SetResponse);
    assert_eq!(resp.response_type(), Some(by_rdm::ResponseType::Ack));
    let changes = handler.take_changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].tag, 7);
    assert_eq!(changes[0].universe, Some(UniverseId(0)));
    assert_eq!(changes[0].kind, RdmChangeKind::StartAddress(300));
    // The responder reflects the new address right away.
    assert_eq!(
        rx.rdm().unwrap().tod(UniverseId(0)),
        vec![Uid::new(0x7FF0, 7)]
    );
    let get = RdmMessage::request(
        Uid::new(0x7FF0, 7),
        CTRL,
        2,
        CommandClass::Get,
        pid::DMX_START_ADDRESS,
        vec![],
    );
    assert_eq!(rdm_request(rx.local_addr(), &s, 0, &get).data, vec![1, 44]);
}

#[test]
fn art_address_reprograms_node_and_replies() {
    let rx = start(RdmHandler::default());
    let s = controller();
    let a = ArtAddress {
        net_switch: 0x7F,
        bind_index: 1,
        short_name: "Stage Left".into(),
        long_name: "Beamyard stage left".into(),
        sw_in: [0x7F; 4],
        sw_out: [0x83, 0x7F, 0x7F, 0x7F],
        sub_switch: 0x7F,
        ..Default::default()
    };
    s.send_to(&a.encode(), rx.local_addr()).unwrap();
    let reply = recv_until(&s, |p| match p {
        ArtNetPacket::PollReply(r) => Some(r),
        _ => None,
    })
    .expect("ArtPollReply after ArtAddress");
    assert_eq!(reply.short_name, "Stage Left");
    assert_eq!(reply.output_universes(), vec![UniverseId(1), UniverseId(3)]);
    assert_ne!(reply.status1 & by_artnet::ArtPollReply::STATUS1_RDM, 0);
    let node = rx.node_info();
    assert_eq!(node.long_name, "Beamyard stage left");
    assert_eq!(rx.stats().addresses, 1);
}

#[test]
fn unsolicited_replies_on_change() {
    let handler = RdmHandler::new(vec![responder(1, 0, 1)]);
    let rx = start(handler.clone());
    let s = controller();
    let poll = ArtPoll {
        flags: ArtPoll::FLAG_REPLY_ON_CHANGE,
        ..Default::default()
    };
    s.send_to(&poll.encode(), rx.local_addr()).unwrap();
    recv_until(&s, |p| {
        matches!(p, ArtNetPacket::PollReply(_)).then_some(())
    })
    .expect("solicited reply");
    // Drain the remaining solicited pages.
    std::thread::sleep(Duration::from_millis(100));
    let mut buf = [0u8; 1500];
    while s.recv_from(&mut buf).is_ok() {}

    rx.set_node_info(NodeInfo {
        short_name: "Changed".into(),
        ports: vec![UniverseId(0), UniverseId(1)],
        ..Default::default()
    });
    let r = recv_until(&s, |p| match p {
        ArtNetPacket::PollReply(r) => Some(r),
        _ => None,
    })
    .expect("unsolicited ArtPollReply");
    assert_eq!(r.short_name, "Changed");

    // Patch change -> unsolicited ArtTodData for the changed universe.
    handler.set_responders(vec![responder(1, 0, 1), responder(2, 0, 50)]);
    let d = recv_until(&s, |p| match p {
        ArtNetPacket::TodData(d) => Some(d),
        _ => None,
    })
    .expect("unsolicited ArtTodData");
    assert_eq!(d.universe(), UniverseId(0));
    assert_eq!(d.uid_total, 2);
}
