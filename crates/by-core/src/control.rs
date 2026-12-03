//! Live control protocol between a client (e.g. the MCP server) and the
//! running Beamyard app.
//!
//! Transport: WebSocket text frames, one JSON message per frame. The app
//! listens on `ws://127.0.0.1:7800/control` by default. See `docs/mcp.md`
//! for the full description.
//!
//! - client → app: [`ControlRequest`]
//!   `{"id":1,"method":"execute","params":{"command":{"op":"rename",...}}}`
//! - app → client: [`ControlMessage`], either a [`ControlResponse`]
//!   (`{"id":1,"result":{"kind":"applied","revision":7}}` or
//!   `{"id":1,"error":{"code":"command_failed","message":"..."}}`)
//!   or an unsolicited [`ControlEvent`]
//!   (`{"event":"scene_changed","revision":7}`).
//!
//! Every successful scene change increments the scene `revision` and is
//! broadcast to all connected clients as [`ControlEvent::SceneChanged`].

use crate::command::{History, SceneCommand};
use crate::scene::Scene;
use serde::{Deserialize, Serialize};

/// Protocol version reported by [`ControlResult::Info`].
pub const CONTROL_PROTOCOL_VERSION: u32 = 1;

/// Default WebSocket endpoint of the running app.
pub const DEFAULT_CONTROL_URL: &str = "ws://127.0.0.1:7800/control";

/// A request from a client. `id` is chosen by the client and echoed in the
/// matching [`ControlResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlRequest {
    pub id: u64,
    #[serde(flatten)]
    pub method: ControlMethod,
}

/// What a client asks the app to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum ControlMethod {
    /// App name, version and protocol version → [`ControlResult::Info`].
    Hello,
    /// The current scene → [`ControlResult::Scene`].
    GetScene,
    /// Execute an (undoable) scene command → [`ControlResult::Applied`].
    Execute { command: SceneCommand },
    /// Undo the last change → [`ControlResult::UndoRedo`].
    Undo,
    /// Redo the last undone change → [`ControlResult::UndoRedo`].
    Redo,
    /// Replace the whole scene (e.g. "new project"); clears the undo
    /// history → [`ControlResult::Applied`].
    ReplaceScene { scene: Scene },
    /// Save the app's current project, optionally to a new path (on the
    /// app's machine) → [`ControlResult::Saved`].
    SaveProject {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
}

/// Successful result payloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControlResult {
    Info {
        app: String,
        version: String,
        protocol: u32,
    },
    Scene {
        scene: Scene,
        revision: u64,
    },
    Applied {
        revision: u64,
    },
    UndoRedo {
        /// `false` if there was nothing to undo/redo.
        changed: bool,
        revision: u64,
    },
    Saved {
        path: String,
    },
}

/// Machine-readable error category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlErrorCode {
    /// The request was not valid JSON or not a known method.
    InvalidRequest,
    /// `SceneCommand` could not be applied (missing object, cycle, ...).
    CommandFailed,
    /// The operation is not supported by this endpoint.
    Unsupported,
    /// Anything else (I/O, internal).
    Internal,
}

/// Error payload of a failed request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlError {
    pub code: ControlErrorCode,
    pub message: String,
}

impl ControlError {
    pub fn new(code: ControlErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for ControlError {}

/// Response to a [`ControlRequest`]. Exactly one of `result`/`error` is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlResponse {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ControlResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ControlError>,
}

impl ControlResponse {
    pub fn ok(id: u64, result: ControlResult) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: u64, error: ControlError) -> Self {
        Self {
            id,
            result: None,
            error: Some(error),
        }
    }

    /// Converts into a `Result`; a response with neither field is treated
    /// as an internal error.
    pub fn into_result(self) -> Result<ControlResult, ControlError> {
        match (self.result, self.error) {
            (_, Some(e)) => Err(e),
            (Some(r), None) => Ok(r),
            (None, None) => Err(ControlError::new(
                ControlErrorCode::Internal,
                "response has neither result nor error",
            )),
        }
    }
}

