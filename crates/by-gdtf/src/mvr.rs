//! MVR (My Virtual Rig, DIN SPEC 15801) import.
//!
//! Reads `GeneralSceneDescription.xml` (layers, fixtures, trusses, scene
//! objects, symbols) and keeps the embedded `.gdtf` files and other
//! resources (3DS/glTF meshes, images) as bytes.
//!
//! Matrices are converted to [`Affine3A`] in meters (MVR stores mm).
//!
//! TODO: MVR export (writing `GeneralSceneDescription.xml` + archive).

use crate::archive::{read_zip, take_ci};
use crate::values::{ColorCie, parse_mvr_matrix};
use crate::xml::{self, Element};
use crate::{FixtureType, GdtfError};
use by_core::DmxAddress;
use glam::Affine3A;
use std::collections::BTreeMap;

/// A parsed MVR file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MvrScene {
    pub ver_major: u32,
    pub ver_minor: u32,
    pub provider: String,
    pub provider_version: String,
    pub layers: Vec<MvrLayer>,
    /// Symbol definitions from `AUXData`.
    pub symdefs: Vec<Symdef>,
    /// Embedded GDTF archives by file name (e.g. `"Generic@LED Par.gdtf"`).
    pub gdtf_files: BTreeMap<String, Vec<u8>>,
    /// All other files of the archive (meshes, images).
    pub resources: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MvrLayer {
    pub name: String,
    pub uuid: String,
    pub matrix: Affine3A,
    pub objects: Vec<MvrObject>,
}

/// Type of a scene object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MvrObjectKind {
    Fixture,
    Truss,
    SceneObject,
    Support,
    VideoScreen,
    Projector,
    GroupObject,
    FocusPoint,
    Other(String),
}

/// Reference to a mesh file inside the MVR archive.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry3D {
    pub file_name: String,
    pub matrix: Affine3A,
}

/// Instance of a [`Symdef`].
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolRef {
    pub uuid: String,
    pub symdef: String,
    pub matrix: Affine3A,
}

/// Reusable geometry definition (`AUXData/Symdef`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Symdef {
    pub name: String,
    pub uuid: String,
    pub geometries: Vec<Geometry3D>,
    pub symbols: Vec<SymbolRef>,
}

/// A DMX address as written in MVR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MvrAddress {
    /// DMX break of the GDTF mode (0-based in MVR).
    pub dmx_break: u32,
    /// 1-based MVR universe.
    pub universe: u32,
    /// 1..=512
    pub channel: u16,
}

impl MvrAddress {
    /// Parse `"<absolute>"` (1-based, `(universe-1)*512 + channel`) or
    /// `"<universe>.<channel>"`.
    pub fn parse(text: &str, dmx_break: u32) -> Option<Self> {
        let text = text.trim();
        let (universe, channel) = if let Some((u, c)) = text.split_once('.') {
            (u.trim().parse::<u32>().ok()?, c.trim().parse::<u32>().ok()?)
        } else {
            let abs: u32 = text.parse().ok()?;
            if abs == 0 {
                return None;
            }
            ((abs - 1) / 512 + 1, (abs - 1) % 512 + 1)
        };
        if !(1..=512).contains(&channel) || universe == 0 {
            return None;
        }
        Some(Self {
            dmx_break,
            universe,
            channel: channel as u16,
        })
    }

    /// Convert to Beamyard's address (0-based universe: MVR universe 1 →
    /// `UniverseId(0)`, same convention as sACN).
    pub fn to_dmx_address(self) -> Option<DmxAddress> {
        let u = u16::try_from(self.universe - 1).ok()?;
        DmxAddress::new(u, self.channel).ok()
    }
}

/// Fixture-specific data of an MVR object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MvrFixture {
    pub addresses: Vec<MvrAddress>,
    pub fixture_id: String,
    pub fixture_id_numeric: Option<u32>,
    pub unit_number: Option<u32>,
    pub custom_id: Option<u32>,
    pub color: Option<ColorCie>,
    /// UUID of a focus point.
    pub focus: Option<String>,
    /// UUID of a position.
    pub position: Option<String>,
}

