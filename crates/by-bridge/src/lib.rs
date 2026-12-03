//! Beamyard bridge: Art-Net/sACN in, WebSocket out.
//!
//! The binary (`by-bridge`) receives DMX into a [`DmxStore`] (see
//! `main.rs`). This library part serves:
//! - `GET /dmx` – WebSocket. On connect the client receives the full state
//!   of all universes, then frames with changed universes at up to the
//!   configured rate (default 44 Hz). All messages are binary frames in the
//!   [`by_dmx::wire`] format. Messages from the client are ignored.
//! - `GET /api/universes` – JSON `{"generation":N,"universes":[0,1,...]}`.
//! - everything else – static files from the web directory.

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use by_dmx::{DmxStore, wire};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tower_http::services::ServeDir;

/// Default WebSocket update rate (DMX refresh rate).
pub const DEFAULT_RATE_HZ: f64 = 44.0;

/// Shared state of the HTTP/WebSocket server.
#[derive(Clone)]
pub struct BridgeState {
    store: DmxStore,
    frames: broadcast::Sender<Bytes>,
}

impl BridgeState {
    /// The store the bridge publishes.
    pub fn store(&self) -> &DmxStore {
        &self.store
    }

    /// Full state of all universes as one wire frame.
    pub fn full_frame(&self) -> Bytes {
        Bytes::from(wire::encode_store(&self.store, &self.store.universes()))
    }
}

/// Start the broadcaster task: polls the store at `rate_hz` and publishes a
/// wire frame with all universes changed since the last tick.
///
/// Must be called inside a tokio runtime.
pub fn start(store: DmxStore, rate_hz: f64) -> (BridgeState, JoinHandle<()>) {
    let (frames, _) = broadcast::channel(64);
    let state = BridgeState {
        store: store.clone(),
        frames: frames.clone(),
    };
    let period = Duration::from_secs_f64(1.0 / rate_hz.clamp(1.0, 1000.0));
    let task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(period);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut generation = store.generation();
        loop {
            interval.tick().await;
            let (changed, g) = store.changed_since(generation);
            generation = g;
            if changed.is_empty() || frames.receiver_count() == 0 {
                continue;
            }
            let frame = wire::encode_store(&store, &changed);
            let _ = frames.send(Bytes::from(frame));
        }
    });
    (state, task)
}

/// Build the axum router.
pub fn router(state: BridgeState, web_dir: impl Into<PathBuf>) -> Router {
    Router::new()
        .route("/dmx", get(ws_handler))
        .route("/api/universes", get(universes_handler))
        .fallback_service(ServeDir::new(web_dir.into()))
        .with_state(Arc::new(state))
}

async fn universes_handler(State(state): State<Arc<BridgeState>>) -> impl IntoResponse {
    let list: Vec<String> = state
        .store
        .universes()
        .iter()
        .map(|u| u.0.to_string())
        .collect();
    let body = format!(
        "{{\"generation\":{},\"universes\":[{}]}}",
        state.store.generation(),
        list.join(",")
    );
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        body,
    )
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<BridgeState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| client(socket, state))
}

async fn client(mut socket: WebSocket, state: Arc<BridgeState>) {
    // Subscribe before taking the full snapshot so no change is lost.
    let mut rx = state.frames.subscribe();
    if socket
        .send(Message::Binary(state.full_frame()))
        .await
        .is_err()
    {
        return;
    }
    tracing::debug!("WebSocket client connected");
    loop {
        tokio::select! {
            frame = rx.recv() => {
                let frame = match frame {
                    Ok(f) => f,
                    // Client too slow: resynchronise with the full state.
                    Err(broadcast::error::RecvError::Lagged(_)) => state.full_frame(),
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if socket.send(Message::Binary(frame)).await.is_err() {
                    break;
                }
            }
            msg = socket.recv() => match msg {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                Some(Ok(_)) => {}
            }
        }
    }
    tracing::debug!("WebSocket client disconnected");
}
