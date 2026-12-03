//! Debug/test look override: forces beam attributes (gobo, prism, color
//! split, frost …) on matching fixtures, bypassing DMX, and sets the haze.
//!
//! Source: the page URL query on the web (`index.html?haze=0.6&gobo=3`),
//! the `BEAMYARD_LOOK` environment variable natively
//! (`BEAMYARD_LOOK="haze=0.6&prism=3"`). Used for screenshots of the M4
//! look in headless browsers, where no console is attached.
//!
//! Keys: `haze`, `proj` (0/1), `quality` (`simple`|`volumetric`), `filter` (substring of
//! the fixture type id, default `spot`), `gobo` (1-based slot of the first
//! gobo wheel), `gobo_rot`, `gobo_spin`, `shake`, `prism` (facets),
//! `prism_spin`, `split` (0..1, red → blue), `frost`, `iris`, `focus`,
//! `zoom`, `pan`, `tilt`, `dim`, `cam_pitch`, `cam_yaw` (degrees),
//! `cam_dist`, `cam_focus` (`x:y:z`, Bevy axes).

use crate::fixture::{Fixture, FixtureLiveState};
use crate::integration::FixtureState;
use crate::{BeamQuality, RenderSet, RenderSettings};
use bevy::prelude::*;
use by_fixture::{ColorSplit, GoboRef};

/// Installs the override when a look string is present.
pub struct LookOverridePlugin;

impl Plugin for LookOverridePlugin {
    fn build(&self, app: &mut App) {
        let look = LookOverride::parse(&look_source());
        if look == LookOverride::default() {
            return;
        }
        info!("look override: {look:?}");
        app.insert_resource(look)
            .add_systems(Startup, apply_settings)
            .add_systems(Update, apply_camera)
            .add_systems(
                Update,
                apply_look
                    .in_set(RenderSet::EvaluateFixtures)
                    .after(crate::fixture::evaluate_fixtures),
            );
    }
}

/// Parsed look override. `None` fields leave the evaluated value alone.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct LookOverride {
    pub haze: Option<f32>,
    /// `proj=0` turns the gobo projection off.
    pub projection: Option<bool>,
    pub quality: Option<BeamQuality>,
    pub filter: Option<String>,
    pub gobo: Option<u32>,
    pub gobo_rot: Option<f32>,
    pub gobo_spin: Option<f32>,
    pub shake: Option<f32>,
    pub prism: Option<u8>,
    pub prism_spin: Option<f32>,
    pub split: Option<f32>,
    pub frost: Option<f32>,
    pub iris: Option<f32>,
    pub focus: Option<f32>,
    pub zoom: Option<f32>,
    pub pan: Option<f32>,
    pub tilt: Option<f32>,
    pub dim: Option<f32>,
    /// Orbit camera: pitch/yaw (degrees), distance (m), focus (Bevy axes).
    pub cam_pitch: Option<f32>,
    pub cam_yaw: Option<f32>,
    pub cam_dist: Option<f32>,
    pub cam_focus: Option<Vec3>,
}

impl LookOverride {
    /// Parse `key=value&key=value` (a leading `?` is ignored, unknown keys
    /// and bad values are skipped).
    pub fn parse(s: &str) -> Self {
        let mut o = Self::default();
        for pair in s.trim_start_matches('?').split(['&', ',']) {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            let f = v.trim().parse::<f32>().ok().filter(|x| x.is_finite());
            match k.trim() {
                "haze" => o.haze = f,
                "proj" => o.projection = f.map(|x| x > 0.5),
                "quality" => {
                    o.quality = match v.trim() {
                        "simple" => Some(BeamQuality::Simple),
                        "volumetric" => Some(BeamQuality::Volumetric),
                        _ => None,
                    }
                }
                "filter" => o.filter = Some(v.trim().to_owned()),
                "gobo" => o.gobo = v.trim().parse().ok(),
                "gobo_rot" => o.gobo_rot = f,
                "gobo_spin" => o.gobo_spin = f,
                "shake" => o.shake = f,
                "prism" => o.prism = v.trim().parse().ok(),
                "prism_spin" => o.prism_spin = f,
                "split" => o.split = f,
                "frost" => o.frost = f,
                "iris" => o.iris = f,
                "focus" => o.focus = f,
                "zoom" => o.zoom = f,
                "pan" => o.pan = f,
                "tilt" => o.tilt = f,
                "dim" => o.dim = f,
                "cam_pitch" => o.cam_pitch = f,
                "cam_yaw" => o.cam_yaw = f,
                "cam_dist" => o.cam_dist = f,
                "cam_focus" => {
                    let v: Vec<f32> = v.split(':').filter_map(|x| x.parse().ok()).collect();
                    if let [x, y, z] = v[..] {
                        o.cam_focus = Some(Vec3::new(x, y, z));
                    }
                }
                _ => {}
            }
        }
        o
    }

