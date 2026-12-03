//! Glue to the fixture model crates (`by-gdtf`, `by-fixture`).
//!
//! - [`GdtfAsset`] / [`GdtfLoader`]: `.gdtf` files through Bevy's asset
//!   server, so they load from disk natively and over HTTP on the web.
//! - [`FixtureProfile`]: one fixture type + mode as the renderer needs it
//!   (evaluator, footprint, geometry, lumens) plus an [`AttributeWriter`]
//!   that turns attribute values back into DMX (used by the demo generator).

use bevy::asset::io::Reader;
use bevy::asset::{Asset, AssetLoader, LoadContext};
use bevy::reflect::TypePath;
use by_gdtf::{DmxValue, FixtureType, GeometryKind};
use std::sync::Arc;

pub use by_fixture::{FixtureEvaluator, FixtureState, Shutter};

/// A parsed GDTF fixture type.
#[derive(Asset, TypePath, Debug, Clone)]
pub struct GdtfAsset(pub Arc<FixtureType>);

/// Loads `.gdtf` archives into [`GdtfAsset`].
#[derive(Default, TypePath)]
pub struct GdtfLoader;

/// Error loading a GDTF asset.
#[derive(Debug)]
pub enum GdtfLoadError {
    Io(std::io::Error),
    Parse(by_gdtf::GdtfError),
}

impl std::fmt::Display for GdtfLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GdtfLoadError::Io(e) => write!(f, "could not read GDTF: {e}"),
            GdtfLoadError::Parse(e) => write!(f, "invalid GDTF: {e}"),
        }
    }
}

impl std::error::Error for GdtfLoadError {}

impl AssetLoader for GdtfLoader {
    type Asset = GdtfAsset;
    type Settings = ();
    type Error = GdtfLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<GdtfAsset, GdtfLoadError> {
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(GdtfLoadError::Io)?;
        let ft = FixtureType::from_gdtf_bytes(&bytes).map_err(GdtfLoadError::Parse)?;
        Ok(GdtfAsset(Arc::new(ft)))
    }

    fn extensions(&self) -> &[&str] {
        &["gdtf"]
    }
}

/// Asset path of a library fixture type id.
///
/// Fixture type ids are paths below `assets/library/fixtures` without the
/// extension, e.g. `"generic/generic-moving-spot"`.
pub fn fixture_asset_path(fixture_type: &str) -> String {
    format!("library/fixtures/{fixture_type}.gdtf")
}

/// Coarse fixture shape class, used for the procedural fallback body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    /// Moving head with yoke (spot/beam/wash).
    MovingHead,
    /// Static can (PAR, LED par, blinder, strobe).
    Par,
}

/// What the renderer needs to know about a fixture type + mode.
#[derive(Debug, Clone)]
pub struct FixtureProfile {
    /// Fixture type id (library path).
    pub fixture_type: String,
    pub mode: String,
    /// Display name.
    pub name: String,
    /// Parsed GDTF, once loaded.
    pub gdtf: Option<Arc<FixtureType>>,
    /// Evaluator, once the GDTF is loaded and the mode resolved.
    pub evaluator: Option<FixtureEvaluator>,
    /// DMX writer for the demo generator.
    pub writer: Option<AttributeWriter>,
    /// Body class for the procedural fallback body.
    pub body: BodyKind,
    /// Fallback body size in meters (width, depth, height), core axes.
    pub body_size: [f32; 3],
    /// Nominal lumens at full (first beam).
    pub lumens: f32,
    /// Number of DMX slots (from the GDTF, or a built-in guess).
    pub footprint: usize,
}

/// Footprints of the bundled generic fixtures, used before their GDTF has
/// loaded (e.g. to patch the demo scene at startup). Kept in sync with the
/// files by a test.
pub fn builtin_footprint(fixture_type: &str, mode: &str) -> Option<usize> {
    Some(match (fixture_type, mode) {
        ("generic/generic-moving-spot", "Standard") => 19,
        ("generic/generic-moving-wash", "Standard") => 12,
        ("generic/generic-moving-wash", "Basic") => 9,
        ("generic/generic-led-par", "5ch") => 5,
        ("generic/generic-led-par", "4ch") => 4,
        ("generic/generic-blinder", "1ch") => 1,
        ("generic/generic-blinder", "2ch") => 2,
        ("generic/generic-strobe", "2ch") => 2,
        _ => return None,
    })
}