/// An object in a layer (fixture, truss, scene object, group …).
#[derive(Debug, Clone, PartialEq)]
pub struct MvrObject {
    pub kind: MvrObjectKind,
    pub name: String,
    pub uuid: String,
    /// Transform relative to the parent (meters).
    pub matrix: Affine3A,
    pub classing: Option<String>,
    /// GDTF file name (may omit the `.gdtf` extension).
    pub gdtf_spec: Option<String>,
    pub gdtf_mode: Option<String>,
    /// Present for `Fixture` objects.
    pub fixture: Option<MvrFixture>,
    pub geometries: Vec<Geometry3D>,
    pub symbols: Vec<SymbolRef>,
    pub children: Vec<MvrObject>,
}

fn matrix_of(el: &Element) -> Affine3A {
    el.child_text("Matrix")
        .and_then(parse_mvr_matrix)
        .unwrap_or(Affine3A::IDENTITY)
}

fn parse_geometries(el: Option<&Element>) -> (Vec<Geometry3D>, Vec<SymbolRef>) {
    let Some(el) = el else {
        return Default::default();
    };
    let geos = el
        .children_named("Geometry3D")
        .map(|g| Geometry3D {
            file_name: g.attr_string("fileName"),
            matrix: matrix_of(g),
        })
        .collect();
    let syms = el
        .children_named("Symbol")
        .map(|s| SymbolRef {
            uuid: s.attr_string("uuid"),
            symdef: s.attr_string("symdef"),
            matrix: matrix_of(s),
        })
        .collect();
    (geos, syms)
}

fn parse_child_list(el: Option<&Element>) -> Vec<MvrObject> {
    el.map(|cl| cl.children.iter().filter_map(MvrObject::parse).collect())
        .unwrap_or_default()
}

impl MvrObject {
    fn parse(el: &Element) -> Option<Self> {
        let kind = match el.name.as_str() {
            "Fixture" => MvrObjectKind::Fixture,
            "Truss" => MvrObjectKind::Truss,
            "SceneObject" => MvrObjectKind::SceneObject,
            "Support" => MvrObjectKind::Support,
            "VideoScreen" => MvrObjectKind::VideoScreen,
            "Projector" => MvrObjectKind::Projector,
            "GroupObject" => MvrObjectKind::GroupObject,
            "FocusPoint" => MvrObjectKind::FocusPoint,
            other if el.attr("uuid").is_some() => MvrObjectKind::Other(other.to_string()),
            _ => return None,
        };
        let (geometries, symbols) = parse_geometries(el.child("Geometries"));
        let num = |n: &str| el.child_text(n).and_then(|t| t.parse::<u32>().ok());
        let fixture = (kind == MvrObjectKind::Fixture).then(|| MvrFixture {
            addresses: el
                .list("Addresses", "Address")
                .filter_map(|a| {
                    let brk = a
                        .attr_nonempty("break")
                        .and_then(|b| b.parse().ok())
                        .unwrap_or(0);
                    MvrAddress::parse(&a.text, brk)
                })
                .collect(),
            fixture_id: el.child_text("FixtureID").unwrap_or_default().to_string(),
            fixture_id_numeric: num("FixtureIDNumeric"),
            unit_number: num("UnitNumber"),
            custom_id: num("CustomId"),
            color: el.child_text("Color").and_then(ColorCie::parse),
            focus: el.child_text("Focus").map(String::from),
            position: el.child_text("Position").map(String::from),
        });
        Some(Self {
            kind,
            name: el.attr_string("name"),
            uuid: el.attr_string("uuid"),
            matrix: matrix_of(el),
            classing: el.child_text("Classing").map(String::from),
            gdtf_spec: el.child_text("GDTFSpec").map(String::from),
            gdtf_mode: el.child_text("GDTFMode").map(String::from),
            fixture,
            geometries,
            symbols,
            children: parse_child_list(el.child("ChildList")),
        })
    }
}

