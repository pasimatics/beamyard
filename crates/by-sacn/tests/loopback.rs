//! Native loopback tests: sACN sender -> receiver -> DmxStore.
#![cfg(not(target_arch = "wasm32"))]

use by_core::UniverseId;
use by_dmx::{DmxStore, SourceId};
use by_sacn::packet::{DataPacket, OPT_PREVIEW};
use by_sacn::{ReceiverConfig, SacnReceiver, SacnSender};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

fn wait_for(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn unicast_receiver() -> (SacnReceiver, DmxStore) {
    let store = DmxStore::new();
    let rx = SacnReceiver::start(
        ReceiverConfig {
            bind_ip: LOCAL,
            port: 0,
            discovery: false,
            ..Default::default()
        },
        store.clone(),
    )
    .expect("bind receiver");
    (rx, store)
}

fn sender(cid: u8) -> SacnSender {
    SacnSender::new(SocketAddrV4::new(LOCAL, 0), [cid; 16], "test").unwrap()
}

fn raw(cid: u8, universe: u16, seq: u8, options: u8, data: &[u8]) -> Vec<u8> {
    DataPacket {
        cid: [cid; 16],
        source_name: "raw".into(),
        priority: 100,
        sync_address: 0,
        sequence: seq,
        options,
        universe,
        start_code: 0,
        data,
    }
    .encode()
}

#[test]
fn unicast_data_reaches_store() {
    let (rx, store) = unicast_receiver();
    let mut tx = sender(1);
    let target = Some(rx.local_addr());
    // sACN universe 1 -> UniverseId(0)
    tx.send(UniverseId(0), &[1, 2, 3], 100, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(UniverseId(0))
        .is_some_and(|s| s[2] == 3)));
    let st = store.stats(UniverseId(0)).unwrap();
    assert_eq!(st.last_source, Some(SourceId::Sacn([1; 16])));
    assert_eq!(st.sources[0].priority, 100);
}

#[test]
fn priority_merge_and_stream_termination() {
    let (rx, store) = unicast_receiver();
    let target = Some(rx.local_addr());
    let u = UniverseId(4);
    let mut low = sender(1);
    let mut high = sender(2);
    low.send(u, &[10, 10], 100, target).unwrap();
    high.send(u, &[200, 0], 150, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(u)
        .is_some_and(|s| s[0] == 200)));
    assert_eq!(store.snapshot(u).unwrap()[1], 0);
    high.terminate(u, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(u)
        .is_some_and(|s| s[0] == 10 && s[1] == 10)));
    assert!(rx.stats().terminated >= 1);
}

#[test]
fn out_of_sequence_and_preview_dropped() {
    let (rx, store) = unicast_receiver();
    let sock = UdpSocket::bind((LOCAL, 0)).unwrap();
    let to = rx.local_addr();
    sock.send_to(&raw(7, 1, 50, 0, &[1]), to).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(UniverseId(0))
        .is_some_and(|s| s[0] == 1)));
    // Older sequence: rejected.
    sock.send_to(&raw(7, 1, 45, 0, &[2]), to).unwrap();
    assert!(wait_for(Duration::from_secs(5), || rx
        .stats()
        .out_of_sequence
        == 1));
    // Preview data: ignored.
    sock.send_to(&raw(7, 1, 51, OPT_PREVIEW, &[3]), to).unwrap();
    assert!(wait_for(Duration::from_secs(5), || rx.stats().ignored == 1));
    // Next valid packet applies.
    sock.send_to(&raw(7, 1, 52, 0, &[4]), to).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(UniverseId(0))
        .is_some_and(|s| s[0] == 4)));
}

#[test]
fn discovery_tracks_sources() {
    let store = DmxStore::new();
    let rx = SacnReceiver::start(
        ReceiverConfig {
            bind_ip: LOCAL,
            port: 0,
            discovery: false, // unicast discovery packets are still parsed
            ..Default::default()
        },
        store,
    )
    .unwrap();
    let tx = sender(9);
    tx.send_discovery(&[UniverseId(0), UniverseId(9)], Some(rx.local_addr()))
        .unwrap();
    assert!(wait_for(Duration::from_secs(5), || !rx
        .discovered_sources()
        .is_empty()));
    let s = &rx.discovered_sources()[0];
    assert_eq!(s.cid, [9; 16]);
    assert_eq!(s.universes, vec![UniverseId(0), UniverseId(9)]);
}

