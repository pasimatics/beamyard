//! MVR → [`Scene`] conversion.
//!
//! Pure and wasm-compatible: takes an already parsed [`MvrScene`] (see
//! [`by_gdtf::mvr::MvrScene::from_bytes`]) and the library [`Catalog`] and
//! returns a new scene plus the embedded GDTF files the caller has to
//! register as fixture types (ids `user/<name>`).
//!
//! Mapping:
//! - layers and `GroupObject`s → [`ObjectKind::Group`] (children parented)
//! - fixtures → [`ObjectKind::Fixture`] with type `user/<GDTF name>`, the
//!   GDTF mode (first mode of the embedded GDTF when missing), the first
//!   DMX address of break 0 and the numeric fixture id as FID
//! - trusses with readable `Geometry3D` meshes → [`ObjectKind::Mesh`] (the
//!   real shape, e.g. for corners and circles), else the closest straight
//!   catalog truss (family code and length guessed from the object / symbol
//!   name), else a placeholder box
//! - other scene objects, supports, screens, projectors with `Geometry3D`
//!   meshes (direct or through `Symbol`s; `.glb` or `.3ds`) →
//!   [`ObjectKind::Mesh`] with the meshes baked into one resource (see
//!   [`MvrImport::resources`]); without usable meshes a catalog item whose
//!   name matches, else a small placeholder box
//! - focus points are skipped
//!
//! MVR and Beamyard share the coordinate convention (meters after parsing,
//! Z-up, right-handed; a fixture with identity rotation hangs with the beam
//! pointing down), so world matrices convert 1:1.

use crate::truss::TrussFamily;
use by_core::{ObjectId, ObjectKind, Scene, SceneObject, Transform};
use by_gdtf::ModelMesh;
use by_gdtf::mvr::{MvrObject, MvrObjectKind, MvrScene};
use by_library::{Catalog, ItemParams, TrussShape};
use glam::{Affine3A, Quat, Vec3};
use std::collections::BTreeMap;

/// Library item used for objects without a catalog match.
pub const PLACEHOLDER_ITEM: &str = "props/box/cube-1m";

/// Edge length (m) of placeholder boxes for unmatched objects.
pub const PLACEHOLDER_SIZE: f32 = 0.3;

/// A GDTF embedded in the MVR that the caller should register.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedFixtureType {
    /// Fixture type id used in the scene, e.g. `"user/generic-moving-spot"`.
    pub id: String,
    /// `GDTFSpec` as written in the MVR.
    pub spec: String,
    /// The `.gdtf` archive bytes (`None` if the MVR does not embed it).
    pub gdtf: Option<Vec<u8>>,
}

/// Result of [`import_mvr`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MvrImport {
    pub scene: Scene,
    /// One entry per distinct `GDTFSpec`.
    pub fixture_types: Vec<ImportedFixtureType>,
    /// Non-fatal problems (missing GDTFs, placeholder objects, ...).
    pub warnings: Vec<String>,
    /// Mesh resources of [`ObjectKind::Mesh`] objects (key → `.glb`
    /// bytes, meters), to be stored in the project's resources.
    pub resources: BTreeMap<String, Vec<u8>>,
}

impl MvrImport {
    /// One-line summary.
    pub fn summary(&self) -> String {
        let fixtures = self.scene.fixtures().count();
        format!(
            "{} objects ({} fixtures, {} fixture types), {} warning(s)",
            self.scene.objects.len(),
            fixtures,
            self.fixture_types.len(),
            self.warnings.len()
        )
    }
}

/// Turns a GDTF spec / file name into a fixture type id `user/<slug>`.
pub fn fixture_type_id(spec: &str) -> String {
    let base = spec.rsplit(['/', '\\']).next().unwrap_or(spec);
    let base = base
        .strip_suffix(".gdtf")
        .or_else(|| base.strip_suffix(".GDTF"))
        .unwrap_or(base);
    format!("user/{}", slug(base))
}

/// Lowercase ASCII slug (`"Generic@LED Par"` → `"generic-led-par"`).
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "fixture".into()
    } else {
        out
    }
}

