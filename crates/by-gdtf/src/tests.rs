//! Tests against the built-in generic GDTF files and hand-written XML.

use crate::*;
use glam::Vec3;
use std::path::PathBuf;

fn generic_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/library/fixtures/generic")
}

pub(crate) fn load(name: &str) -> FixtureType {
    let bytes = std::fs::read(generic_dir().join(format!("{name}.gdtf"))).unwrap();
    FixtureType::from_gdtf_bytes(&bytes).unwrap()
}

const ALL: &[&str] = &[
    "generic-moving-spot",
    "generic-moving-wash",
    "generic-led-par",
    "generic-blinder",
    "generic-strobe",
];

#[test]
fn generic_fixtures_parse_without_warnings_and_match_sources() {
    for name in ALL {
        let bytes = std::fs::read(generic_dir().join(format!("{name}.gdtf"))).unwrap();
        let files = read_zip(&bytes).unwrap();
        let src =
            std::fs::read(generic_dir().join("src").join(name).join("description.xml")).unwrap();
        assert_eq!(
            files["description.xml"], src,
            "{name}.gdtf is stale: run `cargo run -p by-gdtf --example pack_generic_fixtures`"
        );
        let ft = FixtureType::from_gdtf_bytes(&bytes).unwrap();
        assert!(ft.warnings.is_empty(), "{name}: {:?}", ft.warnings);
        assert_eq!(ft.manufacturer, "Generic");
        assert_eq!(ft.data_version, "1.2");
        assert!(!ft.dmx_modes.is_empty());
        for m in &ft.dmx_modes {
            assert!(ft.mode_footprint(&m.name).unwrap() > 0);
            assert!(!ft.beams(m).is_empty(), "{name}/{}: no beam", m.name);
        }
    }
}

#[test]
fn moving_spot_structure() {
    let ft = load("generic-moving-spot");
    assert_eq!(ft.name, "Generic Moving Spot");
    assert_eq!(ft.short_name, "GenSpot");
    assert_eq!(ft.fixture_type_id, "8a6e4f1c-3b2d-4c5e-9f10-2a3b4c5d6e01");
    assert_eq!(
        ft.attribute_definitions.get("Pan").unwrap().physical_unit,
        PhysicalUnit::Angle
    );
    assert!(ft.attribute_definitions.feature_groups.len() >= 5);

    // Wheels.
    let cw = ft.wheel("Color1").unwrap();
    assert_eq!(cw.slots.len(), 8);
    let red = cw.slot(2).unwrap();
    assert_eq!(red.name, "Red");
    let rgb = red.color.to_linear_srgb_normalized();
    assert!(rgb[0] > 0.99 && rgb[1] < 0.02 && rgb[2] < 0.02, "{rgb:?}");
    let gw = ft.wheel("Gobo1").unwrap();
    assert!(gw.slot(1).unwrap().is_open());
    let star = gw.slot(3).unwrap();
    assert_eq!(star.media_file_name.as_deref(), Some("gobo_star"));
    let (path, png) = ft.wheel_image("gobo_star").unwrap();
    assert_eq!(path, "wheels/gobo_star.png");
    assert_eq!(&png[1..4], b"PNG");
    assert_eq!(ft.wheel("Prism1").unwrap().slot(2).unwrap().facets.len(), 3);

    // Models.
    let base = ft.model("Base").unwrap();
    assert!((base.length - 0.49).abs() < 1e-6);
    assert_eq!(base.file.as_deref(), Some("generic_spot_base"));
    assert_eq!(base.primitive_type, PrimitiveType::Base);

    // Mode / channels.
    let mode = ft.mode("standard").unwrap();
    assert_eq!(mode.name, "Standard");
    assert_eq!(ft.mode_footprint("Standard"), Some(19));
    assert_eq!(mode.direct_footprint(), 19);
    let pan = mode.channel_by_name("Yoke_Pan").unwrap();
    assert_eq!(pan.offset, vec![1, 2]);
    assert_eq!(pan.bytes(), 2);
    assert_eq!(pan.default_value(), 32768);
    let f = pan.initial().unwrap();
    assert_eq!((f.physical_from, f.physical_to), (-270.0, 270.0));
    let shutter = mode.channel_for_attribute("Shutter1").unwrap();
    assert_eq!(shutter.functions().count(), 4);
    assert_eq!(shutter.initial().unwrap().name, "Open");
    assert_eq!(shutter.default_value(), 32);
    let strobe = shutter
        .functions()
        .find(|f| f.attribute == "Shutter1Strobe")
        .unwrap();
    assert_eq!(strobe.dmx_from, DmxValue::new(64, 1));
    let cw_fn = mode
        .channel_for_attribute("Color1")
        .unwrap()
        .initial()
        .unwrap();
    assert_eq!(cw_fn.wheel.as_deref(), Some("Color1"));
    assert_eq!(cw_fn.channel_sets[1].wheel_slot_index, Some(2));

    // Geometry.
    assert_eq!(mode.geometry_for_attribute("Pan"), Some("Yoke"));
    assert!(ft.axis_for_attribute(mode, "Pan").is_some());
    assert!(ft.axis_for_attribute(mode, "Tilt").is_some());
    assert!(ft.axis_for_attribute(mode, "Dimmer").is_none());
    let beams = ft.beams(mode);
    assert_eq!(beams.len(), 1);
    let (inst, beam) = &beams[0];
    assert_eq!(inst.path, "Base/Yoke/Head/Beam");
    assert_eq!(beam.beam_type, BeamType::Spot);
    assert_eq!(beam.beam_angle, 25.0);
    assert!((beam.beam_radius - 0.06).abs() < 1e-6);
    let p = inst.transform.transform_point3(Vec3::ZERO);
    assert!((p - Vec3::new(0.0, 0.0, -0.64)).length() < 1e-5, "{p}");
    let insts = ft.geometry_instances(mode);
    assert_eq!(insts.len(), 4);
    assert_eq!(insts[3].parent, Some(2));
}

