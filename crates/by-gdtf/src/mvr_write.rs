//! MVR (DIN SPEC 15801) export.
//!
//! [`MvrWriter`] builds `GeneralSceneDescription.xml` from the same plain
//! structs the reader produces ([`MvrLayer`], [`MvrObject`], [`Symdef`]) and
//! packs it with embedded `.gdtf` files and mesh resources (e.g. `.glb`
//! written with [`crate::glb::write_glb`]) into an `.mvr` archive.
//! Matrices are given in meters and written in millimeters.
//!
//! The writer knows nothing about `by-core`/`by-library`; see
//! `docs/protocols/mvr.md` for how the app maps a Beamyard scene onto these
//! structs.

use crate::glb::{GlbError, GlbMesh, write_glb};
use crate::mvr::{
    Geometry3D, MvrAddress, MvrFixture, MvrLayer, MvrObject, MvrObjectKind, MvrScene, SymbolRef,
    Symdef,
};
use crate::{GdtfError, write_zip};
use glam::Affine3A;
use std::fmt::Write as _;

/// MVR version written by [`MvrWriter`].
pub const MVR_VER_MAJOR: u32 = 1;
/// MVR version written by [`MvrWriter`].
pub const MVR_VER_MINOR: u32 = 6;

/// Format a UUID (`u128`, big-endian byte order) the way MVR files spell
/// it: `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX` (uppercase hex).
pub fn format_uuid(uuid: u128) -> String {
    let h = format!("{uuid:032X}");
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Format a transform (meters) as an MVR matrix
/// `{ux,uy,uz}{vx,vy,vz}{wx,wy,wz}{ox,oy,oz}` with the offset in mm.
pub fn format_mvr_matrix(m: &Affine3A) -> String {
    let c = |v: glam::Vec3A, scale: f32| {
        format!(
            "{{{},{},{}}}",
            num(v.x * scale),
            num(v.y * scale),
            num(v.z * scale)
        )
    };
    format!(
        "{}{}{}{}",
        c(m.matrix3.x_axis, 1.0),
        c(m.matrix3.y_axis, 1.0),
        c(m.matrix3.z_axis, 1.0),
        c(m.translation, 1000.0)
    )
}

/// Shortest round-tripping decimal, `-0` and non-finite values written as
/// `0`.
fn num(v: f32) -> String {
    if !v.is_finite() || v == 0.0 {
        return "0".into();
    }
    format!("{v}")
}

/// Escape text for XML content and attribute values.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

impl MvrObjectKind {
    /// XML element name.
    pub fn element_name(&self) -> &str {
        match self {
            Self::Fixture => "Fixture",
            Self::Truss => "Truss",
            Self::SceneObject => "SceneObject",
            Self::Support => "Support",
            Self::VideoScreen => "VideoScreen",
            Self::Projector => "Projector",
            Self::GroupObject => "GroupObject",
            Self::FocusPoint => "FocusPoint",
            Self::Other(n) => n,
        }
    }
}

impl MvrAddress {
    /// Absolute 1-based address `(universe - 1) * 512 + channel`.
    pub fn absolute(&self) -> u32 {
        (self.universe.max(1) - 1) * 512 + u32::from(self.channel)
    }

    /// From Beamyard's address (0-based universe → MVR universe + 1).
    pub fn from_dmx_address(a: by_core::DmxAddress, dmx_break: u32) -> Self {
        Self {
            dmx_break,
            universe: u32::from(a.universe.0) + 1,
            channel: a.channel,
        }
    }
}

impl MvrLayer {
    pub fn new(name: impl Into<String>, uuid: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            uuid: uuid.into(),
            matrix: Affine3A::IDENTITY,
            objects: Vec::new(),
        }
    }
}

impl MvrObject {
    /// An object without fixture data, geometry or children.
    pub fn new(
        kind: MvrObjectKind,
        name: impl Into<String>,
        uuid: impl Into<String>,
        matrix: Affine3A,
    ) -> Self {
        Self {
            fixture: (kind == MvrObjectKind::Fixture).then(MvrFixture::default),
            kind,
            name: name.into(),
            uuid: uuid.into(),
            matrix,
            classing: None,
            gdtf_spec: None,
            gdtf_mode: None,
            geometries: Vec::new(),
            symbols: Vec::new(),
            children: Vec::new(),
        }
    }