    /// Apply to one fixture's state (`ft` resolves the gobo slot).
    pub fn apply(&self, s: &mut FixtureState, ft: Option<&by_gdtf::FixtureType>) {
        if let Some(n) = self.gobo {
            s.gobo = ft.and_then(|ft| {
                let wheel = ft
                    .wheels
                    .iter()
                    .find(|w| w.slots.iter().any(|sl| sl.media_file_name.is_some()))?;
                let slot = wheel.slot(n)?;
                Some(GoboRef {
                    wheel: wheel.name.clone(),
                    slot: n,
                    name: slot.name.clone(),
                    media_file: slot.media_file_name.clone(),
                })
            });
        }
        let set = |dst: &mut f32, v: Option<f32>| {
            if let Some(v) = v {
                *dst = v;
            }
        };
        set(&mut s.gobo_rotation_deg, self.gobo_rot);
        set(&mut s.gobo_spin_dps, self.gobo_spin);
        set(&mut s.gobo_shake_hz, self.shake);
        set(&mut s.prism_spin_dps, self.prism_spin);
        set(&mut s.frost, self.frost);
        set(&mut s.iris, self.iris);
        set(&mut s.focus, self.focus);
        set(&mut s.zoom_deg, self.zoom);
        set(&mut s.pan_deg, self.pan);
        set(&mut s.tilt_deg, self.tilt);
        set(&mut s.intensity, self.dim);
        if let Some(p) = self.prism {
            s.prism = (p > 1).then_some(p);
        }
        if let Some(pos) = self.split {
            let split = ColorSplit {
                from: [1.0, 0.05, 0.02],
                to: [0.05, 0.25, 1.0],
                position: pos.clamp(0.0, 1.0),
            };
            for i in 0..3 {
                s.color[i] = split.from[i] * (1.0 - split.position) + split.to[i] * split.position;
            }
            s.color_split = Some(split);
        }
    }
}

fn look_source() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.location().search().ok())
            .unwrap_or_default()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var("BEAMYARD_LOOK").unwrap_or_default()
    }
}

fn apply_settings(look: Res<LookOverride>, mut settings: ResMut<RenderSettings>) {
    if let Some(h) = look.haze {
        settings.haze = h.clamp(0.0, 1.0);
    }
    if let Some(p) = look.projection {
        settings.gobo_projection = p;
    }
    if let Some(q) = look.quality {
        settings.beam_quality = q;
    }
}

fn apply_camera(
    look: Res<LookOverride>,
    mut cams: Query<&mut crate::camera::OrbitCamera>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    for mut c in &mut cams {
        if let Some(p) = look.cam_pitch {
            c.pitch = p.to_radians();
        }
        if let Some(y) = look.cam_yaw {
            c.yaw = y.to_radians();
        }
        if let Some(d) = look.cam_dist {
            c.distance = d;
        }
        if let Some(f) = look.cam_focus {
            c.focus = f;
        }
        *done = true;
    }
}

fn apply_look(look: Res<LookOverride>, mut fixtures: Query<(&Fixture, &mut FixtureLiveState)>) {
    let filter = look.filter.as_deref().unwrap_or("spot");
    for (f, mut state) in &mut fixtures {
        if !f.fixture_type.contains(filter) || state.0.intensity <= 0.0 && look.dim.is_none() {
            continue;
        }
        let mut s = state.0.clone();
        look.apply(&mut s, f.profile.gdtf.as_deref());
        if s != state.0 {
            state.0 = s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query() {
        let o = LookOverride::parse("?haze=0.6&gobo=3&prism=3&quality=simple&bogus=1&zoom=x");
        assert_eq!(o.haze, Some(0.6));
        assert_eq!(o.gobo, Some(3));
        assert_eq!(o.prism, Some(3));
        assert_eq!(o.quality, Some(BeamQuality::Simple));
        assert_eq!(o.zoom, None);
        assert_eq!(LookOverride::parse(""), LookOverride::default());
    }

    #[test]
    fn applies_gobo_from_wheel() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/library/fixtures/generic/generic-moving-spot.gdtf"
        );
        let ft = by_gdtf::FixtureType::from_gdtf_bytes(&std::fs::read(path).unwrap()).unwrap();
        let o = LookOverride::parse("gobo=3&split=0.5&prism=1");
        let mut s = FixtureState::dark();
        s.prism = Some(3);
        o.apply(&mut s, Some(&ft));
        let g = s.gobo.unwrap();
        assert_eq!(g.name, "Star");
        assert_eq!(g.media_file.as_deref(), Some("gobo_star"));
        assert!(s.color_split.is_some());
        assert_eq!(s.prism, None);
    }
}