/// Unsolicited notifications from the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ControlEvent {
    /// The scene changed (by any client or the editor UI).
    SceneChanged {
        revision: u64,
        /// Label of the command that caused the change, if known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
}

/// Anything the app sends to a client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ControlMessage {
    Response(ControlResponse),
    Event(ControlEvent),
}

/// Reference implementation of the app side: a scene with undo history
/// and a revision counter that answers [`ControlMethod`]s.
///
/// The app (or a test double) owns one of these, feeds it requests and
/// broadcasts [`ControlEvent::SceneChanged`] whenever
/// [`ControlState::handle`] reports a change. [`ControlMethod::Hello`] and
/// [`ControlMethod::SaveProject`] are answered with
/// [`ControlErrorCode::Unsupported`]; the host handles those itself.
#[derive(Debug, Default)]
pub struct ControlState {
    pub scene: Scene,
    pub history: History,
    /// Incremented on every change.
    pub revision: u64,
}

impl ControlState {
    pub fn new(scene: Scene) -> Self {
        Self {
            scene,
            history: History::default(),
            revision: 0,
        }
    }

    /// Handles a request. Returns the response and, if the scene changed,
    /// the event to broadcast.
    pub fn handle(&mut self, req: ControlRequest) -> (ControlResponse, Option<ControlEvent>) {
        let id = req.id;
        let mut changed_label = None;
        let result = match req.method {
            ControlMethod::Hello | ControlMethod::SaveProject { .. } => Err(ControlError::new(
                ControlErrorCode::Unsupported,
                "not handled by ControlState",
            )),
            ControlMethod::GetScene => Ok(ControlResult::Scene {
                scene: self.scene.clone(),
                revision: self.revision,
            }),
            ControlMethod::Execute { command } => {
                let label = command.label();
                match self.history.execute(&mut self.scene, command) {
                    Ok(()) => {
                        changed_label = Some(label);
                        Ok(ControlResult::Applied {
                            revision: self.revision + 1,
                        })
                    }
                    Err(e) => Err(ControlError::new(
                        ControlErrorCode::CommandFailed,
                        e.to_string(),
                    )),
                }
            }
            ControlMethod::Undo | ControlMethod::Redo => {
                let undo = matches!(req.method, ControlMethod::Undo);
                let r = if undo {
                    self.history.undo(&mut self.scene)
                } else {
                    self.history.redo(&mut self.scene)
                };
                match r {
                    Ok(changed) => {
                        if changed {
                            changed_label = Some(if undo { "undo" } else { "redo" }.to_string());
                        }
                        Ok(ControlResult::UndoRedo {
                            changed,
                            revision: self.revision + changed as u64,
                        })
                    }
                    Err(e) => Err(ControlError::new(
                        ControlErrorCode::CommandFailed,
                        e.to_string(),
                    )),
                }
            }
            ControlMethod::ReplaceScene { scene } => {
                self.scene = scene;
                self.history = History::default();
                changed_label = Some("replace scene".into());
                Ok(ControlResult::Applied {
                    revision: self.revision + 1,
                })
            }
        };
        let event = changed_label.map(|label| {
            self.revision += 1;
            ControlEvent::SceneChanged {
                revision: self.revision,
                label: Some(label),
            }
        });
        let resp = match result {
            Ok(r) => ControlResponse::ok(id, r),
            Err(e) => ControlResponse::err(id, e),
        };
        (resp, event)
    }
}

