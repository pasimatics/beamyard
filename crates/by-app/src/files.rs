//! Platform file access.
//!
//! - native: `rfd` file dialogs (xdg-desktop-portal on Linux, so no GTK is
//!   needed) on a helper thread; files are read/written with `std::fs`.
//! - web: `<input type="file">` + `FileReader` for opening, a Blob
//!   download (`<a download>`) for saving.
//!
//! Results arrive asynchronously in the [`FileInbox`]; the project module
//! drains it every frame.

use bevy::prelude::*;
use std::sync::{Arc, Mutex};

/// What a file dialog is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// Beamyard project (`.byard`).
    Project,
    /// MVR scene to import.
    Mvr,
    /// GDTF fixture type to import.
    Gdtf,
}

impl FileKind {
    pub fn extension(self) -> &'static str {
        match self {
            FileKind::Project => by_core::project::PROJECT_EXTENSION,
            FileKind::Mvr => "mvr",
            FileKind::Gdtf => "gdtf",
        }
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn description(self) -> &'static str {
        match self {
            FileKind::Project => "Beamyard project",
            FileKind::Mvr => "MVR scene",
            FileKind::Gdtf => "GDTF fixture type",
        }
    }
}

/// Result of an asynchronous file operation.
#[derive(Debug, Clone)]
pub enum FileEvent {
    /// A file was chosen and read.
    Opened {
        kind: FileKind,
        /// File name without directories.
        name: String,
        /// Full path (native only).
        path: Option<std::path::PathBuf>,
        bytes: Vec<u8>,
    },
    /// Native "Save as": the user chose this path.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    SavePath(std::path::PathBuf),
    Error(String),
}

/// Pending results of file dialogs (shared with dialog threads / JS
/// callbacks).
#[derive(Resource, Clone, Default)]
pub struct FileInbox(pub Arc<Mutex<Vec<FileEvent>>>);

impl FileInbox {
    pub fn push(&self, ev: FileEvent) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(ev);
    }

    pub fn drain(&self) -> Vec<FileEvent> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

pub use imp::*;

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use std::path::{Path, PathBuf};

    fn dialog(kind: FileKind) -> rfd::AsyncFileDialog {
        rfd::AsyncFileDialog::new().add_filter(kind.description(), &[kind.extension()])
    }

    /// Shows an "open" dialog; the file arrives as [`FileEvent::Opened`].
    pub fn pick_open(inbox: &FileInbox, kind: FileKind) {
        let inbox = inbox.clone();
        let spawned = std::thread::Builder::new()
            .name("file-dialog".into())
            .spawn(move || {
                if let Some(h) = pollster::block_on(dialog(kind).pick_file()) {
                    inbox.push(read_file(kind, h.path()));
                }
            });
        if let Err(e) = spawned {
            warn!("file dialog thread failed: {e}");
        }
    }

    /// Reads a file into a [`FileEvent`].
    pub fn read_file(kind: FileKind, path: &Path) -> FileEvent {
        match std::fs::read(path) {
            Ok(bytes) => FileEvent::Opened {
                kind,
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: Some(path.to_path_buf()),
                bytes,
            },
            Err(e) => FileEvent::Error(format!("could not read {}: {e}", path.display())),
        }
    }

    /// Shows a "save as" dialog; the chosen path arrives as
    /// [`FileEvent::SavePath`]. `suggested` is the default file name.
    pub fn pick_save(inbox: &FileInbox, kind: FileKind, suggested: &str) {
        let inbox = inbox.clone();
        let name = suggested.to_string();
        let spawned = std::thread::Builder::new()
            .name("file-dialog".into())
            .spawn(move || {
                if let Some(h) = pollster::block_on(dialog(kind).set_file_name(name).save_file()) {
                    let mut path: PathBuf = h.path().to_path_buf();
                    if path.extension().is_none() {
                        path.set_extension(kind.extension());
                    }
                    inbox.push(FileEvent::SavePath(path));
                }
            });
        if let Err(e) = spawned {
            warn!("file dialog thread failed: {e}");
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::*;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;

    /// Opens the browser's file picker; the file arrives as
    /// [`FileEvent::Opened`].
    pub fn pick_open(inbox: &FileInbox, kind: FileKind) {
        if let Err(e) = try_pick(inbox, kind) {
            inbox.push(FileEvent::Error(format!("file picker failed: {e:?}")));
        }
    }

    fn try_pick(inbox: &FileInbox, kind: FileKind) -> Result<(), JsValue> {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .ok_or("no document")?;
        let input: web_sys::HtmlInputElement = document.create_element("input")?.dyn_into()?;
        input.set_type("file");
        input.set_accept(&format!(".{}", kind.extension()));
        let inbox = inbox.clone();
        let input2 = input.clone();
        let onchange = Closure::<dyn FnMut()>::new(move || {
            let Some(file) = input2.files().and_then(|f| f.get(0)) else {
                return;
            };
            let name = file.name();
            let Ok(reader) = web_sys::FileReader::new() else {
                return;
            };
            let reader2 = reader.clone();
            let inbox2 = inbox.clone();
            let onload = Closure::<dyn FnMut()>::new(move || {
                let Ok(result) = reader2.result() else { return };
                let bytes = js_sys::Uint8Array::new(&result).to_vec();
                inbox2.push(FileEvent::Opened {
                    kind,
                    name: name.clone(),
                    path: None,
                    bytes,
                });
            });
            reader.set_onload(Some(onload.as_ref().unchecked_ref()));
            onload.forget();
            if let Err(e) = reader.read_as_array_buffer(&file) {
                inbox.push(FileEvent::Error(format!("could not read file: {e:?}")));
            }
        });
        input.set_onchange(Some(onchange.as_ref().unchecked_ref()));
        onchange.forget();
        input.click();
        Ok(())
    }

    /// Offers `bytes` as a download named `name`.
    pub fn download(name: &str, bytes: &[u8], mime: &str) -> Result<(), String> {
        let run = || -> Result<(), JsValue> {
            let document = web_sys::window()
                .and_then(|w| w.document())
                .ok_or("no document")?;
            let array = js_sys::Array::new();
            array.push(&js_sys::Uint8Array::from(bytes));
            let opts = web_sys::BlobPropertyBag::new();
            opts.set_type(mime);
            let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&array, &opts)?;
            let url = web_sys::Url::create_object_url_with_blob(&blob)?;
            let a: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
            a.set_href(&url);
            a.set_download(name);
            a.click();
            web_sys::Url::revoke_object_url(&url)?;
            Ok(())
        };
        run().map_err(|e| format!("{e:?}"))
    }

    /// Browser local storage (for the web autosave).
    pub fn local_storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }
}