impl FixtureProfile {
    /// Placeholder profile used until the GDTF has loaded (or if it fails).
    pub fn placeholder(fixture_type: &str, mode: &str) -> FixtureProfile {
        let id = fixture_type.to_ascii_lowercase();
        let moving = id.contains("moving") || id.contains("spot") || id.contains("wash");
        FixtureProfile {
            fixture_type: fixture_type.into(),
            mode: mode.into(),
            name: fixture_type
                .rsplit('/')
                .next()
                .unwrap_or(fixture_type)
                .into(),
            gdtf: None,
            evaluator: None,
            writer: None,
            body: if moving {
                BodyKind::MovingHead
            } else {
                BodyKind::Par
            },
            body_size: if moving {
                [0.4, 0.3, 0.6]
            } else {
                [0.25, 0.25, 0.3]
            },
            lumens: if moving { 15_000.0 } else { 4_000.0 },
            footprint: builtin_footprint(fixture_type, mode).unwrap_or(1),
        }
    }

    /// Profile from a parsed GDTF. Falls back to the first mode if `mode`
    /// does not exist.
    pub fn from_gdtf(fixture_type: &str, mode: &str, ft: Arc<FixtureType>) -> FixtureProfile {
        let mut p = FixtureProfile::placeholder(fixture_type, mode);
        let mode_name = if ft.mode(mode).is_some() {
            mode.to_owned()
        } else {
            ft.dmx_modes
                .first()
                .map(|m| m.name.clone())
                .unwrap_or_default()
        };
        p.name = if ft.long_name.is_empty() {
            ft.name.clone()
        } else {
            ft.long_name.clone()
        };
        match FixtureEvaluator::new(&ft, &mode_name) {
            Ok(e) => {
                p.footprint = e.footprint();
                p.evaluator = Some(e);
            }
            Err(e) => tracing::warn!("{fixture_type}: {e}"),
        }
        p.writer = AttributeWriter::new(&ft, &mode_name);
        if let Some(dmx_mode) = ft.mode(&mode_name) {
            let has_axes = ft
                .geometry_instances(dmx_mode)
                .iter()
                .any(|g| matches!(g.geometry.kind, GeometryKind::Axis));
            p.body = if has_axes {
                BodyKind::MovingHead
            } else {
                BodyKind::Par
            };
            if let Some((_, beam)) = ft.beams(dmx_mode).first()
                && beam.luminous_flux > 0.0
            {
                p.lumens = beam.luminous_flux;
            }
        }
        p.gdtf = Some(ft);
        p
    }

    /// Evaluate DMX into a [`FixtureState`] (dark until the GDTF has loaded).
    pub fn evaluate(&self, dmx: &[u8; 512], start_slot: usize) -> FixtureState {
        match &self.evaluator {
            Some(e) => e.evaluate(dmx, start_slot),
            None => FixtureState::dark(),
        }
    }

    /// Number of DMX channels.
    pub fn footprint(&self) -> usize {
        self.footprint
    }
}

/// A simple look for one fixture, written into DMX by [`AttributeWriter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub intensity: f32,
    pub pan_deg: f32,
    pub tilt_deg: f32,
    /// Linear RGB 0..1.
    pub color: [f32; 3],
    pub zoom_deg: Option<f32>,
}

#[derive(Debug, Clone)]
struct WFunction {
    attribute: String,
    dmx_from: u32,
    dmx_to: u32,
    phys_from: f32,
    phys_to: f32,
}

#[derive(Debug, Clone)]
struct WChannel {
    /// 0-based slot offsets relative to the start address, MSB first.
    slots: Vec<usize>,
    default: u32,
    functions: Vec<WFunction>,
}

/// Turns attribute values (physical units) into DMX for one fixture mode —
/// the inverse of the evaluator for the common attributes.
#[derive(Debug, Clone)]
pub struct AttributeWriter {
    channels: Vec<WChannel>,
}

