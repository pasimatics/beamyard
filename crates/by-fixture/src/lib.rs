//! Evaluate DMX values into renderable fixture state.
//!
//! ```no_run
//! # fn demo(gdtf_bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
//! let ft = by_gdtf::FixtureType::from_gdtf_bytes(gdtf_bytes)?;
//! let eval = by_fixture::FixtureEvaluator::new(&ft, "Standard")?;
//! let universe = [0u8; 512];
//! let state = eval.evaluate(&universe, 0); // fixture patched at channel 1
//! println!("pan {}°, intensity {}", state.pan_deg, state.intensity);
//! # Ok(()) }
//! ```
//!
//! Supported attributes: Dimmer (incl. virtual dimmers), Pan/Tilt,
//! Shutter/Strobe, ColorAdd_*/ColorRGB_* (additive), ColorSub_C/M/Y,
//! color wheels, CTO/CTC/CTB, gobo wheels with index/rotation, prisms,
//! Zoom, Focus, Frost, Iris. Multi-instance fixtures (GDTF geometry
//! references) produce one [`CellState`] per instance. Channels in DMX
//! breaks other than 1 are ignored.

mod color;
mod evaluator;
mod state;

pub use evaluator::FixtureEvaluator;
pub use state::{CellState, FixtureState, GoboRef, Shutter};

/// Errors creating a [`FixtureEvaluator`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FixtureError {
    #[error("unknown DMX mode {mode:?} (available: {available:?})")]
    UnknownMode {
        mode: String,
        available: Vec<String>,
    },
}

#[cfg(test)]
mod tests;
