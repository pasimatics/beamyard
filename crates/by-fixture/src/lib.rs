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
//! color wheels (slots, continuous scroll with split colors, spin),
//! CTO/CTC/CTB, gobo wheels (slot, shake, wheel spin, index/rotation),
//! prisms (facets, index/rotation, wheel spin), Zoom, Focus, Frost, Iris.
//! Mode `Relations` (`Multiply`, `Override`) are applied.
//!
//! Multi-instance fixtures (GDTF geometry references) produce one
//! [`CellState`] per instance; fixtures with several beams and no
//! references produce one cell per beam. Channels in DMX breaks other than
//! 1 are ignored (multi-universe fixtures are out of scope).
//!
//! Wheel position convention: for a wheel function without a matching
//! channel set, the physical value is the 1-based slot position
//! (fractional = between two slots, wrapping after the last slot), or an
//! angle in degrees when the physical range exceeds the slot count.

mod color;
mod evaluator;
mod state;

pub use evaluator::FixtureEvaluator;
pub use state::{CellState, ColorSplit, FixtureState, GoboRef, Shutter};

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
