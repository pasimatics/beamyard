//! Test patterns.

use by_core::UNIVERSE_SIZE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Pattern {
    /// One channel at full, moving by one channel per frame.
    Chase,
    /// All channels ramp 0..255 together.
    Ramp,
    /// All channels at full.
    Full,
    /// All channels at zero.
    Off,
}

impl Pattern {
    /// Render frame number `frame`.
    pub fn render(self, frame: u64, out: &mut [u8; UNIVERSE_SIZE]) {
        match self {
            Pattern::Chase => {
                out.fill(0);
                out[(frame % UNIVERSE_SIZE as u64) as usize] = 255;
            }
            Pattern::Ramp => out.fill((frame * 4 % 256) as u8),
            Pattern::Full => out.fill(255),
            Pattern::Off => out.fill(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let mut b = [0u8; 512];
        Pattern::Chase.render(513, &mut b);
        assert_eq!(b[1], 255);
        assert_eq!(b.iter().filter(|&&v| v != 0).count(), 1);
        Pattern::Ramp.render(10, &mut b);
        assert!(b.iter().all(|&v| v == 40));
        Pattern::Full.render(0, &mut b);
        assert!(b.iter().all(|&v| v == 255));
    }
}
