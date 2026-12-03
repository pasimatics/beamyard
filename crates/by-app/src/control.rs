//! Live control server (native only): `ws://127.0.0.1:7800/control`.
//!
//! Speaks the protocol from `by_core::control` (see `docs/mcp.md`). Socket
//! handling runs on plain threads (sync `tungstenite`); requests are
//! forwarded to a Bevy system that applies them to the [`SceneResource`]
//! and [`EditorHistory`] via `by_core::control::ControlState`, so control
//! clients and the editor UI share one scene and one undo history.
//! Every scene change — from any client or the UI — is broadcast as a
//! `scene_changed` event.

use crate::EditorHistory;
use crate::project::{ProjectState, RecentFiles};
use bevy::prelude::*;
use by_core::control::{
    CONTROL_PROTOCOL_VERSION, ControlError, ControlErrorCode, ControlEvent, ControlMethod,
    ControlRequest, ControlResponse, ControlResult, ControlState,
};
use by_render::SceneResource;
use by_render::gizmo::TransformGizmo;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tungstenite::Message;

/// Default listen address.
pub const DEFAULT_ADDR: &str = "127.0.0.1:7800";

/// Starts the control server (address from `BEAMYARD_CONTROL`, `off` disables it).
pub struct ControlPlugin;

impl Plugin for ControlPlugin {
    fn build(&self, app: &mut App) {
        let addr = std::env::var("BEAMYARD_CONTROL").unwrap_or_else(|_| DEFAULT_ADDR.into());
        if addr == "off" {
            return;
        }
        let (tx, rx) = channel();
        let clients: Clients = Arc::default();
        match TcpListener::bind(&addr) {
            Ok(listener) => {
                info!("control server listening on ws://{addr}/control");
                let clients2 = clients.clone();
                let spawned = std::thread::Builder::new()
                    .name("control-accept".into())
                    .spawn(move || accept_loop(listener, tx, clients2));
                if let Err(e) = spawned {
                    warn!("control server thread failed: {e}");
                    return;
                }
            }
            Err(e) => {
                warn!("control server could not bind {addr}: {e}");
                return;
            }
        }
        app.insert_resource(ControlServer {
            requests: Mutex::new(rx),
            clients,
            revision: 0,
            own_change: false,
        })
        .add_systems(Update, (handle_requests, broadcast_ui_changes).chain());
    }
}

type Outbox = Sender<String>;
type Clients = Arc<Mutex<Vec<Outbox>>>;

/// A request plus the channel to answer on.
struct Incoming {
    request: ControlRequest,
    reply: Outbox,
}

/// Bevy side of the server.
#[derive(Resource)]
pub struct ControlServer {
    requests: Mutex<Receiver<Incoming>>,
    clients: Clients,
    /// Scene revision (incremented on every change).
    pub revision: u64,
    own_change: bool,
}

impl ControlServer {
    fn broadcast(&self, event: &ControlEvent) {
        let text = serde_json::to_string(event).expect("event serializes");
        let mut clients = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.retain(|c| c.send(text.clone()).is_ok());
    }
}

fn accept_loop(listener: TcpListener, tx: Sender<Incoming>, clients: Clients) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let tx = tx.clone();
        let clients = clients.clone();
        let _ = std::thread::Builder::new()
            .name("control-conn".into())
            .spawn(move || {
                if let Err(e) = connection(stream, tx, clients) {
                    tracing::debug!("control connection closed: {e}");
                }
            });
    }
}

