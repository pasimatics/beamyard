//! Evaluator tests using the built-in generic GDTF files.

use crate::*;
use by_gdtf::FixtureType;
use std::path::PathBuf;

fn load(name: &str) -> FixtureType {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/library/fixtures/generic")
        .join(format!("{name}.gdtf"));
    FixtureType::from_gdtf_bytes(&std::fs::read(p).unwrap()).unwrap()
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-2
}

fn approx3(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| approx(*x, y))
}

/// Universe with `values` written from 1-based `start` channel.
fn uni(start: usize, values: &[(usize, u8)]) -> [u8; 512] {
    let mut u = [0u8; 512];
    for &(ch, v) in values {
        u[start - 1 + ch - 1] = v;
    }
    u
}

#[test]
fn unknown_mode() {
    let ft = load("generic-led-par");
    let err = FixtureEvaluator::new(&ft, "nope").unwrap_err();
    assert!(err.to_string().contains("5ch"), "{err}");
}

#[test]
fn spot_pan_tilt_16bit() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    assert_eq!(e.footprint(), 19);
    assert_eq!(e.pan_axis(), Some("Yoke"));
    assert_eq!(e.tilt_axis(), Some("Head"));
    // Pan 50 % (0x8000) → 0° of a -270..270 range, i.e. 270° from the
    // left end stop; full → +270.
    let u = uni(1, &[(1, 0x80), (2, 0x00), (3, 0xFF), (4, 0xFF)]);
    let s = e.evaluate(&u, 0);
    assert!(approx(s.pan_deg - (-270.0), 270.0), "{}", s.pan_deg);
    assert!(approx(s.tilt_deg, 135.0), "{}", s.tilt_deg);
    // Fine byte matters.
    let u = uni(1, &[(1, 0x00), (2, 0x01)]);
    let s = e.evaluate(&u, 0);
    assert!(approx(s.pan_deg, -270.0 + 540.0 / 65535.0));
    // Start slot offset.
    let u = uni(101, &[(1, 0xFF), (2, 0xFF)]);
    assert!(approx(e.evaluate(&u, 100).pan_deg, 270.0));
}

#[test]
fn spot_dimmer_shutter_strobe() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    let s = e.evaluate(&uni(1, &[(5, 255), (6, 255), (7, 40)]), 0);
    assert!(approx(s.intensity, 1.0));
    assert_eq!(s.shutter, Shutter::Open);
    assert!(approx3(s.color, [1.0, 1.0, 1.0]), "{:?}", s.color);
    let s = e.evaluate(&uni(1, &[(5, 128), (7, 0)]), 0);
    assert!(approx(s.intensity, 0.5));
    assert_eq!(s.shutter, Shutter::Closed);
    let s = e.evaluate(&uni(1, &[(7, 64)]), 0);
    assert_eq!(s.shutter, Shutter::Strobe { hz: 1.0 });
    let s = e.evaluate(&uni(1, &[(7, 127)]), 0);
    assert_eq!(s.shutter, Shutter::Strobe { hz: 20.0 });
    let s = e.evaluate(&uni(1, &[(7, 200)]), 0);
    assert_eq!(s.shutter, Shutter::Open);
}

#[test]
fn spot_cmy_wheel_cto() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    // Full magenta + yellow flags → red.
    let s = e.evaluate(&uni(1, &[(9, 255), (10, 255)]), 0);
    assert!(approx3(s.color, [1.0, 0.0, 0.0]), "{:?}", s.color);
    // Color wheel slot 2 (Red, DMX 8..15).
    let s = e.evaluate(&uni(1, &[(11, 10)]), 0);
    assert!(
        s.color[0] > 0.99 && s.color[1] < 0.03 && s.color[2] < 0.03,
        "{:?}",
        s.color
    );
    // Blue slot.
    let s = e.evaluate(&uni(1, &[(11, 50)]), 0);
    assert!(s.color[2] > 0.99 && s.color[0] < 0.1, "{:?}", s.color);
    // Wheel spin range: no slot color.
    let s = e.evaluate(&uni(1, &[(11, 200)]), 0);
    assert!(approx3(s.color, [1.0; 3]));
    // CTO full: warm.
    let s = e.evaluate(&uni(1, &[(12, 255)]), 0);
    assert!(approx(s.color[0], 1.0) && s.color[2] < 0.7, "{:?}", s.color);
}

