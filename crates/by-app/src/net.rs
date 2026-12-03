//! DMX input.
//!
//! - native: Art-Net and sACN receivers feed the shared [`DmxStore`]
//!   directly (background threads in `by-artnet` / `by-sacn`).
//! - wasm: browsers cannot do UDP, so a WebSocket to `ws://<host>/dmx`
//!   (served by `by-bridge`) delivers `by_dmx::wire` frames.

use crate::NetStatus;
use bevy::prelude::*;
use by_render::{DmxSource, SceneResource};

/// Starts the platform's DMX input.
pub struct NetPlugin;

impl Plugin for NetPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, imp::start)
            .add_systems(Update, (imp::update, expire_sources));
    }
}

/// Drop timed-out sources (sACN-style 2.5 s timeout).
fn expire_sources(dmx: Res<DmxSource>, #[allow(unused)] time: Res<Time>) {
    #[cfg(not(target_arch = "wasm32"))]
    dmx.0.expire(by_dmx::monotonic_now());
    #[cfg(target_arch = "wasm32")]
    dmx.0.expire(time.elapsed());
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use by_core::{ObjectKind, UniverseId};
    use std::collections::BTreeSet;

    /// Running receivers (dropping them stops the threads).
    #[derive(Resource)]
    pub struct Receivers {
        artnet: Option<by_artnet::ArtNetReceiver>,
        sacn: Option<by_sacn::SacnReceiver>,
        joined: BTreeSet<UniverseId>,
    }

    pub fn start(mut commands: Commands, dmx: Res<DmxSource>, mut status: ResMut<NetStatus>) {
        let artnet = match by_artnet::ArtNetReceiver::start(Default::default(), dmx.0.clone()) {
            Ok(r) => Some(r),
            Err(e) => {
                warn!("Art-Net receiver failed to start: {e}");
                None
            }
        };
        let sacn = match by_sacn::SacnReceiver::start(Default::default(), dmx.0.clone()) {
            Ok(r) => Some(r),
            Err(e) => {
                warn!("sACN receiver failed to start: {e}");
                None
            }
        };
        status.0 = format!(
            "Art-Net: {}  sACN: {}",
            artnet
                .as_ref()
                .map(|r| r.local_addr().to_string())
                .unwrap_or_else(|| "off".into()),
            sacn.as_ref()
                .map(|r| r.local_addr().to_string())
                .unwrap_or_else(|| "off".into()),
        );
        commands.insert_resource(Receivers {
            artnet,
            sacn,
            joined: BTreeSet::new(),
        });
    }

    /// Join the sACN multicast groups of all patched universes.
    pub fn update(scene: Res<SceneResource>, receivers: Option<ResMut<Receivers>>) {
        let Some(mut rx) = receivers else { return };
        if !scene.is_changed() {
            return;
        }
        let _ = &rx.artnet;
        let wanted: BTreeSet<UniverseId> = scene
            .0
            .fixtures()
            .filter_map(|o| match &o.kind {
                ObjectKind::Fixture {
                    address: Some(a), ..
                } => Some(a.universe),
                _ => None,
            })
            .collect();
        let Some(sacn) = rx.sacn.as_ref() else { return };
        let mut joined = Vec::new();
        for u in wanted.difference(&rx.joined) {
            match sacn.join(*u) {
                Ok(()) => joined.push(*u),
                Err(e) => warn!("sACN join {u} failed: {e}"),
            }
        }
        rx.joined.extend(joined);
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;
    use by_dmx::{DmxStore, SourceId};
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_sys::{BinaryType, MessageEvent, WebSocket};

    #[derive(Default)]
    struct Conn {
        socket: Option<WebSocket>,
        status: String,
        closed: bool,
        frames: u64,
    }

    thread_local! {
        static CONN: Rc<RefCell<Conn>> = Rc::new(RefCell::new(Conn { closed: true, ..Default::default() }));
    }

    /// `ws(s)://<host>/dmx` derived from the page location.
    fn bridge_url() -> Option<String> {
        let loc = web_sys::window()?.location();
        let host = loc.host().ok()?;
        let secure = loc.protocol().ok().is_some_and(|p| p == "https:");
        Some(format!(
            "{}://{host}/dmx",
            if secure { "wss" } else { "ws" }
        ))
    }

    fn connect(store: DmxStore) {
        let Some(url) = bridge_url() else { return };
        let ws = match WebSocket::new(&url) {
            Ok(ws) => ws,
            Err(e) => {
                CONN.with(|c| c.borrow_mut().status = format!("WebSocket error: {e:?}"));
                return;
            }
        };
        ws.set_binary_type(BinaryType::Arraybuffer);
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            if let Ok(buf) = e.data().dyn_into::<js_sys::ArrayBuffer>() {
                let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                match by_dmx::wire::apply_frame(
                    &store,
                    SourceId::Bridge,
                    by_dmx::DEFAULT_PRIORITY,
                    &bytes,
                ) {
                    Ok(_) => CONN.with(|c| c.borrow_mut().frames += 1),
                    Err(err) => tracing::warn!("bad DMX frame from bridge: {err}"),
                }
            }
        });
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        on_message.forget();
        let on_open = Closure::<dyn FnMut()>::new(move || {
            CONN.with(|c| c.borrow_mut().status = "Bridge: connected".into());
        });
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        on_open.forget();
        let on_close = Closure::<dyn FnMut()>::new(move || {
            CONN.with(|c| {
                let mut c = c.borrow_mut();
                c.closed = true;
                c.socket = None;
                c.status = "Bridge: disconnected (retrying)".into();
            });
        });
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        on_close.forget();
        CONN.with(|c| {
            let mut c = c.borrow_mut();
            c.socket = Some(ws);
            c.closed = false;
            c.status = format!("Bridge: connecting to {url}");
        });
    }

    pub fn start(dmx: Res<DmxSource>) {
        connect(dmx.0.clone());
    }

    /// Reconnect every few seconds and publish the status.
    pub fn update(
        dmx: Res<DmxSource>,
        time: Res<Time>,
        mut status: ResMut<NetStatus>,
        mut last_try: Local<f32>,
        #[allow(unused)] scene: Res<SceneResource>,
    ) {
        let (closed, text, frames) = CONN.with(|c| {
            let c = c.borrow();
            (c.closed, c.status.clone(), c.frames)
        });
        let t = time.elapsed_secs();
        if closed && t - *last_try > 3.0 {
            *last_try = t;
            connect(dmx.0.clone());
        }
        let s = format!("{text}  ({frames} frames)");
        if status.0 != s {
            status.0 = s;
        }
    }
}