fn dmx_max(bytes: usize) -> u32 {
    if bytes >= 4 {
        u32::MAX
    } else {
        (1u32 << (8 * bytes)) - 1
    }
}

impl AttributeWriter {
    /// Build the writer for `mode` of `ft`.
    pub fn new(ft: &FixtureType, mode: &str) -> Option<AttributeWriter> {
        let dmx_mode = ft.mode(mode)?;
        let mut channels = Vec::new();
        for inst in ft.mode_channels(dmx_mode) {
            if inst.dmx_break != 1 || inst.offsets.is_empty() {
                continue;
            }
            let bytes = inst.offsets.len();
            let max = dmx_max(bytes);
            let scale = |v: &DmxValue| v.to_resolution(bytes as u8).min(max);
            let mut functions = Vec::new();
            let mut default = None;
            for logical in &inst.channel.logical_channels {
                let froms: Vec<u32> = logical
                    .channel_functions
                    .iter()
                    .map(|f| scale(&f.dmx_from))
                    .collect();
                for (i, f) in logical.channel_functions.iter().enumerate() {
                    let from = froms[i];
                    let to = froms
                        .iter()
                        .copied()
                        .filter(|&g| g > from)
                        .min()
                        .map(|g| g - 1)
                        .unwrap_or(max);
                    default.get_or_insert(scale(&f.default));
                    functions.push(WFunction {
                        attribute: f.attribute.clone(),
                        dmx_from: from,
                        dmx_to: to,
                        phys_from: f.physical_from,
                        phys_to: f.physical_to,
                    });
                }
            }
            channels.push(WChannel {
                slots: inst.offsets.iter().map(|o| *o as usize - 1).collect(),
                default: default.unwrap_or(0),
                functions,
            });
        }
        Some(AttributeWriter { channels })
    }

    fn put(ch: &WChannel, value: u32, dmx: &mut [u8; 512], start: usize) {
        let n = ch.slots.len();
        for (i, slot) in ch.slots.iter().enumerate() {
            let shift = 8 * (n - 1 - i);
            if let Some(b) = dmx.get_mut(start + slot) {
                *b = (value >> shift) as u8;
            }
        }
    }

    /// Write every channel's default value.
    pub fn write_defaults(&self, dmx: &mut [u8; 512], start_slot: usize) {
        for ch in &self.channels {
            Self::put(ch, ch.default, dmx, start_slot);
        }
    }

    /// Write `attribute` = `physical` (in GDTF physical units). Returns
    /// false if the mode has no such attribute.
    pub fn write(
        &self,
        attribute: &str,
        physical: f32,
        dmx: &mut [u8; 512],
        start_slot: usize,
    ) -> bool {
        let mut best: Option<(&WChannel, &WFunction, f32)> = None;
        for ch in &self.channels {
            for f in ch.functions.iter().filter(|f| f.attribute == attribute) {
                let (lo, hi) = (f.phys_from.min(f.phys_to), f.phys_from.max(f.phys_to));
                // Distance of the value outside the function's range.
                let miss = if physical < lo {
                    lo - physical
                } else if physical > hi {
                    physical - hi
                } else {
                    0.0
                };
                if best.is_none_or(|(_, _, m)| miss < m) {
                    best = Some((ch, f, miss));
                }
            }
        }
        let Some((ch, f, _)) = best else { return false };
        let span = f.phys_to - f.phys_from;
        let t = if span.abs() < f32::EPSILON {
            0.0
        } else {
            ((physical - f.phys_from) / span).clamp(0.0, 1.0)
        };
        let value = f.dmx_from as f64 + t as f64 * (f.dmx_to - f.dmx_from) as f64;
        Self::put(ch, value.round() as u32, dmx, start_slot);
        true
    }