#[test]
fn spot_gobo_prism_zoom_focus_frost() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    let s = e.evaluate(&uni(1, &[]), 0);
    assert_eq!(s.gobo, None);
    assert_eq!(s.prism, None);
    assert!(approx(s.zoom_deg, 10.0));
    let s = e.evaluate(
        &uni(
            1,
            &[
                (13, 18),
                (14, 127),
                (15, 200),
                (16, 255),
                (17, 255),
                (18, 128),
            ],
        ),
        0,
    );
    let g = s.gobo.unwrap();
    assert_eq!(g.wheel, "Gobo1");
    assert_eq!(g.slot, 3);
    assert_eq!(g.name, "Star");
    assert_eq!(g.media_file.as_deref(), Some("gobo_star"));
    assert!(ft.wheel_image("gobo_star").is_some());
    assert!(approx(s.gobo_rotation_deg, 360.0));
    assert_eq!(s.gobo_spin_dps, 0.0);
    assert_eq!(s.prism, Some(3));
    assert!(approx(s.zoom_deg, 40.0));
    assert!(approx(s.focus, 1.0));
    assert!(approx(s.frost, 128.0 / 255.0));
    // Continuous gobo rotation.
    let s = e.evaluate(&uni(1, &[(14, 255)]), 0);
    assert!(approx(s.gobo_spin_dps, 180.0));
    assert!(approx(s.gobo_rotation_deg, 0.0));
}

#[test]
fn wash_rgbw_and_modes() {
    let ft = load("generic-moving-wash");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    assert_eq!(e.footprint(), 12);
    let s = e.evaluate(&uni(1, &[(5, 255), (6, 255), (7, 20), (8, 255)]), 0);
    assert!(approx(s.intensity, 1.0));
    assert!(approx3(s.color, [1.0, 0.0, 0.0]), "{:?}", s.color);
    // RGBW all full: white, not over-range.
    let s = e.evaluate(&uni(1, &[(8, 255), (9, 255), (10, 255), (11, 255)]), 0);
    assert!(approx3(s.color, [1.0; 3]));
    // Red + white → pink.
    let s = e.evaluate(&uni(1, &[(8, 255), (11, 255)]), 0);
    assert!(approx3(s.color, [1.0, 0.5, 0.5]), "{:?}", s.color);
    // Zoom 8..50.
    let s = e.evaluate(&uni(1, &[(12, 255)]), 0);
    assert!(approx(s.zoom_deg, 50.0));

    let b = FixtureEvaluator::new(&ft, "basic").unwrap();
    assert_eq!(b.footprint(), 9);
    let s = b.evaluate(&uni(1, &[(1, 255), (3, 255), (4, 20), (6, 255)]), 0);
    assert!(approx(s.pan_deg, 270.0));
    assert!(approx(s.intensity, 1.0));
    assert!(approx3(s.color, [0.0, 1.0, 0.0]));
    assert_eq!(s.prism, None);
}

#[test]
fn led_par_red_full() {
    let ft = load("generic-led-par");
    let e = FixtureEvaluator::new(&ft, "5ch").unwrap();
    assert_eq!(e.footprint(), 5);
    let s = e.evaluate(&uni(1, &[(1, 255), (2, 255)]), 0);
    assert!(approx(s.intensity, 1.0));
    assert!(approx3(s.color, [1.0, 0.0, 0.0]), "{:?}", s.color);
    assert!(approx(s.zoom_deg, 25.0)); // fixed beam from geometry
    assert_eq!(s.pan_deg, 0.0); // no pan channel
    assert_eq!(s.shutter, Shutter::Open);
    assert!(s.cells.is_empty());
    // Dimmer at zero: dark.
    let s = e.evaluate(&uni(1, &[(2, 255)]), 0);
    assert_eq!(s.intensity, 0.0);
}

#[test]
fn led_par_virtual_dimmer() {
    let ft = load("generic-led-par");
    let e = FixtureEvaluator::new(&ft, "4ch").unwrap();
    assert_eq!(e.footprint(), 4);
    // Virtual dimmer (default full) multiplies RGBW through relations;
    // intensity is the brightest emitter.
    let s = e.evaluate(&uni(1, &[(1, 255)]), 0);
    assert!(approx(s.intensity, 1.0));
    assert!(approx3(s.color, [1.0, 0.0, 0.0]));
    let s = e.evaluate(&uni(1, &[(1, 128)]), 0);
    assert!(approx(s.intensity, 128.0 / 255.0));
    assert!(approx3(s.color, [1.0, 0.0, 0.0]));
}