impl MvrScene {
    /// Parse an `.mvr` archive.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GdtfError> {
        let mut files = read_zip(bytes)?;
        let desc = take_ci(&mut files, "GeneralSceneDescription.xml")
            .ok_or_else(|| GdtfError::MissingFile("GeneralSceneDescription.xml".into()))?;
        let text = std::str::from_utf8(&desc)
            .map_err(|_| GdtfError::Utf8("GeneralSceneDescription.xml".into()))?;
        let mut scene = Self::from_description_xml(text)?;
        for (name, data) in files {
            if name.to_ascii_lowercase().ends_with(".gdtf") {
                scene.gdtf_files.insert(name, data);
            } else {
                scene.resources.insert(name, data);
            }
        }
        Ok(scene)
    }

    /// Parse a bare `GeneralSceneDescription.xml`.
    pub fn from_description_xml(xml_text: &str) -> Result<Self, GdtfError> {
        let root = xml::parse(xml_text)?;
        if root.name != "GeneralSceneDescription" {
            return Err(GdtfError::MissingElement(format!(
                "GeneralSceneDescription (found <{}> as root)",
                root.name
            )));
        }
        let scene = root
            .child("Scene")
            .ok_or_else(|| GdtfError::MissingElement("Scene".into()))?;
        let symdefs = scene
            .list("AUXData", "Symdef")
            .map(|s| {
                let (geometries, symbols) = parse_geometries(s.child("ChildList"));
                Symdef {
                    name: s.attr_string("name"),
                    uuid: s.attr_string("uuid"),
                    geometries,
                    symbols,
                }
            })
            .collect();
        let layers = scene
            .list("Layers", "Layer")
            .map(|l| MvrLayer {
                name: l.attr_string("name"),
                uuid: l.attr_string("uuid"),
                matrix: matrix_of(l),
                objects: parse_child_list(l.child("ChildList")),
            })
            .collect();
        let ver = |n: &str| {
            root.attr_nonempty(n)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        };
        Ok(Self {
            ver_major: ver("verMajor"),
            ver_minor: ver("verMinor"),
            provider: root.attr_string("provider"),
            provider_version: root.attr_string("providerVersion"),
            layers,
            symdefs,
            gdtf_files: BTreeMap::new(),
            resources: BTreeMap::new(),
        })
    }

    /// Raw bytes of an embedded GDTF referenced by `GDTFSpec`
    /// (with or without `.gdtf` extension, case-insensitive).
    pub fn gdtf_bytes(&self, spec: &str) -> Option<&[u8]> {
        let with_ext = if spec.to_ascii_lowercase().ends_with(".gdtf") {
            spec.to_string()
        } else {
            format!("{spec}.gdtf")
        };
        self.gdtf_files
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&with_ext))
            .map(|(_, v)| v.as_slice())
    }

    /// Parse an embedded GDTF. `None` if the file is not in the archive.
    pub fn fixture_type(&self, spec: &str) -> Option<Result<FixtureType, GdtfError>> {
        self.gdtf_bytes(spec).map(FixtureType::from_gdtf_bytes)
    }

    pub fn symdef(&self, uuid: &str) -> Option<&Symdef> {
        self.symdefs.iter().find(|s| s.uuid == uuid)
    }

    /// All objects (recursively, depth-first) with their world transform
    /// (layer matrix × parent matrices × own matrix).
    pub fn walk(&self) -> Vec<(&MvrObject, Affine3A)> {
        fn rec<'a>(o: &'a MvrObject, parent: Affine3A, out: &mut Vec<(&'a MvrObject, Affine3A)>) {
            let world = parent * o.matrix;
            out.push((o, world));
            for c in &o.children {
                rec(c, world, out);
            }
        }
        let mut out = Vec::new();
        for l in &self.layers {
            for o in &l.objects {
                rec(o, l.matrix, &mut out);
            }
        }
        out
    }

    /// All fixtures with world transforms.
    pub fn fixtures(&self) -> impl Iterator<Item = (&MvrObject, Affine3A)> {
        self.walk()
            .into_iter()
            .filter(|(o, _)| o.kind == MvrObjectKind::Fixture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3A;

    const GSD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<GeneralSceneDescription verMajor="1" verMinor="6" provider="test" providerVersion="1">
  <Scene>
    <AUXData>
      <Symdef name="Pipe" uuid="S1"><ChildList><Geometry3D fileName="pipe.3ds"/></ChildList></Symdef>
    </AUXData>
    <Layers>
      <Layer name="Rig" uuid="L1">
        <ChildList>
          <Fixture name="Spot 1" uuid="F1">
            <Matrix>{1,0,0}{0,1,0}{0,0,1}{1000,0,6000}</Matrix>
            <GDTFSpec>Generic@Moving Spot</GDTFSpec>
            <GDTFMode>Standard</GDTFMode>
            <FixtureID>101</FixtureID>
            <FixtureIDNumeric>101</FixtureIDNumeric>
            <Addresses><Address break="0">1025</Address></Addresses>
            <Color>0.3127,0.3290,100</Color>
            <UnknownThing foo="bar"/>
          </Fixture>
          <Truss name="Truss A" uuid="T1">
            <Matrix>{1,0,0}{0,1,0}{0,0,1}{0,0,6000}</Matrix>
            <Geometries>
              <Geometry3D fileName="truss.3ds"><Matrix>{1,0,0}{0,1,0}{0,0,1}{0,0,0}</Matrix></Geometry3D>
              <Symbol uuid="X" symdef="S1"/>
            </Geometries>
            <ChildList>
              <Fixture name="Par" uuid="F2">
                <Matrix>{1,0,0}{0,1,0}{0,0,1}{500,0,0}</Matrix>
                <Addresses><Address break="0">2.10</Address></Addresses>
              </Fixture>
            </ChildList>
          </Truss>
          <SceneObject name="Box" uuid="O1"/>
          <GroupObject name="G" uuid="G1"><ChildList><SceneObject name="In" uuid="O2"/></ChildList></GroupObject>
        </ChildList>
      </Layer>
    </Layers>
  </Scene>
</GeneralSceneDescription>"#;

    #[test]
    fn parses_scene() {
        let s = MvrScene::from_description_xml(GSD).unwrap();
        assert_eq!((s.ver_major, s.ver_minor), (1, 6));
        assert_eq!(s.symdefs[0].geometries[0].file_name, "pipe.3ds");
        let l = &s.layers[0];
        assert_eq!(l.objects.len(), 4);
        let f = &l.objects[0];
        assert_eq!(f.kind, MvrObjectKind::Fixture);
        assert_eq!(f.gdtf_spec.as_deref(), Some("Generic@Moving Spot"));
        assert_eq!(f.gdtf_mode.as_deref(), Some("Standard"));
        assert_eq!(f.matrix.translation, Vec3A::new(1.0, 0.0, 6.0));
        let fx = f.fixture.as_ref().unwrap();
        assert_eq!(fx.fixture_id, "101");
        assert_eq!(fx.addresses[0].universe, 3);
        assert_eq!(fx.addresses[0].channel, 1);
        assert_eq!(
            fx.addresses[0].to_dmx_address().unwrap(),
            DmxAddress::new(2, 1).unwrap()
        );
        let t = &l.objects[1];
        assert_eq!(t.kind, MvrObjectKind::Truss);
        assert_eq!(t.geometries[0].file_name, "truss.3ds");
        assert_eq!(t.symbols[0].symdef, "S1");
        let fixtures: Vec<_> = s.fixtures().collect();
        assert_eq!(fixtures.len(), 2);
        let (par, world) = fixtures[1];
        assert_eq!(par.name, "Par");
        assert_eq!(world.translation, Vec3A::new(0.5, 0.0, 6.0));
        let addr = par.fixture.as_ref().unwrap().addresses[0];
        assert_eq!((addr.universe, addr.channel), (2, 10));
        assert_eq!(s.walk().len(), 6);
    }

    #[test]
    fn address_parsing() {
        assert_eq!(MvrAddress::parse("512", 0).unwrap().channel, 512);
        assert_eq!(MvrAddress::parse("512", 0).unwrap().universe, 1);
        assert_eq!(MvrAddress::parse("513", 0).unwrap().universe, 2);
        assert!(MvrAddress::parse("0", 0).is_none());
        assert!(MvrAddress::parse("1.600", 0).is_none());
    }

    #[test]
    fn archive_with_embedded_gdtf() {
        let gdtf = crate::write_gdtf(
            r#"<GDTF DataVersion="1.1"><FixtureType Name="X"><DMXModes><DMXMode Name="M"/></DMXModes></FixtureType></GDTF>"#,
            &[],
        )
        .unwrap();
        let mvr = crate::write_zip(&[
            ("GeneralSceneDescription.xml", GSD.as_bytes()),
            ("Generic@Moving Spot.gdtf", &gdtf),
            ("truss.3ds", b"3ds"),
        ])
        .unwrap();
        let s = MvrScene::from_bytes(&mvr).unwrap();
        assert!(s.resources.contains_key("truss.3ds"));
        let ft = s.fixture_type("Generic@Moving Spot").unwrap().unwrap();
        assert_eq!(ft.name, "X");
        assert!(s.fixture_type("missing").is_none());
    }

    #[test]
    fn errors() {
        assert!(matches!(
            MvrScene::from_bytes(b"nope"),
            Err(GdtfError::Zip(_))
        ));
        let z = crate::write_zip(&[("a.txt", b"x")]).unwrap();
        assert!(matches!(
            MvrScene::from_bytes(&z),
            Err(GdtfError::MissingFile(_))
        ));
        assert!(MvrScene::from_description_xml("<Foo/>").is_err());
    }
}