    /// A fixture referencing an embedded GDTF (`spec` = file name) and mode.
    pub fn fixture(
        name: impl Into<String>,
        uuid: impl Into<String>,
        matrix: Affine3A,
        spec: impl Into<String>,
        mode: impl Into<String>,
        fixture: MvrFixture,
    ) -> Self {
        Self {
            gdtf_spec: Some(spec.into()),
            gdtf_mode: Some(mode.into()),
            fixture: Some(fixture),
            ..Self::new(MvrObjectKind::Fixture, name, uuid, matrix)
        }
    }

    /// Add a mesh reference (file inside the archive, identity matrix).
    pub fn with_geometry(mut self, file_name: impl Into<String>) -> Self {
        self.geometries.push(Geometry3D {
            file_name: file_name.into(),
            matrix: Affine3A::IDENTITY,
        });
        self
    }
}

/// Builds an `.mvr` archive.
#[derive(Debug, Clone, PartialEq)]
pub struct MvrWriter {
    pub provider: String,
    pub provider_version: String,
    pub layers: Vec<MvrLayer>,
    /// Symbol definitions written to `AUXData`.
    pub symdefs: Vec<Symdef>,
    /// Archive files besides the XML (`.gdtf`, meshes, images), in order.
    files: Vec<(String, Vec<u8>)>,
}

impl MvrWriter {
    pub fn new(provider: impl Into<String>, provider_version: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            provider_version: provider_version.into(),
            layers: Vec::new(),
            symdefs: Vec::new(),
            files: Vec::new(),
        }
    }

    /// Writer for an existing (e.g. imported) scene, including its embedded
    /// files.
    pub fn from_scene(scene: &MvrScene) -> Self {
        let mut w = Self::new(scene.provider.clone(), scene.provider_version.clone());
        w.layers = scene.layers.clone();
        w.symdefs = scene.symdefs.clone();
        for (n, d) in scene.gdtf_files.iter().chain(&scene.resources) {
            w.add_file(n.clone(), d.clone());
        }
        w
    }

    /// Append a layer and return it for filling.
    pub fn add_layer(&mut self, layer: MvrLayer) -> &mut MvrLayer {
        self.layers.push(layer);
        self.layers.last_mut().expect("just pushed")
    }

    /// Add (or replace) a file in the archive.
    pub fn add_file(&mut self, name: impl Into<String>, data: Vec<u8>) {
        let name = name.into();
        match self.files.iter_mut().find(|(n, _)| *n == name) {
            Some(f) => f.1 = data,
            None => self.files.push((name, data)),
        }
    }

    /// Embed a `.gdtf` file; the extension is added if missing. Returns
    /// the file name to use as `GDTFSpec`.
    pub fn add_gdtf(&mut self, name: &str, data: Vec<u8>) -> String {
        let name = if name.to_ascii_lowercase().ends_with(".gdtf") {
            name.to_string()
        } else {
            format!("{name}.gdtf")
        };
        self.add_file(name.clone(), data);
        name
    }

    /// Whether the archive already contains `name`.
    pub fn has_file(&self, name: &str) -> bool {
        self.files.iter().any(|(n, _)| n == name)
    }

    /// Write `meshes` (Z-up) as a `.glb` file and return a [`Geometry3D`]
    /// referencing it (identity matrix).
    pub fn add_glb_mesh(
        &mut self,
        file_name: impl Into<String>,
        meshes: &[GlbMesh<'_>],
    ) -> Result<Geometry3D, GlbError> {
        let file_name = file_name.into();
        let glb = write_glb(meshes, &self.provider)?;
        self.add_file(file_name.clone(), glb);
        Ok(Geometry3D {
            file_name,
            matrix: Affine3A::IDENTITY,
        })
    }

    /// `GeneralSceneDescription.xml`.
    pub fn description_xml(&self) -> String {
        let mut x = String::new();
        x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n");
        let _ = writeln!(
            x,
            "<GeneralSceneDescription verMajor=\"{MVR_VER_MAJOR}\" verMinor=\"{MVR_VER_MINOR}\" provider=\"{}\" providerVersion=\"{}\">",
            esc(&self.provider),
            esc(&self.provider_version)
        );
        x.push_str("  <UserData/>\n  <Scene>\n");
        if self.symdefs.is_empty() {
            x.push_str("    <AUXData/>\n");
        } else {
            x.push_str("    <AUXData>\n");
            for s in &self.symdefs {
                let _ = writeln!(
                    x,
                    "      <Symdef name=\"{}\" uuid=\"{}\">",
                    esc(&s.name),
                    esc(&s.uuid)
                );
                x.push_str("        <ChildList>\n");
                write_geometry_items(&mut x, &s.geometries, &s.symbols, 10);
                x.push_str("        </ChildList>\n      </Symdef>\n");
            }
            x.push_str("    </AUXData>\n");
        }
        x.push_str("    <Layers>\n");
        for l in &self.layers {
            let _ = writeln!(
                x,
                "      <Layer name=\"{}\" uuid=\"{}\">",
                esc(&l.name),
                esc(&l.uuid)
            );
            if l.matrix != Affine3A::IDENTITY {
                let _ = writeln!(
                    x,
                    "        <Matrix>{}</Matrix>",
                    format_mvr_matrix(&l.matrix)
                );
            }
            x.push_str("        <ChildList>\n");
            for o in &l.objects {
                write_object(&mut x, o, 10);
            }
            x.push_str("        </ChildList>\n      </Layer>\n");
        }
        x.push_str("    </Layers>\n  </Scene>\n</GeneralSceneDescription>\n");
        x
    }

    /// The complete `.mvr` archive.
    pub fn to_bytes(&self) -> Result<Vec<u8>, GdtfError> {
        let xml = self.description_xml();
        let mut entries: Vec<(&str, &[u8])> = vec![("GeneralSceneDescription.xml", xml.as_bytes())];
        entries.extend(self.files.iter().map(|(n, d)| (n.as_str(), d.as_slice())));
        write_zip(&entries)
    }
}