#[test]
fn wash_modes() {
    let ft = load("generic-moving-wash");
    assert_eq!(ft.mode_footprint("Standard"), Some(12));
    assert_eq!(ft.mode_footprint("Basic"), Some(9));
    assert_eq!(ft.mode_footprint("nope"), None);
    assert_eq!(ft.physical_descriptions.emitters.len(), 4);
    let red = ft.physical_descriptions.emitter("Red").unwrap();
    assert_eq!(red.dominant_wave_length, Some(625.0));
}

#[test]
fn led_par_virtual_dimmer() {
    let ft = load("generic-led-par");
    assert_eq!(ft.mode_footprint("5ch"), Some(5));
    assert_eq!(ft.mode_footprint("4ch"), Some(4));
    let m = ft.mode("4ch").unwrap();
    let dim = m.channel_for_attribute("Dimmer").unwrap();
    assert!(dim.is_virtual());
    assert_eq!(dim.default_value(), 255);
    assert_eq!(m.relations.len(), 4);
    assert_eq!(m.relations[0].master, "Beam_Dimmer");
    assert_eq!(m.relations[0].follower, "Beam_ColorAdd_R.ColorAdd_R.Red");
    assert_eq!(m.relations[0].relation_type, "Multiply");
}

#[test]
fn blinder_geometry_references() {
    let ft = load("generic-blinder");
    let m = ft.mode("2ch").unwrap();
    assert_eq!(ft.mode_footprint("2ch"), Some(2));
    assert_eq!(ft.mode_footprint("1ch"), Some(1));
    let chans = ft.mode_channels(m);
    assert_eq!(chans.len(), 2);
    assert_eq!(chans[0].offsets, vec![1]);
    assert_eq!(chans[1].offsets, vec![2]);
    assert_eq!(chans[0].reference.as_deref(), Some("Cell 1"));
    assert_eq!(chans[1].cell, Some(1));
    let beams = ft.beams(m);
    assert_eq!(beams.len(), 2);
    assert_eq!(beams[0].0.path, "Body/Cell 1/Beam");
    assert_eq!(beams[0].0.cell, Some(0));
    let p = beams[1].0.transform.transform_point3(Vec3::ZERO);
    assert!((p - Vec3::new(0.12, 0.0, -0.06)).length() < 1e-5, "{p}");
    assert_eq!(beams[0].1.lamp_type, "Tungsten");
}

#[test]
fn messy_xml_is_tolerated() {
    // GDTF 1.0 style channel (Coarse/Fine, channel Default), unknown
    // elements and attributes, missing optional values, odd geometry.
    let xml = r#"<?xml version="1.0"?>
<GDTF DataVersion="1.0" Vendor="x">
  <FixtureType Name="Old" Manufacturer="M" Extra="1">
    <SomethingNew/>
    <Geometries>
      <Geometry Name="Body" Position="garbage">
        <FancyThing Name="New"><Beam Name="B" BeamAngle="12"/></FancyThing>
      </Geometry>
    </Geometries>
    <DMXModes>
      <DMXMode Name="M1" Geometry="Body">
        <DMXChannels>
          <DMXChannel DMXBreak="1" Coarse="1" Fine="2" Default="65535/2" Geometry="Body">
            <LogicalChannel Attribute="Dimmer">
              <ChannelFunction Attribute="Dimmer" DMXFrom="0/1"/>
            </LogicalChannel>
          </DMXChannel>
          <DMXChannel Geometry="Missing" Offset="None">
            <LogicalChannel Attribute="Foo"><ChannelFunction Wheel="Nope"/></LogicalChannel>
          </DMXChannel>
        </DMXChannels>
        <Relations><Relation Name="R" Master="Body_Nope" Follower="Body_Dimmer" Type="Multiply"/></Relations>
      </DMXMode>
    </DMXModes>
  </FixtureType>
</GDTF>"#;
    let ft = FixtureType::from_description_xml(xml).unwrap();
    let m = ft.mode("M1").unwrap();
    let c = &m.channels[0];
    assert_eq!(c.offset, vec![1, 2]);
    assert_eq!(c.default_value(), 65535);
    let f = c.initial().unwrap();
    assert_eq!(f.name, "Dimmer 1");
    assert_eq!((f.physical_from, f.physical_to), (0.0, 1.0));
    assert!(m.channels[1].is_virtual());
    assert_eq!(m.channels[1].initial().unwrap().attribute, "NoFeature");
    let b = ft.find_geometry("B").unwrap().beam().unwrap();
    assert_eq!(b.beam_angle, 12.0);
    assert_eq!(b.field_angle, 12.0);
    assert_eq!(ft.mode_footprint("M1"), Some(2));
    let w = ft.warnings.join("\n");
    assert!(w.contains("invalid Position"), "{w}");
    assert!(w.contains("unknown wheel"), "{w}");
    assert!(w.contains("unknown geometry"), "{w}");
    assert!(w.contains("FancyThing"), "{w}");
    assert!(w.contains("relation \"R\" master"), "{w}");
    assert!(!w.contains("follower"), "{w}");
}

