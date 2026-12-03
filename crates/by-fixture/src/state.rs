//! Renderable fixture state.

/// Shutter state.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Shutter {
    #[default]
    Open,
    Closed,
    /// Strobing at `hz` flashes per second.
    Strobe {
        hz: f32,
    },
}

/// Reference to a gobo wheel slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoboRef {
    /// Wheel name, e.g. `"Gobo1"`.
    pub wheel: String,
    /// 1-based slot index.
    pub slot: u32,
    /// Slot name, e.g. `"Star"`.
    pub name: String,
    /// Media file name without extension (`wheels/<name>.png` in the
    /// GDTF archive, see `by_gdtf::FixtureType::wheel_image`).
    pub media_file: Option<String>,
}

/// Two adjacent color wheel slots both in the beam (wheel stopped between
/// slots, or a continuous scroll position).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorSplit {
    /// Linear RGB (max component 1) of the slot the wheel moves away from.
    pub from: [f32; 3],
    /// Linear RGB (max component 1) of the next slot.
    pub to: [f32; 3],
    /// 0..1: how far the wheel has moved from `from` towards `to`, i.e. the
    /// fraction of the beam covered by `to`.
    pub position: f32,
}

/// State of one cell of a multi-instance fixture (e.g. a blinder lamp or an
/// LED pixel defined through a GDTF geometry reference).
#[derive(Debug, Clone, PartialEq)]
pub struct CellState {
    /// Name of the geometry reference (e.g. `"Cell 1"`), which is also the
    /// second path component of the beam instance path in
    /// `by_gdtf::FixtureType::beams`.
    pub geometry: String,
    /// 0..1, already multiplied by the fixture's master dimmer.
    pub intensity: f32,
    /// Linear RGB 0..1.
    pub color: [f32; 3],
    /// Instance paths of the beams belonging to this cell (as in
    /// `by_gdtf::GeometryInstance::path`, e.g. `"Body/Cell 1/Beam"`).
    pub beams: Vec<String>,
}

/// Everything the renderer needs to draw a fixture for one frame.
///
/// Emitted light is `intensity * color`, gated by `shutter`.
#[derive(Debug, Clone, PartialEq)]
pub struct FixtureState {
    /// 0..1 including the master dimmer. For multi-cell fixtures this is the
    /// maximum of the cell intensities.
    pub intensity: f32,
    pub pan_deg: f32,
    pub tilt_deg: f32,
    /// Linear RGB 0..1, combined from RGB/CMY/color wheel/CTO.
    pub color: [f32; 3],
    /// Beam angle in degrees.
    pub zoom_deg: f32,
    /// 0..1 (normalized over the focus range).
    pub focus: f32,
    pub shutter: Shutter,
    pub gobo: Option<GoboRef>,
    /// Indexed gobo rotation in degrees.
    pub gobo_rotation_deg: f32,
    /// Continuous gobo rotation speed in degrees/second (0 = none). Add
    /// `gobo_spin_dps * time` to `gobo_rotation_deg` when rendering.
    pub gobo_spin_dps: f32,
    /// Number of prism facets when a prism is inserted.
    pub prism: Option<u8>,
    /// 0..1
    pub frost: f32,
    /// 0..1, 1 = fully open.
    pub iris: f32,
    /// Per-cell state for multi-instance fixtures (geometry references) and
    /// fixtures with several beams; empty otherwise.
    pub cells: Vec<CellState>,
    /// Continuous color wheel rotation in degrees/second (0 = none). While
    /// the wheel spins no slot color is applied to `color`.
    pub color_wheel_spin_dps: f32,
    /// Set when the color wheel sits between two slots. `color` then holds
    /// the blend of both (weighted by `position`); renderers that can draw
    /// split beams use this instead.
    pub color_split: Option<ColorSplit>,
    /// Indexed prism rotation in degrees.
    pub prism_rotation_deg: f32,
    /// Continuous prism rotation in degrees/second (0 = none).
    pub prism_spin_dps: f32,
    /// Continuous prism wheel rotation in degrees/second (0 = none).
    pub prism_wheel_spin_dps: f32,
    /// Continuous gobo *wheel* rotation (the wheel scrolling through slots,
    /// not the gobo spinning in place) in degrees/second (0 = none). While
    /// the wheel spins, `gobo` is `None`.
    pub gobo_wheel_spin_dps: f32,
    /// Gobo shake frequency in Hz (0 = no shake).
    pub gobo_shake_hz: f32,
}

impl FixtureState {
    /// A fixture with no light output and neutral attributes.
    pub fn dark() -> Self {
        Self {
            intensity: 0.0,
            pan_deg: 0.0,
            tilt_deg: 0.0,
            color: [1.0; 3],
            zoom_deg: 25.0,
            focus: 0.5,
            shutter: Shutter::Open,
            gobo: None,
            gobo_rotation_deg: 0.0,
            gobo_spin_dps: 0.0,
            prism: None,
            frost: 0.0,
            iris: 1.0,
            cells: Vec::new(),
            color_wheel_spin_dps: 0.0,
            color_split: None,
            prism_rotation_deg: 0.0,
            prism_spin_dps: 0.0,
            prism_wheel_spin_dps: 0.0,
            gobo_wheel_spin_dps: 0.0,
            gobo_shake_hz: 0.0,
        }
    }

    /// Whether light passes the shutter at `time_s` (seconds, any epoch).
    /// Strobe flashes are short pulses (duty cycle 5..50 %, ~40 ms).
    pub fn strobe_visible(&self, time_s: f32) -> bool {
        match self.shutter {
            Shutter::Open => true,
            Shutter::Closed => false,
            Shutter::Strobe { hz } => {
                if hz <= 0.0 {
                    return true;
                }
                let duty = (0.04 * hz).clamp(0.05, 0.5);
                (time_s * hz).rem_euclid(1.0) < duty
            }
        }
    }

    /// Effective light output 0..1 at `time_s` (intensity gated by shutter).
    pub fn output(&self, time_s: f32) -> f32 {
        if self.strobe_visible(time_s) {
            self.intensity
        } else {
            0.0
        }
    }
}

impl Default for FixtureState {
    fn default() -> Self {
        Self::dark()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strobe_visibility() {
        let mut s = FixtureState::dark();
        assert!(s.strobe_visible(1.234));
        s.shutter = Shutter::Closed;
        assert!(!s.strobe_visible(0.0));
        s.shutter = Shutter::Strobe { hz: 10.0 };
        assert!(s.strobe_visible(0.01));
        assert!(!s.strobe_visible(0.06));
        assert!(s.strobe_visible(0.101));
        let on = (0..1000)
            .filter(|i| s.strobe_visible(*i as f32 / 1000.0))
            .count();
        assert!((350..=450).contains(&on), "{on}");
        assert_eq!(FixtureState::default(), FixtureState::dark());
    }
}
