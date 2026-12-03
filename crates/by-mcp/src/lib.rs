//! Beamyard MCP server (`beamyard-mcp`): lets AI assistants build stages,
//! truss, rigs and patch through the Model Context Protocol.
//!
//! See `docs/mcp.md` for usage. Backends: a project file edited in memory
//! ([`backend::FileBackend`]) or the running app via the live control
//! protocol ([`control_client::ControlClient`]).

pub mod backend;
pub mod control_client;
pub mod fixtures;
pub mod params;
pub mod server;

pub use server::BeamyardServer;

use std::path::PathBuf;

/// Best guess for `assets/library`: `$BEAMYARD_ASSETS`, then
/// `./assets/library`, then next to the executable, then the source tree.
pub fn default_assets_dir() -> PathBuf {
    if let Ok(p) = std::env::var("BEAMYARD_ASSETS") {
        return PathBuf::from(p);
    }
    let mut candidates = vec![PathBuf::from("assets/library")];
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("assets/library"));
        candidates.push(dir.join("../share/beamyard/assets/library"));
    }
    candidates.push(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/library"
    )));
    candidates
        .iter()
        .find(|p| p.is_dir())
        .cloned()
        .unwrap_or_else(|| candidates.pop().expect("non-empty"))
}