impl MvrScene {
    /// Serialize to `GeneralSceneDescription.xml` (see [`MvrWriter`]).
    pub fn to_description_xml(&self) -> String {
        MvrWriter::from_scene(self).description_xml()
    }

    /// Serialize to an `.mvr` archive including embedded files.
    pub fn to_bytes(&self) -> Result<Vec<u8>, GdtfError> {
        MvrWriter::from_scene(self).to_bytes()
    }
}

fn pad(x: &mut String, n: usize) {
    x.extend(std::iter::repeat_n(' ', n));
}

fn elem(x: &mut String, indent: usize, name: &str, text: &str) {
    pad(x, indent);
    let _ = writeln!(x, "<{name}>{}</{name}>", esc(text));
}

fn write_geometry_items(x: &mut String, geos: &[Geometry3D], syms: &[SymbolRef], indent: usize) {
    for g in geos {
        pad(x, indent);
        if g.matrix == Affine3A::IDENTITY {
            let _ = writeln!(x, "<Geometry3D fileName=\"{}\"/>", esc(&g.file_name));
        } else {
            let _ = writeln!(
                x,
                "<Geometry3D fileName=\"{}\"><Matrix>{}</Matrix></Geometry3D>",
                esc(&g.file_name),
                format_mvr_matrix(&g.matrix)
            );
        }
    }
    for s in syms {
        pad(x, indent);
        let _ = write!(
            x,
            "<Symbol uuid=\"{}\" symdef=\"{}\">",
            esc(&s.uuid),
            esc(&s.symdef)
        );
        if s.matrix != Affine3A::IDENTITY {
            let _ = write!(x, "<Matrix>{}</Matrix>", format_mvr_matrix(&s.matrix));
        }
        x.push_str("</Symbol>\n");
    }
}

