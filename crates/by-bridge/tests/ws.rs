//! WebSocket test: connect, receive full state, then an update frame.

use by_core::UniverseId;
use by_dmx::{DmxStore, SourceId, wire};
use futures_util::StreamExt;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

async fn next_binary<S>(ws: &mut S) -> Vec<u8>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timeout")
            .expect("stream ended")
            .expect("ws error");
        if let Message::Binary(b) = msg {
            return b.to_vec();
        }
    }
}

#[tokio::test]
async fn websocket_full_state_then_updates() {
    let store = DmxStore::new();
    store.submit(SourceId::Local(0), UniverseId(3), &[1, 2, 3], 100);

    let (state, _task) = by_bridge::start(store.clone(), 100.0);
    let dir = std::env::temp_dir();
    let app = by_bridge::router(state, dir);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/dmx"))
        .await
        .unwrap();

    // Full state first.
    let frame = next_binary(&mut ws).await;
    let entries = wire::decode_frame(&frame).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].universe, UniverseId(3));
    assert_eq!(entries[0].data, &[1, 2, 3]);

    // Then only changed universes.
    store.submit(SourceId::Local(0), UniverseId(9), &[0, 255], 100);
    let frame = next_binary(&mut ws).await;
    let entries = wire::decode_frame(&frame).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].universe, UniverseId(9));
    assert_eq!(entries[0].to_array()[1], 255);
}

#[tokio::test]
async fn universes_endpoint() {
    let store = DmxStore::new();
    store.submit(SourceId::Local(0), UniverseId(1), &[1], 100);
    let (state, _task) = by_bridge::start(store, 44.0);
    let app = by_bridge::router(state, std::env::temp_dir());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(b"GET /api/universes HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).await.unwrap();
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(resp.contains("\"universes\":[1]"), "{resp}");
}