#[test]
fn blinder_cells() {
    let ft = load("generic-blinder");
    let e = FixtureEvaluator::new(&ft, "2ch").unwrap();
    assert_eq!(e.footprint(), 2);
    assert_eq!(e.cell_names(), ["Cell 1", "Cell 2"]);
    let s = e.evaluate(&uni(10, &[(1, 255), (2, 51)]), 9);
    assert_eq!(s.cells.len(), 2);
    assert_eq!(s.cells[0].geometry, "Cell 1");
    assert!(approx(s.cells[0].intensity, 1.0));
    assert!(approx(s.cells[1].intensity, 0.2));
    assert!(approx(s.intensity, 1.0));
    // Tungsten 3000 K: warm color.
    assert!(s.cells[0].color[0] > s.cells[0].color[2]);
    assert!(approx(s.zoom_deg, 60.0));

    let e = FixtureEvaluator::new(&ft, "1ch").unwrap();
    let s = e.evaluate(&uni(1, &[(1, 128)]), 0);
    assert_eq!(s.cells.len(), 2);
    assert!(s.cells.iter().all(|c| approx(c.intensity, 0.5)));
    assert!(approx(s.intensity, 0.5));
}

#[test]
fn strobe_rate() {
    let ft = load("generic-strobe");
    let e = FixtureEvaluator::new(&ft, "2ch").unwrap();
    let s = e.evaluate(&uni(1, &[(1, 255), (2, 5)]), 0);
    assert_eq!(s.shutter, Shutter::Open);
    assert!(s.strobe_visible(0.3));
    let s = e.evaluate(&uni(1, &[(1, 255), (2, 255)]), 0);
    assert_eq!(s.shutter, Shutter::Strobe { hz: 25.0 });
    assert!(s.strobe_visible(0.0));
    assert!(!s.strobe_visible(0.03));
    assert_eq!(s.output(0.03), 0.0);
}

#[test]
fn near_end_of_universe_does_not_panic() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    let u = [255u8; 512];
    let s = e.evaluate(&u, 505);
    assert!(approx(s.pan_deg, 270.0));
    assert_eq!(s.frost, 0.0); // beyond slot 512 reads as 0
}

#[test]
fn mode_master_selects_function() {
    // Channel 2's meaning depends on channel 1 (ModeMaster).
    let xml = r#"<GDTF DataVersion="1.1"><FixtureType Name="MM">
  <Geometries><Geometry Name="Body"><Beam Name="Beam"/></Geometry></Geometries>
  <DMXModes><DMXMode Name="M" Geometry="Body"><DMXChannels>
    <DMXChannel Offset="1" Geometry="Beam"><LogicalChannel Attribute="Control1">
      <ChannelFunction Name="Ctl" Attribute="Control1" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
    <DMXChannel Offset="2" Geometry="Beam"><LogicalChannel Attribute="Dimmer">
      <ChannelFunction Name="Dim" Attribute="Dimmer" DMXFrom="0/1" ModeMaster="Beam_Control1" ModeFrom="0/1" ModeTo="127/1"/>
      <ChannelFunction Name="Zoom" Attribute="Zoom" DMXFrom="0/1" PhysicalFrom="5" PhysicalTo="55" ModeMaster="Beam_Control1" ModeFrom="128/1" ModeTo="255/1"/>
    </LogicalChannel></DMXChannel>
  </DMXChannels></DMXMode></DMXModes></FixtureType></GDTF>"#;
    let ft = FixtureType::from_description_xml(xml).unwrap();
    let e = FixtureEvaluator::new(&ft, "M").unwrap();
    let s = e.evaluate(&uni(1, &[(1, 0), (2, 255)]), 0);
    assert!(approx(s.intensity, 1.0));
    assert!(approx(s.zoom_deg, 25.0));
    let s = e.evaluate(&uni(1, &[(1, 200), (2, 255)]), 0);
    assert!(approx(s.zoom_deg, 55.0));
    assert!(approx(s.intensity, 1.0)); // no dimmer active → full
}

