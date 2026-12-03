//! Demo scene and the built-in demo DMX generator.

use by_core::{DmxAddress, ObjectKind, Scene, Transform, UniverseId};
use by_dmx::{DmxStore, SourceId};
use by_render::fixture::FixtureProfiles;
use by_render::integration::Look;
use glam::{Quat, Vec3};
use std::time::Duration;

/// Bundled generic fixtures (type id, display name, default mode), used by
/// the demo and the fixture section of the library browser. Type ids are
/// paths below `assets/library/fixtures` without `.gdtf`.
pub const GENERIC_FIXTURES: [(&str, &str, &str); 5] = [
    (SPOT, "Generic Moving Spot", "Standard"),
    (WASH, "Generic Moving Wash", "Standard"),
    (PAR, "Generic LED Par", "5ch"),
    ("generic/generic-blinder", "Generic Blinder", "2ch"),
    ("generic/generic-strobe", "Generic Strobe", "2ch"),
];

const SPOT: &str = "generic/generic-moving-spot";
const WASH: &str = "generic/generic-moving-wash";
const PAR: &str = "generic/generic-led-par";

const DECK: &str = "stage/deck/2000x1000/1000";
const TRUSS_4M: &str = "truss/f34/4000";
const TRUSS_WIDTH: f32 = 0.29;
const TRUSS_HEIGHT: f32 = 6.0;

/// Default mode of a generic fixture type.
pub fn default_mode(fixture_type: &str) -> &'static str {
    GENERIC_FIXTURES
        .iter()
        .find(|(id, ..)| *id == fixture_type)
        .map(|(.., m)| *m)
        .unwrap_or("Standard")
}

/// Next free DMX address on `universe` that has room for `needed` slots,
/// given the fixtures already patched (footprints from `profiles`).
pub fn next_free_address(
    scene: &Scene,
    universe: u16,
    needed: usize,
    profiles: &FixtureProfiles,
) -> Option<DmxAddress> {
    let mut next = 1usize;
    for o in scene.fixtures() {
        if let ObjectKind::Fixture {
            fixture_type,
            mode,
            address: Some(a),
            ..
        } = &o.kind
            && a.universe.0 == universe
        {
            next = next.max(a.channel as usize + profiles.footprint(fixture_type, mode));
        }
    }
    if next + needed.max(1) - 1 > 512 {
        return None;
    }
    DmxAddress::new(universe, next as u16).ok()
}

fn add_fixture(
    scene: &mut Scene,
    profiles: &FixtureProfiles,
    name: String,
    fixture_type: &str,
    fid: u32,
    t: Transform,
) {
    let mode = default_mode(fixture_type);
    let address = next_free_address(scene, 0, profiles.footprint(fixture_type, mode), profiles);
    scene.add(
        name,
        ObjectKind::Fixture {
            fixture_type: fixture_type.into(),
            mode: mode.into(),
            address,
            fid: Some(fid),
        },
        t,
    );
}