/// Multicast needs a multicast-capable interface; sandboxes often have
/// none. The test is skipped (passes with a note) if the join fails or
/// nothing arrives.
#[test]
fn multicast_join_and_leave() {
    let store = DmxStore::new();
    let u = UniverseId(41);
    // Pick a random port so parallel test runs don't interfere.
    let port = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let rx = match SacnReceiver::start(
        ReceiverConfig {
            port,
            interface: LOCAL,
            discovery: false,
            ..Default::default()
        },
        store.clone(),
    ) {
        Ok(rx) => rx,
        Err(e) => {
            eprintln!("skipping multicast test: {e}");
            return;
        }
    };
    if let Err(e) = rx.join(u) {
        eprintln!("skipping multicast test: join failed: {e}");
        return;
    }
    assert_eq!(rx.joined(), vec![u]);
    let mut tx = sender(3);
    tx.port = port;
    let mut got = false;
    for _ in 0..20 {
        if tx.send(u, &[77], 100, None).is_err() {
            break;
        }
        if wait_for(Duration::from_millis(100), || {
            store.snapshot(u).is_some_and(|s| s[0] == 77)
        }) {
            got = true;
            break;
        }
    }
    if !got {
        eprintln!("skipping multicast test: no multicast delivery on loopback");
        return;
    }
    rx.leave(u).unwrap();
    assert!(rx.joined().is_empty());
}

#[test]
fn synchronization_holds_data_until_sync() {
    let (rx, store) = unicast_receiver();
    let target = Some(rx.local_addr());
    let mut tx = sender(5);
    let u = UniverseId(10);
    // Before any sync packet was seen, synchronized data applies directly.
    tx.send_synchronized(u, &[1], 100, 999, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(u)
        .is_some_and(|s| s[0] == 1)));
    // Once syncs arrive, data is held until the next sync.
    tx.send_sync(999, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || rx.stats().syncs == 1));
    tx.send_synchronized(u, &[2], 100, 999, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || rx.stats().data == 2));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(store.snapshot(u).unwrap()[0], 1, "held until sync");
    // A sync for another address does not release it.
    tx.send_sync(998, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || rx.stats().syncs == 2));
    assert_eq!(store.snapshot(u).unwrap()[0], 1);
    tx.send_sync(999, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(u)
        .is_some_and(|s| s[0] == 2)));
    // Unsynchronized data is never held.
    tx.send(u, &[3], 100, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(u)
        .is_some_and(|s| s[0] == 3)));
}

#[test]
fn synchronization_can_be_disabled() {
    let store = DmxStore::new();
    let rx = SacnReceiver::start(
        ReceiverConfig {
            bind_ip: LOCAL,
            port: 0,
            discovery: false,
            synchronization: false,
            ..Default::default()
        },
        store.clone(),
    )
    .unwrap();
    let target = Some(rx.local_addr());
    let mut tx = sender(6);
    tx.send_sync(7, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || rx.stats().syncs == 1));
    tx.send_synchronized(UniverseId(0), &[9], 100, 7, target)
        .unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(UniverseId(0))
        .is_some_and(|s| s[0] == 9)));
}

#[test]
fn per_slot_priority_merges_per_slot() {
    let (rx, store) = unicast_receiver();
    let target = Some(rx.local_addr());
    let u = UniverseId(3);
    let mut a = sender(1);
    let mut b = sender(2);
    a.send(u, &[10, 10, 10], 100, target).unwrap();
    b.send(u, &[50, 50, 50], 100, target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(u)
        .is_some_and(|s| s[..3] == [50, 50, 50])));
    // A takes slot 1 with priority 150, gives up slot 3.
    a.send_slot_priorities(u, &[150, 100, 0], target).unwrap();
    assert!(wait_for(Duration::from_secs(5), || store
        .snapshot(u)
        .is_some_and(|s| s[..3] == [10, 50, 50])));
    assert_eq!(rx.stats().slot_priorities, 1);
}