#[test]
fn spot_color_wheel_scroll_split_and_spin() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    // Exact slot via channel set: no split.
    let s = e.evaluate(&uni(1, &[(11, 10)]), 0);
    assert_eq!(s.color_split, None);
    assert_eq!(s.color_wheel_spin_dps, 0.0);
    // Scroll range 64..127 maps to wheel position 1..9 (wrapping).
    // Position 2.5: half way between Red (2) and Orange (3).
    let v = 64 + ((1.5 / 8.0) * 63.0_f32).round() as usize; // ≈ 76
    let s = e.evaluate(&uni(1, &[(11, v as u8)]), 0);
    let split = s.color_split.expect("split color");
    assert!(split.from[0] > 0.99 && split.from[1] < 0.03, "{split:?}");
    assert!(split.to[1] > 0.1, "{split:?}"); // orange has some green
    assert!((split.position - 0.5).abs() < 0.1, "{split:?}");
    // Blended color sits between both.
    assert!(s.color[1] > split.from[1] && s.color[1] < split.to[1]);
    // Scroll start: exactly Open (white), no split.
    let s = e.evaluate(&uni(1, &[(11, 64)]), 0);
    assert_eq!(s.color_split, None);
    assert!(approx3(s.color, [1.0; 3]));
    // Near the end the wheel wraps from Magenta (8) back to Open (1).
    let s = e.evaluate(&uni(1, &[(11, 123)]), 0);
    let split = s.color_split.unwrap();
    assert!(approx3(split.to, [1.0; 3]), "{split:?}");
    // Spin: full speed one way, no slot color.
    let s = e.evaluate(&uni(1, &[(11, 255)]), 0);
    assert!(approx(s.color_wheel_spin_dps, 360.0));
    assert_eq!(s.color_split, None);
    assert!(approx3(s.color, [1.0; 3]));
}

#[test]
fn spot_prism_rotation() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    let s = e.evaluate(&uni(1, &[(15, 200), (19, 127)]), 0);
    assert_eq!(s.prism, Some(3));
    assert!(approx(s.prism_rotation_deg, 360.0));
    assert_eq!(s.prism_spin_dps, 0.0);
    let s = e.evaluate(&uni(1, &[(15, 200), (19, 128)]), 0);
    assert!(approx(s.prism_spin_dps, -180.0));
    assert_eq!(s.prism_rotation_deg, 0.0);
    assert_eq!(s.prism_wheel_spin_dps, 0.0);
}

#[test]
fn spot_gobo_wheel_spin_and_shake() {
    let ft = load("generic-moving-spot");
    let e = FixtureEvaluator::new(&ft, "Standard").unwrap();
    let s = e.evaluate(&uni(1, &[(13, 18)]), 0);
    assert_eq!(s.gobo_shake_hz, 0.0);
    assert_eq!(s.gobo_wheel_spin_dps, 0.0);
    // Star shake (72..79), slow end.
    let s = e.evaluate(&uni(1, &[(13, 72)]), 0);
    assert_eq!(s.gobo.as_ref().unwrap().name, "Star");
    assert!(approx(s.gobo_shake_hz, 1.0));
    let s = e.evaluate(&uni(1, &[(13, 79)]), 0);
    assert!(approx(s.gobo_shake_hz, 10.0));
    // Wheel spin is distinct from gobo rotation.
    let s = e.evaluate(&uni(1, &[(13, 255), (14, 255)]), 0);
    assert_eq!(s.gobo, None);
    assert!(approx(s.gobo_wheel_spin_dps, 360.0));
    assert!(approx(s.gobo_spin_dps, 180.0));
}

const MULTI_BEAM: &str = r#"<GDTF DataVersion="1.1"><FixtureType Name="Bar">
  <Geometries>
    <Geometry Name="Body">
      <Beam Name="Pixel 1" Position="{1,0,0,-0.1}{0,1,0,0}{0,0,1,0}{0,0,0,1}" BeamAngle="15"/>
      <Beam Name="Pixel 2" Position="{1,0,0,0.1}{0,1,0,0}{0,0,1,0}{0,0,0,1}" BeamAngle="15"/>
    </Geometry>
  </Geometries>
  <DMXModes><DMXMode Name="M" Geometry="Body"><DMXChannels>
    <DMXChannel Offset="1" Geometry="Body"><LogicalChannel Attribute="Dimmer">
      <ChannelFunction Name="Dim" Attribute="Dimmer" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
    <DMXChannel Offset="2" Geometry="Pixel 1"><LogicalChannel Attribute="ColorAdd_R">
      <ChannelFunction Name="R" Attribute="ColorAdd_R" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
    <DMXChannel Offset="3" Geometry="Pixel 1"><LogicalChannel Attribute="ColorAdd_B">
      <ChannelFunction Name="B" Attribute="ColorAdd_B" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
    <DMXChannel Offset="4" Geometry="Pixel 2"><LogicalChannel Attribute="ColorAdd_R">
      <ChannelFunction Name="R" Attribute="ColorAdd_R" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
    <DMXChannel Offset="5" Geometry="Pixel 2"><LogicalChannel Attribute="ColorAdd_B">
      <ChannelFunction Name="B" Attribute="ColorAdd_B" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
  </DMXChannels></DMXMode></DMXModes></FixtureType></GDTF>"#;