#[test]
fn errors_are_descriptive() {
    assert!(matches!(
        FixtureType::from_gdtf_bytes(b"not a zip"),
        Err(GdtfError::Zip(_))
    ));
    let z = write_zip(&[("other.xml", b"<a/>")]).unwrap();
    assert_eq!(
        FixtureType::from_gdtf_bytes(&z),
        Err(GdtfError::MissingFile("description.xml".into()))
    );
    assert!(matches!(
        FixtureType::from_description_xml("<Foo/>"),
        Err(GdtfError::MissingElement(_))
    ));
    assert!(matches!(
        FixtureType::from_description_xml("<GDTF/>"),
        Err(GdtfError::MissingElement(_))
    ));
    assert!(matches!(
        FixtureType::from_description_xml("<GDTF><FixtureType Name=\"x></GDTF>"),
        Err(GdtfError::Xml { .. })
    ));
    // Case-insensitive description.xml name.
    let z = write_zip(&[("Description.xml", b"<GDTF><FixtureType Name=\"x\"/></GDTF>")]).unwrap();
    assert_eq!(FixtureType::from_gdtf_bytes(&z).unwrap().name, "x");
}

#[test]
fn generic_fixtures_have_fitting_glb_models() {
    for name in ALL {
        let ft = load(name);
        let src = generic_dir().join("src").join(name);
        let mut with_file = 0;
        for model in &ft.models {
            let Some(file) = &model.file else { continue };
            with_file += 1;
            let (path, bytes) = ft.model_file(model).unwrap();
            assert_eq!(path, format!("models/gltf/{file}.glb"));
            assert_eq!(
                std::fs::read(src.join(path)).unwrap(),
                bytes,
                "{name}/{path} is stale: rerun the packer"
            );
            assert!(bytes.len() < 300_000);
            let mesh = ft.model_mesh(model).unwrap().unwrap();
            assert!(mesh.triangle_count() > 50, "{name}/{}", model.name);
            let (lo, hi) = mesh.bounds().unwrap();
            let dims = Vec3::new(model.length, model.width, model.height);
            assert!(
                (hi - lo - dims).abs().max_element() < 1e-4,
                "{name}/{}: {:?} vs {dims:?}",
                model.name,
                hi - lo
            );
        }
        assert!(with_file >= 1, "{name}: no model files");
    }
    // Head of the spot: tilt axis at the origin, lens at the bottom.
    let ft = load("generic-moving-spot");
    let head = ft.model_mesh(ft.model("Head").unwrap()).unwrap().unwrap();
    let (lo, hi) = head.bounds().unwrap();
    assert!(lo.z < -0.19 && hi.z > 0.15, "{lo} {hi}");
    assert!(head.parts.iter().any(|p| {
        p.material
            .as_ref()
            .is_some_and(|m| m.metallic > 0.8 && m.roughness < 0.1)
    }));
}

#[test]
fn model_file_prefers_glb_and_falls_back_to_3ds() {
    let mut ft = load("generic-led-par");
    let model = ft.model("Body").unwrap().clone();
    let glb = ft
        .resources
        .remove("models/gltf/generic_par_body.glb")
        .unwrap();
    assert!(ft.model_file(&model).is_none());
    // A 3DS version of the same mesh in millimeters.
    let mut mesh = crate::ModelMesh::from_glb(&glb).unwrap();
    mesh.scale(Vec3::splat(1000.0));
    ft.resources.insert(
        "models/3ds/generic_par_body.3ds".into(),
        crate::model_mesh::write_3ds(&mesh),
    );
    ft.resources
        .insert("models/svg/generic_par_body.svg".into(), b"<svg/>".to_vec());
    let (path, _) = ft.model_file(&model).unwrap();
    assert_eq!(path, "models/3ds/generic_par_body.3ds");
    let loaded = ft.model_mesh(&model).unwrap().unwrap();
    let (lo, hi) = loaded.bounds().unwrap();
    let dims = Vec3::new(model.length, model.width, model.height);
    assert!((hi - lo - dims).abs().max_element() < 1e-4);
    ft.resources
        .insert("models/gltf/generic_par_body.glb".into(), glb);
    assert_eq!(
        ft.model_file(&model).unwrap().0,
        "models/gltf/generic_par_body.glb"
    );
}