fn write_object(x: &mut String, o: &MvrObject, indent: usize) {
    let name = o.kind.element_name();
    pad(x, indent);
    let _ = writeln!(
        x,
        "<{name} name=\"{}\" uuid=\"{}\">",
        esc(&o.name),
        esc(&o.uuid)
    );
    let i = indent + 2;
    elem(x, i, "Matrix", &format_mvr_matrix(&o.matrix));
    if let Some(c) = &o.classing {
        elem(x, i, "Classing", c);
    }
    if let Some(s) = &o.gdtf_spec {
        elem(x, i, "GDTFSpec", s);
    }
    if let Some(m) = &o.gdtf_mode {
        elem(x, i, "GDTFMode", m);
    }
    if let Some(f) = &o.fixture {
        if let Some(v) = &f.focus {
            elem(x, i, "Focus", v);
        }
        if let Some(v) = &f.position {
            elem(x, i, "Position", v);
        }
        elem(x, i, "FixtureID", &f.fixture_id);
        if let Some(n) = f.fixture_id_numeric {
            elem(x, i, "FixtureIDNumeric", &n.to_string());
        }
        elem(x, i, "UnitNumber", &f.unit_number.unwrap_or(0).to_string());
        if f.addresses.is_empty() {
            pad(x, i);
            x.push_str("<Addresses/>\n");
        } else {
            pad(x, i);
            x.push_str("<Addresses>\n");
            for a in &f.addresses {
                pad(x, i + 2);
                let _ = writeln!(
                    x,
                    "<Address break=\"{}\">{}</Address>",
                    a.dmx_break,
                    a.absolute()
                );
            }
            pad(x, i);
            x.push_str("</Addresses>\n");
        }
        if let Some(c) = &f.color {
            elem(
                x,
                i,
                "Color",
                &format!("{},{},{}", num(c.x), num(c.y), num(c.big_y)),
            );
        }
        if let Some(n) = f.custom_id {
            elem(x, i, "CustomId", &n.to_string());
        }
    }
    // Truss/SceneObject/Support/... require <Geometries>.
    let needs_geometries = !matches!(
        o.kind,
        MvrObjectKind::Fixture | MvrObjectKind::GroupObject | MvrObjectKind::FocusPoint
    );
    if !o.geometries.is_empty() || !o.symbols.is_empty() || needs_geometries {
        pad(x, i);
        if o.geometries.is_empty() && o.symbols.is_empty() {
            x.push_str("<Geometries/>\n");
        } else {
            x.push_str("<Geometries>\n");
            write_geometry_items(x, &o.geometries, &o.symbols, i + 2);
            pad(x, i);
            x.push_str("</Geometries>\n");
        }
    }
    if !o.children.is_empty() {
        pad(x, i);
        x.push_str("<ChildList>\n");
        for c in &o.children {
            write_object(x, c, i + 2);
        }
        pad(x, i);
        x.push_str("</ChildList>\n");
    }
    pad(x, indent);
    let _ = writeln!(x, "</{name}>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::values::ColorCie;
    use glam::{Quat, Vec3};

    fn approx(a: &Affine3A, b: &Affine3A) -> bool {
        a.abs_diff_eq(*b, 1e-4)
    }

    fn sample() -> (MvrWriter, Vec<u8>) {
        let mut w = MvrWriter::new("Beamyard", "0.1.0");
        let gdtf = crate::write_gdtf(
            r#"<GDTF DataVersion="1.1"><FixtureType Name="Spot"><DMXModes><DMXMode Name="Standard"/></DMXModes></FixtureType></GDTF>"#,
            &[],
        )
        .unwrap();
        let spec = w.add_gdtf("Generic@Moving Spot", gdtf.clone());
        assert_eq!(spec, "Generic@Moving Spot.gdtf");
        let positions = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.3, 0.0]];
        let geo = w
            .add_glb_mesh(
                "truss_2m.glb",
                &[GlbMesh {
                    positions: &positions,
                    normals: &[],
                    indices: &[0, 1, 2],
                    color: None,
                    metallic_roughness: None,
                }],
            )
            .unwrap();
        let rot = Affine3A::from_rotation_translation(
            Quat::from_rotation_z(90f32.to_radians()),
            Vec3::new(1.0, 2.5, 6.0),
        );
        let truss_uuid = format_uuid(0x1234);
        let mut truss = MvrObject::new(MvrObjectKind::Truss, "Truss <A> & \"B\"", truss_uuid, rot);
        truss.geometries.push(geo);
        truss.classing = Some("C1".into());
        truss.children.push(MvrObject::fixture(
            "Spot 1",
            format_uuid(1),
            Affine3A::from_translation(Vec3::new(0.5, 0.0, -0.2)),
            spec.clone(),
            "Standard",
            MvrFixture {
                addresses: vec![MvrAddress::from_dmx_address(
                    by_core::DmxAddress::new(1, 17).unwrap(),
                    0,
                )],
                fixture_id: "101".into(),
                fixture_id_numeric: Some(101),
                unit_number: Some(0),
                custom_id: Some(7),
                color: Some(ColorCie::WHITE),
                focus: None,
                position: None,
            },
        ));
        let layer = w.add_layer(MvrLayer::new("Rig", format_uuid(0xABCD)));
        layer.objects.push(truss);
        layer.objects.push(
            MvrObject::new(
                MvrObjectKind::SceneObject,
                "Deck",
                format_uuid(2),
                Affine3A::IDENTITY,
            )
            .with_geometry("truss_2m.glb"),
        );
        layer.objects.push(MvrObject::new(
            MvrObjectKind::GroupObject,
            "Empty group",
            format_uuid(3),
            Affine3A::IDENTITY,
        ));
        (w, gdtf)
    }

    #[test]
    fn uuid_and_matrix_format() {
        assert_eq!(format_uuid(0x1), "00000000-0000-0000-0000-000000000001");
        assert_eq!(
            format_uuid(u128::MAX),
            "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF"
        );
        let m = Affine3A::from_translation(Vec3::new(1.0, -2.0, 0.5));
        assert_eq!(
            format_mvr_matrix(&m),
            "{1,0,0}{0,1,0}{0,0,1}{1000,-2000,500}"
        );
        assert!(approx(
            &crate::parse_mvr_matrix(&format_mvr_matrix(&m)).unwrap(),
            &m
        ));
    }

    #[test]
    fn roundtrip_with_reader() {
        let (w, gdtf) = sample();
        let bytes = w.to_bytes().unwrap();
        let s = MvrScene::from_bytes(&bytes).unwrap();
        assert_eq!((s.ver_major, s.ver_minor), (1, 6));
        assert_eq!(s.provider, "Beamyard");
        assert_eq!(s.layers.len(), 1);
        let l = &s.layers[0];
        assert_eq!(l.name, "Rig");
        assert_eq!(l.uuid, format_uuid(0xABCD));
        assert_eq!(l.objects.len(), 3);
        let t = &l.objects[0];
        assert_eq!(t.kind, MvrObjectKind::Truss);
        assert_eq!(t.name, "Truss <A> & \"B\"");
        assert_eq!(t.classing.as_deref(), Some("C1"));
        assert!(approx(&t.matrix, &w.layers[0].objects[0].matrix));
        assert_eq!(t.geometries[0].file_name, "truss_2m.glb");
        let f = &t.children[0];
        assert_eq!(f.kind, MvrObjectKind::Fixture);
        assert_eq!(f.gdtf_spec.as_deref(), Some("Generic@Moving Spot.gdtf"));
        assert_eq!(f.gdtf_mode.as_deref(), Some("Standard"));
        let fx = f.fixture.as_ref().unwrap();
        assert_eq!(
            fx,
            w.layers[0].objects[0].children[0].fixture.as_ref().unwrap()
        );
        assert_eq!(
            fx.addresses[0].to_dmx_address().unwrap(),
            by_core::DmxAddress::new(1, 17).unwrap()
        );
        // World transform of the fixture: truss * child.
        let (_, world) = s.fixtures().next().unwrap();
        assert!((world.translation - glam::Vec3A::new(1.0, 3.0, 5.8)).length() < 1e-4);
        assert_eq!(l.objects[1].geometries[0].file_name, "truss_2m.glb");
        assert_eq!(l.objects[2].kind, MvrObjectKind::GroupObject);
        // Embedded files.
        assert_eq!(s.gdtf_bytes("Generic@Moving Spot"), Some(gdtf.as_slice()));
        assert_eq!(
            s.fixture_type("Generic@Moving Spot.gdtf")
                .unwrap()
                .unwrap()
                .name,
            "Spot"
        );
        assert_eq!(&s.resources["truss_2m.glb"][..4], b"glTF");

        // Re-export of the parsed scene is stable.
        let again = MvrScene::from_bytes(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(again.layers.len(), 1);
        assert_eq!(again.layers[0].objects.len(), 3);
        assert_eq!(again.gdtf_files, s.gdtf_files);
        assert_eq!(again.resources, s.resources);
        assert_eq!(again.to_description_xml(), s.to_description_xml());
    }

    #[test]
    fn symdefs_roundtrip() {
        let mut w = MvrWriter::new("t", "1");
        w.symdefs.push(Symdef {
            name: "Pipe".into(),
            uuid: format_uuid(9),
            geometries: vec![Geometry3D {
                file_name: "pipe.glb".into(),
                matrix: Affine3A::from_translation(Vec3::Z),
            }],
            symbols: vec![],
        });
        let mut o = MvrObject::new(
            MvrObjectKind::SceneObject,
            "P",
            format_uuid(10),
            Affine3A::IDENTITY,
        );
        o.symbols.push(SymbolRef {
            uuid: format_uuid(11),
            symdef: format_uuid(9),
            matrix: Affine3A::IDENTITY,
        });
        w.add_layer(MvrLayer::new("L", format_uuid(12)))
            .objects
            .push(o);
        let s = MvrScene::from_description_xml(&w.description_xml()).unwrap();
        assert_eq!(s.symdefs[0].geometries[0].file_name, "pipe.glb");
        assert!(approx(
            &s.symdefs[0].geometries[0].matrix,
            &Affine3A::from_translation(Vec3::Z)
        ));
        assert_eq!(s.layers[0].objects[0].symbols[0].symdef, format_uuid(9));
    }
}