impl SceneCommand {
    /// A short human-readable label (batch label or the op name).
    pub fn label(&self) -> String {
        match self {
            SceneCommand::Add { .. } => "add".into(),
            SceneCommand::Remove { .. } => "remove".into(),
            SceneCommand::SetTransform { .. } => "set transform".into(),
            SceneCommand::Rename { .. } => "rename".into(),
            SceneCommand::SetParent { .. } => "set parent".into(),
            SceneCommand::SetPatch { .. } => "set patch".into(),
            SceneCommand::SetFixtureMode { .. } => "set fixture mode".into(),
            SceneCommand::Batch { label, .. } => label.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::ObjectId;

    #[test]
    fn request_wire_format() {
        let id = ObjectId::new();
        let req = ControlRequest {
            id: 3,
            method: ControlMethod::Execute {
                command: SceneCommand::Rename {
                    id,
                    name: "Spot".into(),
                },
            },
        };
        let v = serde_json::to_value(&req).unwrap();
        assert_eq!(v["id"], 3);
        assert_eq!(v["method"], "execute");
        assert_eq!(v["params"]["command"]["op"], "rename");
        let back: ControlRequest = serde_json::from_value(v).unwrap();
        assert_eq!(back, req);

        let get: ControlRequest = serde_json::from_str(r#"{"id":1,"method":"get_scene"}"#).unwrap();
        assert_eq!(get.method, ControlMethod::GetScene);
        let save: ControlRequest =
            serde_json::from_str(r#"{"id":2,"method":"save_project","params":{}}"#).unwrap();
        assert_eq!(save.method, ControlMethod::SaveProject { path: None });
    }

    #[test]
    fn messages_are_distinguishable() {
        let resp = ControlMessage::Response(ControlResponse::ok(
            9,
            ControlResult::Applied { revision: 4 },
        ));
        let ev = ControlMessage::Event(ControlEvent::SceneChanged {
            revision: 4,
            label: Some("build stage".into()),
        });
        let err = ControlMessage::Response(ControlResponse::err(
            10,
            ControlError::new(ControlErrorCode::CommandFailed, "nope"),
        ));
        for m in [resp, ev, err] {
            let s = serde_json::to_string(&m).unwrap();
            let back: ControlMessage = serde_json::from_str(&s).unwrap();
            assert_eq!(back, m, "{s}");
        }
        let s = r#"{"event":"scene_changed","revision":2}"#;
        assert!(matches!(
            serde_json::from_str::<ControlMessage>(s).unwrap(),
            ControlMessage::Event(_)
        ));
    }

    #[test]
    fn control_state_round() {
        use crate::scene::{ObjectKind, SceneObject, Transform};
        let mut st = ControlState::default();
        let object = SceneObject {
            id: ObjectId::new(),
            name: "g".into(),
            kind: ObjectKind::Group,
            transform: Transform::default(),
            parent: None,
        };
        let (r, ev) = st.handle(ControlRequest {
            id: 1,
            method: ControlMethod::Execute {
                command: SceneCommand::Add { object },
            },
        });
        assert_eq!(
            r.into_result().unwrap(),
            ControlResult::Applied { revision: 1 }
        );
        assert!(matches!(
            ev,
            Some(ControlEvent::SceneChanged { revision: 1, .. })
        ));
        let (r, _) = st.handle(ControlRequest {
            id: 2,
            method: ControlMethod::Undo,
        });
        assert_eq!(
            r.into_result().unwrap(),
            ControlResult::UndoRedo {
                changed: true,
                revision: 2
            }
        );
        assert!(st.scene.objects.is_empty());
        let (r, ev) = st.handle(ControlRequest {
            id: 3,
            method: ControlMethod::Undo,
        });
        assert_eq!(
            r.into_result().unwrap(),
            ControlResult::UndoRedo {
                changed: false,
                revision: 2
            }
        );
        assert!(ev.is_none());
        let (r, _) = st.handle(ControlRequest {
            id: 4,
            method: ControlMethod::Execute {
                command: SceneCommand::Remove {
                    id: ObjectId::new(),
                },
            },
        });
        assert_eq!(r.error.unwrap().code, ControlErrorCode::CommandFailed);
    }

    #[test]
    fn into_result() {
        let r = ControlResponse::ok(
            1,
            ControlResult::UndoRedo {
                changed: true,
                revision: 1,
            },
        );
        assert!(r.into_result().is_ok());
        let r = ControlResponse {
            id: 1,
            result: None,
            error: None,
        };
        assert!(r.into_result().is_err());
    }
}