fn connection(
    stream: TcpStream,
    tx: Sender<Incoming>,
    clients: Clients,
) -> tungstenite::Result<()> {
    let mut ws = tungstenite::accept_hdr(
        stream,
        |req: &tungstenite::handshake::server::Request, resp| {
            if req.uri().path() == "/control" {
                Ok(resp)
            } else {
                let mut r =
                    tungstenite::handshake::server::ErrorResponse::new(Some("use /control".into()));
                *r.status_mut() = tungstenite::http::StatusCode::NOT_FOUND;
                Err(r)
            }
        },
    )
    .map_err(|e| match e {
        tungstenite::HandshakeError::Failure(e) => e,
        tungstenite::HandshakeError::Interrupted(_) => tungstenite::Error::ConnectionClosed,
    })?;
    // Short read timeout so outgoing messages are flushed while idle.
    ws.get_ref()
        .set_read_timeout(Some(Duration::from_millis(20)))?;
    let (out_tx, out_rx) = channel::<String>();
    clients
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(out_tx.clone());
    loop {
        while let Ok(text) = out_rx.try_recv() {
            ws.send(Message::text(text))?;
        }
        match ws.read() {
            Ok(Message::Text(text)) => {
                match serde_json::from_str::<ControlRequest>(text.as_str()) {
                    Ok(request) => {
                        if tx
                            .send(Incoming {
                                request,
                                reply: out_tx.clone(),
                            })
                            .is_err()
                        {
                            return Ok(()); // app gone
                        }
                    }
                    Err(e) => {
                        let resp = ControlResponse::err(
                            0,
                            ControlError::new(ControlErrorCode::InvalidRequest, e.to_string()),
                        );
                        ws.send(Message::text(
                            serde_json::to_string(&resp).expect("serializes"),
                        ))?;
                    }
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e),
        }
    }
}

/// Answer one request against the live scene and history.
pub fn apply_request(
    scene: &mut by_core::Scene,
    history: &mut by_core::History,
    revision: &mut u64,
    request: ControlRequest,
) -> (ControlResponse, Option<ControlEvent>) {
    match &request.method {
        ControlMethod::Hello => {
            let resp = ControlResponse::ok(
                request.id,
                ControlResult::Info {
                    app: "beamyard".into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                    protocol: CONTROL_PROTOCOL_VERSION,
                },
            );
            (resp, None)
        }
        // `save_project` needs the project state: see [`save_project`].
        _ => {
            let mut state = ControlState {
                scene: std::mem::take(scene),
                history: std::mem::take(history),
                revision: *revision,
            };
            let out = state.handle(request);
            *scene = state.scene;
            *history = state.history;
            *revision = state.revision;
            out
        }
    }
}

/// Answers `save_project`: saves to `path` (relative paths resolve against
/// the app's working directory) or to the project's current file.
pub fn save_project(
    state: &mut ProjectState,
    scene: &by_core::Scene,
    gizmo: &TransformGizmo,
    id: u64,
    path: Option<String>,
) -> ControlResponse {
    let path = match path.map(PathBuf::from).or_else(|| state.path.clone()) {
        Some(mut p) => {
            if p.extension().is_none() {
                p.set_extension(by_core::project::PROJECT_EXTENSION);
            }
            p
        }
        None => {
            return ControlResponse::err(
                id,
                ControlError::new(
                    ControlErrorCode::InvalidRequest,
                    "the project has no file yet; pass a path",
                ),
            );
        }
    };
    match crate::project::save_to(state, scene, gizmo, path) {
        Ok(p) => ControlResponse::ok(
            id,
            ControlResult::Saved {
                path: p.display().to_string(),
            },
        ),
        Err(e) => ControlResponse::err(id, ControlError::new(ControlErrorCode::Internal, e)),
    }
}

fn handle_requests(
    mut server: ResMut<ControlServer>,
    mut scene: ResMut<SceneResource>,
    mut history: ResMut<EditorHistory>,
    mut project: ResMut<ProjectState>,
    mut recent: ResMut<RecentFiles>,
    gizmo: Res<TransformGizmo>,
) {
    let incoming: Vec<Incoming> = {
        let rx = server.requests.lock().unwrap_or_else(|e| e.into_inner());
        rx.try_iter().collect()
    };
    for Incoming { request, reply } in incoming {
        if let ControlMethod::SaveProject { path } = &request.method {
            let resp = save_project(&mut project, &scene.0, &gizmo, request.id, path.clone());
            if resp.error.is_none()
                && let Some(p) = &project.path
            {
                recent.push(p.clone());
            }
            let _ = reply.send(serde_json::to_string(&resp).expect("response serializes"));
            continue;
        }
        if matches!(request.method, ControlMethod::ReplaceScene { .. }) {
            project.forced_dirty = true;
        }
        let mut revision = server.revision;
        let (resp, event) = apply_request(
            &mut scene.bypass_change_detection().0,
            &mut history.0,
            &mut revision,
            request,
        );
        server.revision = revision;
        let _ = reply.send(serde_json::to_string(&resp).expect("response serializes"));
        if let Some(ev) = event {
            scene.set_changed();
            server.own_change = true;
            server.broadcast(&ev);
        }
    }
}

/// Changes made by the editor UI (or anything else) also bump the revision.
fn broadcast_ui_changes(mut server: ResMut<ControlServer>, scene: Res<SceneResource>) {
    if !scene.is_changed() || scene.is_added() {
        return;
    }
    if std::mem::take(&mut server.own_change) {
        return;
    }
    server.revision += 1;
    let ev = ControlEvent::SceneChanged {
        revision: server.revision,
        label: None,
    };
    server.broadcast(&ev);
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::{ObjectKind, SceneCommand, SceneObject, Transform};

    #[test]
    fn requests_share_scene_and_history() {
        let mut scene = by_core::Scene::default();
        let mut history = by_core::History::default();
        let mut rev = 0;
        let (r, ev) = apply_request(
            &mut scene,
            &mut history,
            &mut rev,
            ControlRequest {
                id: 1,
                method: ControlMethod::Hello,
            },
        );
        assert!(matches!(r.into_result(), Ok(ControlResult::Info { .. })));
        assert!(ev.is_none());
        let object = SceneObject {
            id: by_core::ObjectId::new(),
            name: "Box".into(),
            kind: ObjectKind::LibraryItem {
                item: "props/box/cube-1m".into(),
            },
            transform: Transform::default(),
            parent: None,
        };
        let (r, ev) = apply_request(
            &mut scene,
            &mut history,
            &mut rev,
            ControlRequest {
                id: 2,
                method: ControlMethod::Execute {
                    command: SceneCommand::Add { object },
                },
            },
        );
        assert!(r.into_result().is_ok());
        assert!(ev.is_some());
        assert_eq!(scene.objects.len(), 1);
        assert_eq!(rev, 1);
        assert!(history.can_undo());
        let _ = apply_request(
            &mut scene,
            &mut history,
            &mut rev,
            ControlRequest {
                id: 3,
                method: ControlMethod::Undo,
            },
        );
        assert!(scene.objects.is_empty());
        assert_eq!(rev, 2);
    }

    #[test]
    fn save_project_writes_file() {
        let mut scene = by_core::Scene::default();
        scene.add("x", ObjectKind::Group, Transform::default());
        let mut state = ProjectState::new("Show", &by_core::Scene::default());
        state.update_dirty(&scene);
        let gizmo = TransformGizmo::default();
        let r = save_project(&mut state, &scene, &gizmo, 7, None);
        assert_eq!(r.error.unwrap().code, ControlErrorCode::InvalidRequest);
        let path = std::env::temp_dir().join(format!("by-ctl-{}", by_core::ObjectId::new().0));
        let r = save_project(
            &mut state,
            &scene,
            &gizmo,
            8,
            Some(path.display().to_string()),
        );
        let saved = path.with_extension("byard");
        assert_eq!(
            r.into_result().unwrap(),
            ControlResult::Saved {
                path: saved.display().to_string()
            }
        );
        assert!(!state.is_dirty());
        // Second save goes to the same file.
        assert!(
            save_project(&mut state, &scene, &gizmo, 9, None)
                .error
                .is_none()
        );
        let p = by_core::project::Project::load(&saved).unwrap();
        assert_eq!(p.scene, scene);
        std::fs::remove_file(saved).unwrap();
    }
}