/// The startup demo: 8 × 4 m stage at 1 m, front truss with 4 spots +
/// 4 washes and a back truss with 6 LED pars, all at 6 m and patched on
/// universe 0 from channel 1.
pub fn demo_scene(profiles: &FixtureProfiles) -> Scene {
    let mut scene = Scene::default();
    // Stage: 4 × 4 decks of 2 × 1 m. Audience is at −Y.
    for (ix, x) in [-3.0f32, -1.0, 1.0, 3.0].into_iter().enumerate() {
        for (iy, y) in [0.5f32, 1.5, 2.5, 3.5].into_iter().enumerate() {
            scene.add(
                format!("Deck {}{}", (b'A' + iy as u8) as char, ix + 1),
                ObjectKind::LibraryItem { item: DECK.into() },
                Transform::from_translation(Vec3::new(x, y, 0.0)),
            );
        }
    }
    // Trusses (run along +X from their origin).
    for (name, y) in [("Front truss", -0.5f32), ("Back truss", 4.5)] {
        for (i, x) in [-4.0f32, 0.0].into_iter().enumerate() {
            scene.add(
                format!("{name} {}", i + 1),
                ObjectKind::LibraryItem {
                    item: TRUSS_4M.into(),
                },
                Transform::from_translation(Vec3::new(x, y, TRUSS_HEIGHT)),
            );
        }
    }
    let hang_z = TRUSS_HEIGHT - TRUSS_WIDTH * 0.5;
    let mut fid = 101;
    // Front truss: alternating spot / wash.
    for (i, x) in [-3.5f32, -2.5, -1.5, -0.5, 0.5, 1.5, 2.5, 3.5]
        .into_iter()
        .enumerate()
    {
        let (ty, label) = if i % 2 == 0 {
            (SPOT, "Spot")
        } else {
            (WASH, "Wash")
        };
        add_fixture(
            &mut scene,
            profiles,
            format!("{label} {}", i / 2 + 1),
            ty,
            fid,
            Transform::from_translation(Vec3::new(x, -0.5, hang_z)),
        );
        fid += 1;
    }
    // Back truss: LED pars tilted 30° towards the audience.
    fid = 201;
    for (i, x) in [-3.75f32, -2.25, -0.75, 0.75, 2.25, 3.75]
        .into_iter()
        .enumerate()
    {
        add_fixture(
            &mut scene,
            profiles,
            format!("Par {}", i + 1),
            PAR,
            fid,
            Transform {
                translation: Vec3::new(x, 4.5, hang_z),
                rotation: Quat::from_rotation_x((-30f32).to_radians()),
                scale: Vec3::ONE,
            },
        );
        fid += 1;
    }
    scene
}

/// Source id of the demo generator in the DMX store.
pub const DEMO_SOURCE: SourceId = SourceId::Local(0xDE30);
/// Priority below the sACN default (100) so a real console takes over.
pub const DEMO_PRIORITY: u8 = 50;