/// Converts an affine world matrix into a core transform.
pub fn transform_from_affine(m: Affine3A) -> Transform {
    let (scale, rotation, translation) = m.to_scale_rotation_translation();
    let rotation = if rotation.is_finite() {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    };
    Transform {
        translation,
        rotation,
        scale: if scale.is_finite() { scale } else { Vec3::ONE },
    }
}

/// Converts a parsed MVR into a scene.
pub fn import_mvr(mvr: &MvrScene, catalog: &Catalog) -> MvrImport {
    let mut ctx = Ctx {
        mvr,
        catalog,
        out: MvrImport::default(),
        files: BTreeMap::new(),
        composed: BTreeMap::new(),
    };
    for layer in &mvr.layers {
        let lid = ObjectId::new();
        let name = if layer.name.is_empty() {
            "Layer".to_string()
        } else {
            layer.name.clone()
        };
        ctx.push(SceneObject {
            id: lid,
            name,
            kind: ObjectKind::Group,
            transform: transform_from_affine(layer.matrix),
            parent: None,
        });
        for o in &layer.objects {
            ctx.object(o, layer.matrix, lid);
        }
    }
    ctx.out
}

struct Ctx<'a> {
    mvr: &'a MvrScene,
    catalog: &'a Catalog,
    out: MvrImport,
    /// Parsed geometry files (`None` = missing or unreadable).
    files: BTreeMap<String, Option<ModelMesh>>,
    /// Composition key (files + matrices) → resource key (`None` = empty).
    composed: BTreeMap<String, Option<String>>,
}

