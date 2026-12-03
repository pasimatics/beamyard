//! WebSocket client for the live control protocol (`by_core::control`) and a
//! small in-process app double for tests.

use anyhow::{Context, anyhow, bail};
use by_core::control::{
    ControlEvent, ControlMessage, ControlMethod, ControlRequest, ControlResult, ControlState,
};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<ControlMessage>>>>;

/// Client connection to the running app.
#[derive(Debug, Clone)]
pub struct ControlClient {
    url: String,
    next_id: Arc<AtomicU64>,
    tx: mpsc::UnboundedSender<String>,
    pending: Pending,
    events: broadcast::Sender<ControlEvent>,
    timeout: Duration,
}

impl ControlClient {
    /// Connects to `url` (e.g. `ws://127.0.0.1:7800/control`).
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let (ws, _) = tokio_tungstenite::connect_async(url)
            .await
            .with_context(|| format!("cannot connect to Beamyard at {url} (is the app running with remote control enabled?)"))?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let pending: Pending = Arc::default();
        let (events, _) = broadcast::channel(64);

        tokio::spawn(async move {
            while let Some(text) = rx.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        });
        let p = pending.clone();
        let ev = events.clone();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Ok(text) = msg.to_text() else { continue };
                if text.is_empty() {
                    continue;
                }
                match serde_json::from_str::<ControlMessage>(text) {
                    Ok(ControlMessage::Response(r)) => {
                        if let Some(waiter) = p.lock().await.remove(&r.id) {
                            let _ = waiter.send(ControlMessage::Response(r));
                        }
                    }
                    Ok(ControlMessage::Event(e)) => {
                        tracing::debug!(?e, "control event");
                        let _ = ev.send(e);
                    }
                    Err(e) => tracing::warn!("invalid control message: {e}: {text}"),
                }
            }
            // Connection closed: fail all waiters.
            p.lock().await.clear();
        });
        Ok(Self {
            url: url.to_string(),
            next_id: Arc::new(AtomicU64::new(1)),
            tx,
            pending,
            events,
            timeout: Duration::from_secs(10),
        })
    }

    /// The endpoint URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Subscribes to scene change events.
    pub fn events(&self) -> broadcast::Receiver<ControlEvent> {
        self.events.subscribe()
    }

    /// Sends a request and waits for its response.
    pub async fn request(&self, method: ControlMethod) -> anyhow::Result<ControlResult> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let text = serde_json::to_string(&ControlRequest { id, method })?;
        if self.tx.send(text).is_err() {
            self.pending.lock().await.remove(&id);
            bail!("connection to {} is closed", self.url);
        }
        let msg = tokio::time::timeout(self.timeout, rx)
            .await
            .map_err(|_| anyhow!("no answer from {} within {:?}", self.url, self.timeout))?
            .map_err(|_| anyhow!("connection to {} closed", self.url))?;
        match msg {
            ControlMessage::Response(r) => r.into_result().map_err(|e| anyhow!("app error: {e}")),
            ControlMessage::Event(_) => bail!("unexpected event"),
        }
    }
}

/// A minimal app double: serves the control protocol on `addr` using
/// [`ControlState`]. Hello and SaveProject are answered by the mock itself.
/// Returns the bound address (use port 0 for an ephemeral port).
pub async fn spawn_mock_app(addr: &str) -> anyhow::Result<(SocketAddr, Arc<Mutex<ControlState>>)> {
    let listener = TcpListener::bind(addr).await?;
    let local = listener.local_addr()?;
    let state = Arc::new(Mutex::new(ControlState::default()));
    let (events, _) = broadcast::channel::<String>(64);
    let st = state.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let st = st.clone();
            let events = events.clone();
            tokio::spawn(async move {
                let Ok(ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                let (mut sink, mut stream) = ws.split();
                let mut ev_rx = events.subscribe();
                loop {
                    tokio::select! {
                        msg = stream.next() => {
                            let Some(Ok(msg)) = msg else { break };
                            let Ok(text) = msg.to_text() else { continue };
                            let reply = match serde_json::from_str::<ControlRequest>(text) {
                                Ok(req) => {
                                    use by_core::control::{ControlResponse, ControlResult as R};
                                    match &req.method {
                                        ControlMethod::Hello => ControlResponse::ok(req.id, R::Info {
                                            app: "beamyard-mock".into(),
                                            version: env!("CARGO_PKG_VERSION").into(),
                                            protocol: by_core::control::CONTROL_PROTOCOL_VERSION,
                                        }),
                                        ControlMethod::SaveProject { path } => ControlResponse::ok(req.id, R::Saved {
                                            path: path.clone().unwrap_or_else(|| "mock.byard".into()),
                                        }),
                                        _ => {
                                            let (resp, ev) = st.lock().await.handle(req);
                                            if let Some(ev) = ev {
                                                let _ = events.send(serde_json::to_string(&ev).expect("serializes"));
                                            }
                                            resp
                                        }
                                    }
                                }
                                Err(e) => by_core::control::ControlResponse::err(0, by_core::control::ControlError::new(
                                    by_core::control::ControlErrorCode::InvalidRequest, e.to_string())),
                            };
                            let text = serde_json::to_string(&reply).expect("serializes");
                            if sink.send(Message::text(text)).await.is_err() { break; }
                        }
                        ev = ev_rx.recv() => {
                            let Ok(ev) = ev else { continue };
                            if sink.send(Message::text(ev)).await.is_err() { break; }
                        }
                    }
                }
            });
        }
    });
    Ok((local, state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::{ObjectKind, SceneCommand, SceneObject, Transform};

    #[tokio::test]
    async fn client_talks_to_mock() {
        let (addr, state) = spawn_mock_app("127.0.0.1:0").await.unwrap();
        let c = ControlClient::connect(&format!("ws://{addr}/control"))
            .await
            .unwrap();
        let mut events = c.events();
        assert!(matches!(
            c.request(ControlMethod::Hello).await.unwrap(),
            ControlResult::Info { .. }
        ));
        let object = SceneObject {
            id: by_core::ObjectId::new(),
            name: "g".into(),
            kind: ObjectKind::Group,
            transform: Transform::default(),
            parent: None,
        };
        let r = c
            .request(ControlMethod::Execute {
                command: SceneCommand::Add { object },
            })
            .await
            .unwrap();
        assert_eq!(r, ControlResult::Applied { revision: 1 });
        let ev = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(ev, ControlEvent::SceneChanged { revision: 1, .. }));
        assert_eq!(state.lock().await.scene.objects.len(), 1);
        let err = c
            .request(ControlMethod::Execute {
                command: SceneCommand::Remove {
                    id: by_core::ObjectId::new(),
                },
            })
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not found"), "{err}");
        assert!(
            ControlClient::connect("ws://127.0.0.1:1/control")
                .await
                .is_err()
        );
    }
}