    /// Write a [`Look`]: defaults, open shutter, dimmer, pan/tilt, zoom and
    /// color (additive RGB(W) or subtractive CMY, whichever the mode has).
    pub fn write_look(&self, look: &Look, dmx: &mut [u8; 512], start_slot: usize) {
        self.write_defaults(dmx, start_slot);
        self.write("Shutter1", 1.0, dmx, start_slot);
        self.write("Dimmer", look.intensity, dmx, start_slot);
        self.write("Pan", look.pan_deg, dmx, start_slot);
        self.write("Tilt", look.tilt_deg, dmx, start_slot);
        if let Some(z) = look.zoom_deg {
            self.write("Zoom", z, dmx, start_slot);
        }
        let [r, g, b] = look.color;
        let additive = self.write("ColorAdd_R", r, dmx, start_slot);
        if additive {
            self.write("ColorAdd_G", g, dmx, start_slot);
            self.write("ColorAdd_B", b, dmx, start_slot);
            let w = r.min(g).min(b);
            self.write("ColorAdd_W", w, dmx, start_slot);
        } else if self.write("ColorRGB_Red", r, dmx, start_slot) {
            self.write("ColorRGB_Green", g, dmx, start_slot);
            self.write("ColorRGB_Blue", b, dmx, start_slot);
        } else {
            self.write("ColorSub_C", 1.0 - r, dmx, start_slot);
            self.write("ColorSub_M", 1.0 - g, dmx, start_slot);
            self.write("ColorSub_Y", 1.0 - b, dmx, start_slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(id: &str) -> Arc<FixtureType> {
        let path = format!(
            "{}/../../assets/{}",
            env!("CARGO_MANIFEST_DIR"),
            fixture_asset_path(id)
        );
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        Arc::new(FixtureType::from_gdtf_bytes(&bytes).unwrap())
    }

    #[test]
    fn builtin_footprints_match_gdtf() {
        for (id, mode) in [
            ("generic/generic-moving-spot", "Standard"),
            ("generic/generic-moving-wash", "Standard"),
            ("generic/generic-moving-wash", "Basic"),
            ("generic/generic-led-par", "5ch"),
            ("generic/generic-led-par", "4ch"),
            ("generic/generic-blinder", "2ch"),
            ("generic/generic-strobe", "2ch"),
        ] {
            let p = FixtureProfile::from_gdtf(id, mode, load(id));
            assert_eq!(
                Some(p.footprint),
                builtin_footprint(id, mode),
                "{id} {mode}"
            );
        }
    }

    #[test]
    fn writer_roundtrips_through_evaluator() {
        for (id, mode, color) in [
            ("generic/generic-moving-spot", "Standard", [1.0, 0.0, 1.0]),
            ("generic/generic-moving-wash", "Standard", [0.0, 1.0, 0.0]),
            ("generic/generic-led-par", "5ch", [1.0, 0.0, 0.0]),
        ] {
            let p = FixtureProfile::from_gdtf(id, mode, load(id));
            let writer = p.writer.as_ref().unwrap();
            let look = Look {
                intensity: 0.75,
                pan_deg: 40.0,
                tilt_deg: -20.0,
                color,
                zoom_deg: Some(20.0),
            };
            let mut dmx = [0u8; 512];
            writer.write_look(&look, &mut dmx, 100);
            let s = p.evaluate(&dmx, 100);
            assert!(
                (s.intensity - 0.75).abs() < 0.02,
                "{id}: intensity {}",
                s.intensity
            );
            assert_eq!(s.shutter, Shutter::Open, "{id}");
            if p.body == BodyKind::MovingHead {
                assert!((s.pan_deg - 40.0).abs() < 0.5, "{id}: pan {}", s.pan_deg);
                assert!((s.tilt_deg + 20.0).abs() < 0.5, "{id}: tilt {}", s.tilt_deg);
            }
            // Dominant channel matches.
            let max = s.color.iter().cloned().fold(0.0, f32::max);
            for (c, want) in s.color.iter().zip(color) {
                if want > 0.5 {
                    assert!(*c > 0.5 * max, "{id}: color {:?}", s.color);
                } else {
                    assert!(*c < 0.3 * max + 0.05, "{id}: color {:?}", s.color);
                }
            }
        }
    }

    #[test]
    fn placeholder_is_dark() {
        let p = FixtureProfile::placeholder("generic/generic-moving-spot", "Standard");
        assert_eq!(p.footprint, 19);
        assert_eq!(p.evaluate(&[255; 512], 0).intensity, 0.0);
    }
}