impl Ctx<'_> {
    fn push(&mut self, o: SceneObject) {
        self.out.scene.objects.push(o);
    }

    fn object(&mut self, o: &MvrObject, parent_world: Affine3A, parent: ObjectId) {
        let world = parent_world * o.matrix;
        let id = ObjectId::new();
        let name = if o.name.is_empty() {
            format!("{:?}", o.kind)
        } else {
            o.name.clone()
        };
        let mut transform = transform_from_affine(world);
        let kind = match &o.kind {
            MvrObjectKind::FocusPoint => return,
            MvrObjectKind::GroupObject => ObjectKind::Group,
            MvrObjectKind::Fixture => {
                transform.scale = Vec3::ONE;
                self.fixture(o, &name)
            }
            MvrObjectKind::Truss => match self.mesh(o, &name) {
                Some(resource) => ObjectKind::Mesh { resource },
                None => {
                    transform.scale = Vec3::ONE;
                    let hint = self.name_hint(o);
                    match match_truss(self.catalog, &hint) {
                        Some(item) => ObjectKind::LibraryItem { item },
                        None => self.placeholder(&name, &mut transform),
                    }
                }
            },
            _ => match self.mesh(o, &name) {
                Some(resource) => ObjectKind::Mesh { resource },
                None => {
                    let hint = self.name_hint(o);
                    match match_item(self.catalog, &hint) {
                        Some(item) => {
                            transform.scale = Vec3::ONE;
                            ObjectKind::LibraryItem { item }
                        }
                        None => self.placeholder(&name, &mut transform),
                    }
                }
            },
        };
        self.push(SceneObject {
            id,
            name,
            kind,
            transform,
            parent: Some(parent),
        });
        for c in &o.children {
            self.object(c, world, id);
        }
    }

    /// Object name plus names of referenced symbols and geometry files.
    fn name_hint(&self, o: &MvrObject) -> String {
        let mut s = o.name.clone();
        for sym in &o.symbols {
            if let Some(d) = self.mvr.symdef(&sym.symdef) {
                s.push(' ');
                s.push_str(&d.name);
            }
        }
        for g in &o.geometries {
            s.push(' ');
            s.push_str(&g.file_name);
        }
        s
    }

    /// Geometry files of an object (direct `Geometry3D`s and those of its
    /// symbols, recursively) with their matrices relative to the object.
    fn geometry_files(&self, o: &MvrObject) -> Vec<(String, Affine3A)> {
        fn rec(
            ctx: &Ctx<'_>,
            geos: &[by_gdtf::mvr::Geometry3D],
            syms: &[by_gdtf::mvr::SymbolRef],
            m: Affine3A,
            depth: usize,
            out: &mut Vec<(String, Affine3A)>,
        ) {
            if depth > 8 {
                return;
            }
            for g in geos {
                if !g.file_name.is_empty() {
                    out.push((g.file_name.clone(), m * g.matrix));
                }
            }
            for s in syms {
                if let Some(d) = ctx.mvr.symdef(&s.symdef) {
                    rec(ctx, &d.geometries, &d.symbols, m * s.matrix, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        rec(
            self,
            &o.geometries,
            &o.symbols,
            Affine3A::IDENTITY,
            0,
            &mut out,
        );
        out
    }

    /// Parsed (meters, Z-up) mesh of a geometry file, cached.
    fn file_mesh(&mut self, file: &str, object: &str) -> Option<&ModelMesh> {
        if !self.files.contains_key(file) {
            let base = |p: &str| {
                p.rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(p)
                    .to_ascii_lowercase()
            };
            let bytes = self.mvr.resources.get(file).or_else(|| {
                self.mvr
                    .resources
                    .iter()
                    .find(|(k, _)| base(k) == base(file))
                    .map(|(_, v)| v)
            });
            let mesh = match bytes {
                None => {
                    self.out.warnings.push(format!(
                        "\"{object}\": geometry file {file:?} is not in the MVR"
                    ));
                    None
                }
                Some(b) => match ModelMesh::from_mvr_file(file, b) {
                    Ok(m) => Some(m),
                    Err(e) => {
                        self.out
                            .warnings
                            .push(format!("\"{object}\": could not read {file:?}: {e}"));
                        None
                    }
                },
            };
            self.files.insert(file.to_string(), mesh);
        }
        self.files.get(file).and_then(Option::as_ref)
    }

    /// Resource key of the object's baked meshes, `None` without any
    /// readable mesh. A single `.glb` without offset is kept verbatim
    /// (materials and textures included); everything else is merged and
    /// written as a new `.glb`. Identical compositions share a resource.
    fn mesh(&mut self, o: &MvrObject, name: &str) -> Option<String> {
        let files = self.geometry_files(o);
        if files.is_empty() {
            return None;
        }
        let key = files
            .iter()
            .map(|(f, m)| format!("{f}@{:?}", m.to_cols_array()))
            .collect::<Vec<_>>()
            .join("|");
        if let Some(r) = self.composed.get(&key) {
            return r.clone();
        }
        let mut merged = ModelMesh::default();
        for (file, m) in &files {
            if let Some(mesh) = self.file_mesh(file, name) {
                merged.merge(mesh, *m);
            }
        }
        let resource = if merged.triangle_count() == 0 {
            None
        } else {
            let (first, m0) = &files[0];
            let stem = first
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(first)
                .rsplit_once('.')
                .map(|(s, _)| s)
                .unwrap_or(first);
            let verbatim = files.len() == 1
                && *m0 == Affine3A::IDENTITY
                && first.to_ascii_lowercase().ends_with(".glb");
            let mut res = format!("mvr/{}.glb", slug(stem));
            let mut n = 2;
            while self.out.resources.contains_key(&res) {
                res = format!("mvr/{}-{n}.glb", slug(stem));
                n += 1;
            }
            let bytes = if verbatim {
                self.mvr.resources.get(first).cloned()
            } else {
                None
            };
            match bytes
                .map(Ok)
                .unwrap_or_else(|| merged.to_glb("Beamyard MVR import"))
            {
                Ok(b) => {
                    self.out.resources.insert(res.clone(), b);
                    Some(res)
                }
                Err(e) => {
                    self.out
                        .warnings
                        .push(format!("\"{name}\": could not convert its mesh: {e}"));
                    None
                }
            }
        };
        self.composed.insert(key, resource.clone());
        resource
    }

    fn placeholder(&mut self, name: &str, t: &mut Transform) -> ObjectKind {
        self.out.warnings.push(format!(
            "\"{name}\": no matching library item, shown as a placeholder box"
        ));
        t.scale = Vec3::splat(PLACEHOLDER_SIZE);
        ObjectKind::LibraryItem {
            item: PLACEHOLDER_ITEM.into(),
        }
    }

    fn fixture(&mut self, o: &MvrObject, name: &str) -> ObjectKind {
        let spec = o.gdtf_spec.clone().unwrap_or_default();
        let fixture_type = if spec.is_empty() {
            self.out
                .warnings
                .push(format!("fixture \"{name}\" has no GDTFSpec"));
            "user/unknown".to_string()
        } else {
            self.register(&spec, name)
        };
        let mut mode = o.gdtf_mode.clone().unwrap_or_default();
        if mode.is_empty()
            && !spec.is_empty()
            && let Some(Ok(ft)) = self.mvr.fixture_type(&spec)
            && let Some(m) = ft.dmx_modes.first()
        {
            mode = m.name.clone();
        }
        if mode.is_empty() {
            mode = "Default".into();
        }
        let fx = o.fixture.clone().unwrap_or_default();
        let address = fx
            .addresses
            .iter()
            .find(|a| a.dmx_break == 0)
            .or(fx.addresses.first())
            .and_then(|a| a.to_dmx_address());
        let fid = fx
            .fixture_id_numeric
            .filter(|n| *n > 0)
            .or_else(|| fx.fixture_id.trim().parse().ok());
        ObjectKind::Fixture {
            fixture_type,
            mode,
            address,
            fid,
        }
    }

    fn register(&mut self, spec: &str, name: &str) -> String {
        if let Some(t) = self.out.fixture_types.iter().find(|t| t.spec == spec) {
            return t.id.clone();
        }
        let mut id = fixture_type_id(spec);
        // Different specs may slug to the same id.
        let mut n = 2;
        while self.out.fixture_types.iter().any(|t| t.id == id) {
            id = format!("{}-{n}", fixture_type_id(spec));
            n += 1;
        }
        let gdtf = self.mvr.gdtf_bytes(spec).map(<[u8]>::to_vec);
        if gdtf.is_none() {
            self.out.warnings.push(format!(
                "GDTF \"{spec}\" (used by \"{name}\") is not embedded in the MVR"
            ));
        }
        self.out.fixture_types.push(ImportedFixtureType {
            id: id.clone(),
            spec: spec.into(),
            gdtf,
        });
        id
    }
}

/// Lowercase alphanumeric tokens of a name (`"F34 2m"` → `["f34", "2m"]`).
fn tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == ','))
        .filter(|t| !t.is_empty())
        .map(|t| t.to_ascii_lowercase().replace(',', "."))
        .collect()
}