#[test]
fn multiple_beams_become_cells() {
    let ft = FixtureType::from_description_xml(MULTI_BEAM).unwrap();
    let e = FixtureEvaluator::new(&ft, "M").unwrap();
    assert_eq!(e.footprint(), 5);
    assert_eq!(e.cell_names(), ["Pixel 1", "Pixel 2"]);
    let s = e.evaluate(&uni(1, &[(1, 255), (2, 255), (5, 128)]), 0);
    assert_eq!(s.cells.len(), 2);
    assert_eq!(s.cells[0].beams, ["Body/Pixel 1"]);
    assert!(approx(s.cells[0].intensity, 1.0));
    assert!(approx3(s.cells[0].color, [1.0, 0.0, 0.0]));
    assert!(approx(s.cells[1].intensity, 128.0 / 255.0));
    assert!(approx3(s.cells[1].color, [0.0, 0.0, 1.0]));
    assert!(approx(s.intensity, 1.0));
    // Master dimmer scales the cells.
    let s = e.evaluate(&uni(1, &[(1, 51), (2, 255)]), 0);
    assert!(approx(s.cells[0].intensity, 0.2));
    assert_eq!(s.cells[1].intensity, 0.0);
    assert!(approx(s.intensity, 0.2));
    assert!(approx(s.zoom_deg, 15.0));
}

#[test]
fn reference_cells_list_their_beams() {
    let ft = load("generic-blinder");
    let e = FixtureEvaluator::new(&ft, "2ch").unwrap();
    let s = e.evaluate(&uni(1, &[]), 0);
    assert_eq!(s.cells[1].beams, ["Body/Cell 2/Beam"]);
}

fn relation_fixture(rel_type: &str) -> FixtureType {
    let xml = format!(
        r#"<GDTF DataVersion="1.1"><FixtureType Name="Rel">
  <Geometries><Geometry Name="Body"><Beam Name="Beam"/></Geometry></Geometries>
  <DMXModes><DMXMode Name="M" Geometry="Body"><DMXChannels>
    <DMXChannel Offset="1" Geometry="Beam"><LogicalChannel Attribute="Dimmer">
      <ChannelFunction Name="Dim" Attribute="Dimmer" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
    <DMXChannel Offset="2" Geometry="Beam"><LogicalChannel Attribute="ColorAdd_R">
      <ChannelFunction Name="Red" Attribute="ColorAdd_R" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
    <DMXChannel Offset="3" Geometry="Beam"><LogicalChannel Attribute="ColorAdd_G">
      <ChannelFunction Name="Green" Attribute="ColorAdd_G" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
  </DMXChannels>
  <Relations>
    <Relation Name="r" Master="Beam_Dimmer" Follower="Beam_ColorAdd_R.ColorAdd_R.Red" Type="{rel_type}"/>
  </Relations>
  </DMXMode></DMXModes></FixtureType></GDTF>"#
    );
    let ft = FixtureType::from_description_xml(&xml).unwrap();
    assert!(ft.warnings.is_empty(), "{:?}", ft.warnings);
    ft
}

#[test]
fn multiply_relation() {
    let ft = relation_fixture("Multiply");
    let e = FixtureEvaluator::new(&ft, "M").unwrap();
    // Red follows the dimmer, green does not; the dimmer does not also act
    // as fixture intensity.
    let s = e.evaluate(&uni(1, &[(1, 128), (2, 255)]), 0);
    assert!(approx(s.intensity, 128.0 / 255.0), "{}", s.intensity);
    assert!(approx3(s.color, [1.0, 0.0, 0.0]));
    let s = e.evaluate(&uni(1, &[(1, 0), (2, 255), (3, 255)]), 0);
    assert!(approx(s.intensity, 1.0));
    assert!(approx3(s.color, [0.0, 1.0, 0.0]));
}

#[test]
fn override_relation() {
    let ft = relation_fixture("Override");
    let e = FixtureEvaluator::new(&ft, "M").unwrap();
    // Red takes the master's DMX value regardless of its own slot.
    let s = e.evaluate(&uni(1, &[(1, 255), (2, 0)]), 0);
    assert!(approx(s.intensity, 1.0));
    assert!(approx3(s.color, [1.0, 0.0, 0.0]));
}
