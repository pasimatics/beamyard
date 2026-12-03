//! Native loopback tests: Art-Net sender -> receiver -> DmxStore, and
//! ArtPoll -> ArtPollReply.
#![cfg(not(target_arch = "wasm32"))]

use by_artnet::{ArtNetReceiver, ArtNetScanner, ArtNetSender, NodeInfo, ReceiverConfig};
use by_core::UniverseId;
use by_dmx::DmxStore;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn receiver(config: ReceiverConfig) -> (ArtNetReceiver, DmxStore) {
    let store = DmxStore::new();
    let rx = ArtNetReceiver::start(
        ReceiverConfig {
            bind_ip: LOCAL,
            port: 0,
            ..config
        },
        store.clone(),
    )
    .expect("bind receiver");
    (rx, store)
}

#[test]
fn artdmx_reaches_store() {
    let (rx, store) = receiver(ReceiverConfig::default());
    let mut tx = ArtNetSender::new(SocketAddrV4::new(LOCAL, 0)).unwrap();
    let u = UniverseId::from_artnet(1, 2, 3);
    tx.send_dmx(rx.local_addr(), u, &[10, 20, 30, 40]).unwrap();
    assert!(wait_for(|| store.snapshot(u).is_some_and(|s| s[3] == 40)));
    let snap = store.snapshot(u).unwrap();
    assert_eq!(&snap[..5], &[10, 20, 30, 40, 0]);
    assert_eq!(rx.stats().dmx, 1);
}

#[test]
fn artsync_holds_data_until_sync() {
    let (rx, store) = receiver(ReceiverConfig::default());
    let mut tx = ArtNetSender::new(SocketAddrV4::new(LOCAL, 0)).unwrap();
    let u = UniverseId(7);
    tx.send_sync(rx.local_addr()).unwrap();
    assert!(wait_for(|| rx.stats().syncs == 1));
    tx.send_dmx(rx.local_addr(), u, &[255, 1]).unwrap();
    assert!(wait_for(|| rx.stats().dmx == 1));
    assert!(store.snapshot(u).is_none(), "data must wait for ArtSync");
    tx.send_sync(rx.local_addr()).unwrap();
    assert!(wait_for(|| store.snapshot(u).is_some_and(|s| s[0] == 255)));
}

#[test]
fn sync_ignored_when_disabled() {
    let (rx, store) = receiver(ReceiverConfig {
        honor_sync: false,
        ..Default::default()
    });
    let mut tx = ArtNetSender::new(SocketAddrV4::new(LOCAL, 0)).unwrap();
    tx.send_sync(rx.local_addr()).unwrap();
    tx.send_dmx(rx.local_addr(), UniverseId(1), &[5, 5])
        .unwrap();
    assert!(wait_for(|| store.snapshot(UniverseId(1)).is_some()));
}

#[test]
fn artpoll_gets_paged_replies() {
    let ports: Vec<UniverseId> = (0..6).map(UniverseId).collect();
    let (rx, _store) = receiver(ReceiverConfig {
        node: NodeInfo {
            short_name: "Beamyard".into(),
            long_name: "Beamyard test node".into(),
            ports: ports.clone(),
            ..Default::default()
        },
        ..Default::default()
    });
    let scanner = ArtNetScanner::new(SocketAddrV4::new(LOCAL, 0)).unwrap();
    let mut nodes = Vec::new();
    // Retry a few times instead of relying on a single timing window.
    for _ in 0..5 {
        nodes = scanner
            .scan(rx.local_addr(), Duration::from_millis(300))
            .unwrap();
        if nodes.first().is_some_and(|n| n.pages.len() == 2) {
            break;
        }
    }
    assert_eq!(nodes.len(), 1);
    let node = &nodes[0];
    assert_eq!(node.short_name(), "Beamyard");
    assert_eq!(node.long_name(), "Beamyard test node");
    assert_eq!(node.ip(), LOCAL);
    assert_eq!(node.pages.len(), 2);
    assert_eq!(node.output_universes(), ports);
    assert!(rx.stats().polls >= 1);
}

#[test]
fn receiver_stops_on_drop() {
    let (rx, _store) = receiver(ReceiverConfig::default());
    let addr = rx.local_addr();
    let t = Instant::now();
    drop(rx);
    assert!(t.elapsed() < Duration::from_secs(2));
    // Port is free again (no SO_REUSE needed for a plain bind on the same
    // port after the receiver is gone).
    let _ = std::net::UdpSocket::bind(addr).expect("port released");
}