/// A length in millimeters from a name token (`"2000"`, `"2m"`, `"2.5m"`,
/// `"3,0m"`, `"200cm"`).
fn length_mm(token: &str) -> Option<u32> {
    let t = token.trim_end_matches(".3ds").trim_end_matches(".glb");
    let (num, unit) = match t.find(|c: char| c.is_ascii_alphabetic()) {
        Some(i) => (&t[..i], &t[i..]),
        None => (t, ""),
    };
    let v: f32 = num.trim_end_matches('.').parse().ok()?;
    let mm = match unit {
        "m" => v * 1000.0,
        "cm" => v * 10.0,
        "mm" => v,
        "" if v >= 100.0 => v,
        "" if num.contains('.') && v > 0.0 && v <= 20.0 => v * 1000.0,
        _ => return None,
    };
    (100.0..=30_000.0)
        .contains(&mm)
        .then_some(mm.round() as u32)
}

/// Best straight catalog truss for a name like `"F34 Truss 2.0m"`.
///
/// The family is the first catalog family code found in the name (default
/// `f34`), the length the closest available straight to a length found in
/// the name (default the longest straight). Returns `None` if the catalog
/// has no straight truss or the name does not look like truss at all.
pub fn match_truss(catalog: &Catalog, name: &str) -> Option<String> {
    let toks = tokens(name);
    let families = TrussFamily::list(catalog);
    let joined = toks.join(" ");
    let code = families
        .iter()
        .find(|c| toks.iter().any(|t| t == *c || t.starts_with(c.as_str())))
        .cloned()
        .or_else(|| {
            families
                .iter()
                .find(|c| joined.contains(c.as_str()))
                .cloned()
        })
        .or_else(|| families.iter().find(|c| *c == "f34").cloned())
        .or_else(|| families.first().cloned())?;
    let fam = TrussFamily::from_catalog(catalog, &code).ok()?;
    let wanted = toks
        .iter()
        .filter(|t| !t.starts_with(&code))
        .find_map(|t| length_mm(t));
    let best = match wanted {
        Some(w) => fam
            .straights
            .iter()
            .min_by_key(|(mm, _)| mm.abs_diff(w))?
            .1
            .clone(),
        None => fam.straights.iter().max_by_key(|(mm, _)| *mm)?.1.clone(),
    };
    Some(best)
}