fn hue_to_linear_rgb(h: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let x = 1.0 - ((h % 2.0) - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    [r, g, b]
}

/// Look of fixture number `index` of type `fixture_type` at time `t`.
pub fn demo_look(fixture_type: &str, index: usize, t: f32) -> Look {
    let phase = index as f32 * 0.7;
    let mut l = Look {
        intensity: 1.0,
        pan_deg: 0.0,
        tilt_deg: 0.0,
        color: [1.0; 3],
        zoom_deg: None,
    };
    if fixture_type.contains("par") || !fixture_type.contains("moving") {
        l.intensity = 0.55 + 0.45 * (t * 1.3 + phase).sin();
        l.color = hue_to_linear_rgb(t * 0.05 + index as f32 * 0.12);
    } else {
        l.pan_deg = 35.0 * (t * 0.45 + phase).sin();
        l.tilt_deg = 28.0 + 22.0 * (t * 0.6 + phase * 1.3).sin();
        if fixture_type.contains("wash") {
            l.color = hue_to_linear_rgb(t * 0.08 + index as f32 * 0.25);
            l.zoom_deg = Some(22.0 + 10.0 * (t * 0.3).sin());
        } else {
            // Pastel spots: mix the chase towards white.
            l.color =
                hue_to_linear_rgb(0.55 + t * 0.03 + index as f32 * 0.05).map(|c| 0.5 + 0.5 * c);
            l.zoom_deg = Some(14.0);
        }
    }
    l
}

/// Generates DMX for all patched fixtures of `scene` at time `t` and submits
/// it to `store` as [`DEMO_SOURCE`]. Fixtures whose GDTF has not loaded yet
/// are skipped.
pub fn generate(
    scene: &Scene,
    profiles: &FixtureProfiles,
    store: &DmxStore,
    t: f32,
    now: Duration,
) {
    let mut universes: std::collections::BTreeMap<UniverseId, [u8; 512]> = Default::default();
    let mut counters: std::collections::HashMap<&str, usize> = Default::default();
    for o in scene.fixtures() {
        let ObjectKind::Fixture {
            fixture_type,
            mode,
            address: Some(addr),
            ..
        } = &o.kind
        else {
            continue;
        };
        let idx = counters.entry(fixture_type.as_str()).or_default();
        let look = demo_look(fixture_type, *idx, t);
        *idx += 1;
        let Some(profile) = profiles.peek(fixture_type, mode) else {
            continue;
        };
        let Some(writer) = &profile.writer else {
            continue;
        };
        let buf = universes.entry(addr.universe).or_insert([0u8; 512]);
        writer.write_look(&look, buf, addr.slot());
    }
    for (u, data) in &universes {
        store.submit_at(DEMO_SOURCE, *u, data, DEMO_PRIORITY, now);
    }
}

/// Removes the demo source from all universes. A blackout frame is sent
/// first so that "hold last look" does not freeze the demo look when no
/// other source is present.
pub fn stop(store: &DmxStore) {
    for u in store.universes() {
        store.submit(DEMO_SOURCE, u, &[0u8; 512], DEMO_PRIORITY);
        store.remove_source(DEMO_SOURCE, u);
    }
}

/// Load the bundled generic fixture profiles synchronously from an assets
/// directory on disk (native only), so footprints and the demo generator
/// are available from the first frame.
#[cfg(not(target_arch = "wasm32"))]
pub fn preload_generic_profiles(assets_dir: &std::path::Path, profiles: &mut FixtureProfiles) {
    use by_render::integration::{FixtureProfile, fixture_asset_path};
    for (id, _, mode) in GENERIC_FIXTURES {
        let path = assets_dir.join(fixture_asset_path(id));
        match std::fs::read(&path) {
            Ok(bytes) => match by_gdtf::FixtureType::from_gdtf_bytes(&bytes) {
                Ok(ft) => {
                    profiles.insert(FixtureProfile::from_gdtf(id, mode, std::sync::Arc::new(ft)))
                }
                Err(e) => tracing::warn!("{}: {e}", path.display()),
            },
            Err(e) => tracing::warn!("{}: {e}", path.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profiles() -> FixtureProfiles {
        let mut p = FixtureProfiles::default();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        preload_generic_profiles(&dir, &mut p);
        p
    }

    #[test]
    fn demo_scene_is_patched_without_overlap() {
        let profiles = profiles();
        let scene = demo_scene(&profiles);
        assert_eq!(scene.fixtures().count(), 14);
        let mut used = [false; 512];
        for o in scene.fixtures() {
            let ObjectKind::Fixture {
                fixture_type,
                mode,
                address: Some(a),
                ..
            } = &o.kind
            else {
                panic!("unpatched fixture {}", o.name);
            };
            assert_eq!(a.universe, UniverseId(0));
            let profile = profiles.peek(fixture_type, mode).expect("profile loaded");
            let fp = profile.evaluator.as_ref().expect("evaluator").footprint();
            for (s, slot) in used.iter_mut().enumerate().skip(a.slot()).take(fp) {
                assert!(!*slot, "overlap at slot {s}");
                *slot = true;
            }
        }
    }

    #[test]
    fn builtin_footprints_match_loaded_profiles() {
        let profiles = profiles();
        for (id, _, mode) in GENERIC_FIXTURES {
            let placeholder = by_render::integration::FixtureProfile::placeholder(id, mode);
            assert_eq!(profiles.footprint(id, mode), placeholder.footprint, "{id}");
        }
    }

    #[test]
    fn demo_items_exist_in_catalog() {
        let catalog = by_library::Catalog::builtin();
        for o in demo_scene(&profiles()).objects {
            if let ObjectKind::LibraryItem { item } = &o.kind {
                assert!(catalog.get(item).is_some(), "missing {item}");
            }
        }
    }

    #[test]
    fn generator_lights_fixtures() {
        let profiles = profiles();
        let scene = demo_scene(&profiles);
        let store = DmxStore::new();
        generate(&scene, &profiles, &store, 1.0, Duration::from_secs(1));
        let data = store.snapshot(UniverseId(0)).expect("universe 0");
        for o in scene.fixtures() {
            let ObjectKind::Fixture {
                fixture_type,
                mode,
                address: Some(a),
                ..
            } = &o.kind
            else {
                continue;
            };
            let state = profiles
                .peek(fixture_type, mode)
                .unwrap()
                .evaluate(&data, a.slot());
            assert!(state.intensity > 0.05, "{} dark", o.name);
        }
        stop(&store);
    }
}