/// A catalog item whose name or id matches `name` well (all tokens of the
/// item name occur in `name`), preferring longer item names.
pub fn match_item(catalog: &Catalog, name: &str) -> Option<String> {
    let toks = tokens(name);
    if toks.is_empty() {
        return None;
    }
    let joined = toks.join(" ");
    let mut best: Option<(usize, &str)> = None;
    for item in catalog.items() {
        // Truss segments are handled by `match_truss`.
        if matches!(&item.params, ItemParams::Truss(t) if !matches!(t.shape, TrussShape::Straight { .. }))
        {
            continue;
        }
        let item_toks: Vec<String> = tokens(&item.name)
            .into_iter()
            .filter(|t| t.len() > 1 && t.starts_with(|c: char| c.is_ascii_alphabetic()))
            .collect();
        if item_toks.is_empty() {
            continue;
        }
        if item_toks.iter().all(|t| joined.contains(t.as_str())) {
            let score = item_toks.iter().map(String::len).sum::<usize>();
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, &item.id));
            }
        }
    }
    best.map(|(_, id)| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use by_core::DmxAddress;

    const GSD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<GeneralSceneDescription verMajor="1" verMinor="6" provider="test" providerVersion="1">
  <Scene>
    <AUXData>
      <Symdef name="F34 2m" uuid="S1"><ChildList><Geometry3D fileName="truss.3ds"/></ChildList></Symdef>
    </AUXData>
    <Layers>
      <Layer name="Rig" uuid="L1">
        <ChildList>
          <Fixture name="Spot 1" uuid="F1">
            <Matrix>{0,1,0}{-1,0,0}{0,0,1}{1000,0,6000}</Matrix>
            <GDTFSpec>Generic@Moving Spot</GDTFSpec>
            <GDTFMode>Standard</GDTFMode>
            <FixtureID>101</FixtureID>
            <FixtureIDNumeric>101</FixtureIDNumeric>
            <Addresses><Address break="0">1025</Address></Addresses>
          </Fixture>
          <Truss name="Truss A" uuid="T1">
            <Matrix>{1,0,0}{0,1,0}{0,0,1}{0,0,6000}</Matrix>
            <Geometries><Symbol uuid="X" symdef="S1"/></Geometries>
            <ChildList>
              <Fixture name="Par" uuid="F2">
                <Matrix>{1,0,0}{0,1,0}{0,0,1}{500,0,0}</Matrix>
                <GDTFSpec>Generic@LED Par.gdtf</GDTFSpec>
                <Addresses><Address break="0">2.10</Address></Addresses>
              </Fixture>
            </ChildList>
          </Truss>
          <SceneObject name="Mystery" uuid="O1"/>
          <SceneObject name="Flight case" uuid="O3"/>
          <FocusPoint name="FP" uuid="P1"/>
          <GroupObject name="G" uuid="G1"><ChildList><SceneObject name="In" uuid="O2"/></ChildList></GroupObject>
        </ChildList>
      </Layer>
    </Layers>
  </Scene>
</GeneralSceneDescription>"#;

    fn import() -> MvrImport {
        let mvr = MvrScene::from_description_xml(GSD).unwrap();
        import_mvr(&mvr, &Catalog::builtin())
    }

    fn by_name<'a>(s: &'a Scene, n: &str) -> &'a SceneObject {
        s.objects.iter().find(|o| o.name == n).unwrap()
    }

    #[test]
    fn converts_fixtures() {
        let r = import();
        let spot = by_name(&r.scene, "Spot 1");
        let ObjectKind::Fixture {
            fixture_type,
            mode,
            address,
            fid,
        } = &spot.kind
        else {
            panic!("not a fixture");
        };
        assert_eq!(fixture_type, "user/generic-moving-spot");
        assert_eq!(mode, "Standard");
        assert_eq!(*address, Some(DmxAddress::new(2, 1).unwrap()));
        assert_eq!(*fid, Some(101));
        assert!((spot.transform.translation - Vec3::new(1.0, 0.0, 6.0)).length() < 1e-5);
        // 90° yaw.
        assert!((spot.transform.rotation * Vec3::X - Vec3::Y).length() < 1e-5);

        let par = by_name(&r.scene, "Par");
        assert!((par.transform.translation - Vec3::new(0.5, 0.0, 6.0)).length() < 1e-5);
        let truss = by_name(&r.scene, "Truss A");
        assert_eq!(par.parent, Some(truss.id));
        match &par.kind {
            ObjectKind::Fixture {
                fixture_type,
                address,
                ..
            } => {
                assert_eq!(fixture_type, "user/generic-led-par");
                assert_eq!(*address, Some(DmxAddress::new(1, 10).unwrap()));
            }
            _ => panic!(),
        }
        assert_eq!(r.fixture_types.len(), 2);
        // Not embedded in a bare XML.
        assert!(r.fixture_types.iter().all(|t| t.gdtf.is_none()));
        assert!(r.warnings.iter().any(|w| w.contains("not embedded")));
    }

    #[test]
    fn converts_truss_groups_and_placeholders() {
        let r = import();
        let truss = by_name(&r.scene, "Truss A");
        assert_eq!(
            truss.kind,
            ObjectKind::LibraryItem {
                item: "truss/f34/2000".into()
            }
        );
        let layer = by_name(&r.scene, "Rig");
        assert_eq!(layer.kind, ObjectKind::Group);
        assert_eq!(truss.parent, Some(layer.id));
        let g = by_name(&r.scene, "G");
        assert_eq!(g.kind, ObjectKind::Group);
        assert_eq!(by_name(&r.scene, "In").parent, Some(g.id));
        let m = by_name(&r.scene, "Mystery");
        assert_eq!(
            m.kind,
            ObjectKind::LibraryItem {
                item: PLACEHOLDER_ITEM.into()
            }
        );
        assert_eq!(m.transform.scale, Vec3::splat(PLACEHOLDER_SIZE));
        let fc = by_name(&r.scene, "Flight case");
        assert_eq!(
            fc.kind,
            ObjectKind::LibraryItem {
                item: "props/box/flightcase".into()
            }
        );
        assert!(r.scene.objects.iter().all(|o| o.name != "FP"));
        assert!(r.summary().contains("2 fixtures"));
    }

    #[test]
    fn embedded_gdtf_and_default_mode() {
        let gdtf = by_gdtf::write_gdtf(
            r#"<GDTF DataVersion="1.1"><FixtureType Name="X"><DMXModes><DMXMode Name="Mode A"/></DMXModes></FixtureType></GDTF>"#,
            &[],
        )
        .unwrap();
        let archive = by_gdtf::write_zip(&[
            ("GeneralSceneDescription.xml", GSD.as_bytes()),
            ("Generic@LED Par.gdtf", &gdtf),
        ])
        .unwrap();
        let mvr = MvrScene::from_bytes(&archive).unwrap();
        let r = import_mvr(&mvr, &Catalog::builtin());
        let par_type = r
            .fixture_types
            .iter()
            .find(|t| t.id == "user/generic-led-par")
            .unwrap();
        assert!(par_type.gdtf.is_some());
        match &by_name(&r.scene, "Par").kind {
            ObjectKind::Fixture { mode, .. } => assert_eq!(mode, "Mode A"),
            _ => panic!(),
        }
    }

    #[test]
    fn geometry3d_meshes_become_mesh_objects() {
        // A 2 m x 1 m x 0.5 m box as glb (meters) and as 3ds (millimeters).
        let lib = by_library::primitives::cuboid(Vec3::ZERO, Vec3::new(2.0, 1.0, 0.5));
        let glb = by_gdtf::glb::write_glb(
            &[by_gdtf::glb::GlbMesh {
                positions: &lib.positions,
                normals: &lib.normals,
                indices: &lib.indices,
                color: Some([0.8, 0.1, 0.1, 1.0]),
                metallic_roughness: None,
            }],
            "t",
        )
        .unwrap();
        let mut mm = ModelMesh::from_glb(&glb).unwrap();
        mm.scale(Vec3::splat(1000.0));
        let tds = by_gdtf::model_mesh::write_3ds(&mm);
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<GeneralSceneDescription verMajor="1" verMinor="6">
  <Scene>
    <AUXData>
      <Symdef name="Riser" uuid="S1"><ChildList><Geometry3D fileName="riser.3ds"/></ChildList></Symdef>
    </AUXData>
    <Layers><Layer name="Set" uuid="L1"><ChildList>
      <SceneObject name="Box" uuid="O1">
        <Matrix>{1,0,0}{0,1,0}{0,0,1}{1000,2000,0}</Matrix>
        <Geometries><Geometry3D fileName="box.glb"/></Geometries>
      </SceneObject>
      <SceneObject name="Box 2" uuid="O2">
        <Geometries><Geometry3D fileName="box.glb"/></Geometries>
      </SceneObject>
      <SceneObject name="Risers" uuid="O3">
        <Geometries>
          <Symbol uuid="X1" symdef="S1"/>
          <Symbol uuid="X2" symdef="S1"><Matrix>{1,0,0}{0,1,0}{0,0,1}{3000,0,0}</Matrix></Symbol>
        </Geometries>
      </SceneObject>
      <Truss name="Odd truss" uuid="T1">
        <Geometries><Geometry3D fileName="box.glb"/></Geometries>
      </Truss>
      <SceneObject name="Broken" uuid="O4">
        <Geometries><Geometry3D fileName="missing.3ds"/></Geometries>
      </SceneObject>
    </ChildList></Layer></Layers>
  </Scene>
</GeneralSceneDescription>"#;
        let archive = by_gdtf::write_zip(&[
            ("GeneralSceneDescription.xml", xml.as_bytes()),
            ("box.glb", &glb),
            ("riser.3ds", &tds),
        ])
        .unwrap();
        let mvr = MvrScene::from_bytes(&archive).unwrap();
        let r = import_mvr(&mvr, &Catalog::builtin());

        let res_of = |n: &str| match &by_name(&r.scene, n).kind {
            ObjectKind::Mesh { resource } => resource.clone(),
            k => panic!("{n}: {k:?}"),
        };
        // Single glb, kept verbatim and shared.
        let b = res_of("Box");
        assert_eq!(b, "mvr/box.glb");
        assert_eq!(r.resources[&b], glb);
        assert_eq!(res_of("Box 2"), b);
        assert_eq!(res_of("Odd truss"), b);
        let bx = by_name(&r.scene, "Box");
        assert!((bx.transform.translation - Vec3::new(1.0, 2.0, 0.0)).length() < 1e-6);
        // Two 3ds symbols (mm) baked into one glb in meters.
        let risers = res_of("Risers");
        let mesh = ModelMesh::from_glb(&r.resources[&risers]).unwrap();
        let (lo, hi) = mesh.bounds().unwrap();
        assert!((lo - Vec3::ZERO).length() < 1e-4, "{lo}");
        assert!((hi - Vec3::new(5.0, 1.0, 0.5)).length() < 1e-4, "{hi}");
        assert_eq!(mesh.triangle_count(), 24);
        assert_eq!(r.resources.len(), 2);
        // Missing file → placeholder + warning.
        assert_eq!(
            by_name(&r.scene, "Broken").kind,
            ObjectKind::LibraryItem {
                item: PLACEHOLDER_ITEM.into()
            }
        );
        assert!(r.warnings.iter().any(|w| w.contains("missing.3ds")));
    }

    #[test]
    fn name_matching() {
        let c = Catalog::builtin();
        assert_eq!(
            fixture_type_id("Robe@Robin 600.gdtf"),
            "user/robe-robin-600"
        );
        assert_eq!(length_mm("2m"), Some(2000));
        assert_eq!(length_mm("2.5m"), Some(2500));
        assert_eq!(length_mm("3000"), Some(3000));
        assert_eq!(length_mm("200cm"), Some(2000));
        assert_eq!(length_mm("f34"), None);
        assert_eq!(
            match_truss(&c, "Truss F34 3000").as_deref(),
            Some("truss/f34/3000")
        );
        assert_eq!(
            match_truss(&c, "F34 2,9 m").as_deref(),
            Some("truss/f34/3000")
        );
        assert!(match_item(&c, "Something unknown").is_none());
    }
}
