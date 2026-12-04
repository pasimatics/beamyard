//! The GDTF `FixtureType` root and convenience lookups.

use crate::GdtfError;
use crate::archive::{read_zip, take_ci};
use crate::attributes::AttributeDefinitions;
use crate::dmx_mode::{DmxChannel, DmxMode};
use crate::geometry::{Beam, Geometry, GeometryInstance, GeometryKind, flatten};
use crate::physical::{Model, PhysicalDescriptions};
use crate::wheels::Wheel;
use crate::xml::{self, Element};
use std::collections::BTreeMap;

/// A parsed GDTF fixture type.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FixtureType {
    /// GDTF `DataVersion` (e.g. `"1.1"`).
    pub data_version: String,
    pub name: String,
    pub short_name: String,
    pub long_name: String,
    pub manufacturer: String,
    pub description: String,
    /// UUID string.
    pub fixture_type_id: String,
    pub ref_ft: Option<String>,
    pub thumbnail: Option<String>,
    pub can_have_children: bool,
    pub attribute_definitions: AttributeDefinitions,
    pub wheels: Vec<Wheel>,
    pub physical_descriptions: PhysicalDescriptions,
    pub models: Vec<Model>,
    /// Top-level geometries (the mode's root plus referenced templates).
    pub geometries: Vec<Geometry>,
    pub dmx_modes: Vec<DmxMode>,
    /// Other files of the archive (wheel images, model meshes, thumbnails),
    /// keyed by archive path such as `wheels/gobo1.png`.
    pub resources: BTreeMap<String, Vec<u8>>,
    /// Non-fatal problems found while parsing.
    pub warnings: Vec<String>,
}

/// A DMX channel of a mode, placed at absolute offsets (geometry references
/// expanded).
#[derive(Debug, Clone)]
pub struct ChannelInstance<'a> {
    pub channel: &'a DmxChannel,
    /// Absolute 1-based offsets within the DMX break, MSB first. Empty for
    /// virtual channels.
    pub offsets: Vec<u32>,
    pub dmx_break: u32,
    /// Geometry reference (cell) the channel instance belongs to.
    pub reference: Option<String>,
    /// Cell index (document order of geometry references), if any.
    pub cell: Option<usize>,
}

impl FixtureType {
    /// Parse a `.gdtf` archive.
    pub fn from_gdtf_bytes(bytes: &[u8]) -> Result<Self, GdtfError> {
        let mut files = read_zip(bytes)?;
        let desc = take_ci(&mut files, "description.xml")
            .ok_or_else(|| GdtfError::MissingFile("description.xml".into()))?;
        let text =
            std::str::from_utf8(&desc).map_err(|_| GdtfError::Utf8("description.xml".into()))?;
        let mut ft = Self::from_description_xml(text)?;
        ft.resources = files;
        Ok(ft)
    }

    /// Parse a bare `description.xml`.
    pub fn from_description_xml(xml: &str) -> Result<Self, GdtfError> {
        let root = xml::parse(xml)?;
        Self::from_element(&root)
    }

    fn from_element(root: &Element) -> Result<Self, GdtfError> {
        let (data_version, ft) = match root.name.as_str() {
            "GDTF" => (
                root.attr_string("DataVersion"),
                root.child("FixtureType")
                    .ok_or_else(|| GdtfError::MissingElement("FixtureType".into()))?,
            ),
            // Tolerate a bare <FixtureType> root.
            "FixtureType" => (String::new(), root),
            other => {
                return Err(GdtfError::MissingElement(format!(
                    "GDTF (found <{other}> as root)"
                )));
            }
        };
        let mut warnings = Vec::new();
        let geometries: Vec<Geometry> = ft
            .child("Geometries")
            .map(|g| {
                g.children
                    .iter()
                    .filter_map(|c| Geometry::parse(c, &mut warnings))
                    .collect()
            })
            .unwrap_or_default();
        let dmx_modes: Vec<DmxMode> = ft.list("DMXModes", "DMXMode").map(DmxMode::parse).collect();
        let mut out = Self {
            data_version,
            name: ft.attr_string("Name"),
            short_name: ft.attr_string("ShortName"),
            long_name: ft.attr_string("LongName"),
            manufacturer: ft.attr_string("Manufacturer"),
            description: ft.attr_string("Description"),
            fixture_type_id: ft.attr_string("FixtureTypeID"),
            ref_ft: ft.attr_nonempty("RefFT").map(String::from),
            thumbnail: ft.attr_nonempty("Thumbnail").map(String::from),
            can_have_children: ft.attr("CanHaveChildren") != Some("No"),
            attribute_definitions: AttributeDefinitions::parse(ft.child("AttributeDefinitions")),
            wheels: ft.list("Wheels", "Wheel").map(Wheel::parse).collect(),
            physical_descriptions: PhysicalDescriptions::parse(ft.child("PhysicalDescriptions")),
            models: ft.list("Models", "Model").map(Model::parse).collect(),
            geometries,
            dmx_modes,
            resources: BTreeMap::new(),
            warnings,
        };
        out.validate();
        Ok(out)
    }

    /// Collect consistency warnings (dangling references etc.).
    fn validate(&mut self) {
        let mut w = Vec::new();
        if self.name.is_empty() {
            w.push("fixture type has no Name".to_string());
        }
        if self.dmx_modes.is_empty() {
            w.push("fixture type has no DMX modes".to_string());
        }
        for g in self.geometries.iter().flat_map(|g| g.iter()) {
            if let Some(m) = &g.model
                && self.model(m).is_none()
            {
                w.push(format!(
                    "geometry {:?} references unknown model {m:?}",
                    g.name
                ));
            }
            if let GeometryKind::Reference { geometry, .. } = &g.kind
                && self.top_level_geometry(geometry).is_none()
            {
                w.push(format!(
                    "geometry reference {:?} points to unknown top-level geometry {geometry:?}",
                    g.name
                ));
            }
        }
        for mode in &self.dmx_modes {
            if !mode.geometry.is_empty() && self.top_level_geometry(&mode.geometry).is_none() {
                w.push(format!(
                    "mode {:?}: unknown geometry {:?}",
                    mode.name, mode.geometry
                ));
            }
            for rel in &mode.relations {
                for (role, name) in [("master", &rel.master), ("follower", &rel.follower)] {
                    let chan = name.split('.').next().unwrap_or(name);
                    if mode.channel_by_name(chan).is_none() {
                        w.push(format!(
                            "mode {:?}: relation {:?} {role} {name:?} matches no DMX channel",
                            mode.name, rel.name
                        ));
                    }
                }
            }
            for ch in &mode.channels {
                if self.find_geometry(&ch.geometry).is_none() {
                    w.push(format!(
                        "mode {:?}: channel {:?} references unknown geometry",
                        mode.name,
                        ch.name()
                    ));
                }
                for f in ch.functions() {
                    if let Some(wheel) = &f.wheel
                        && self.wheel(wheel).is_none()
                    {
                        w.push(format!(
                            "mode {:?}: function {:?} references unknown wheel {wheel:?}",
                            mode.name, f.name
                        ));
                    }
                    if f.attribute != "NoFeature"
                        && !self.attribute_definitions.attributes.is_empty()
                        && self.attribute_definitions.get(&f.attribute).is_none()
                    {
                        w.push(format!(
                            "mode {:?}: function {:?} uses undefined attribute {:?}",
                            mode.name, f.name, f.attribute
                        ));
                    }
                }
            }
        }
        self.warnings.extend(w);
    }

    /// Find a DMX mode by name (exact, then case-insensitive).
    pub fn mode(&self, name: &str) -> Option<&DmxMode> {
        self.dmx_modes.iter().find(|m| m.name == name).or_else(|| {
            self.dmx_modes
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(name))
        })
    }

    /// Number of DMX slots a mode occupies (DMX break 1, geometry
    /// references expanded). `None` if the mode does not exist.
    pub fn mode_footprint(&self, mode: &str) -> Option<usize> {
        let mode = self.mode(mode)?;
        Some(
            self.mode_channels(mode)
                .iter()
                .filter(|c| c.dmx_break == 1)
                .flat_map(|c| c.offsets.iter())
                .copied()
                .max()
                .unwrap_or(0) as usize,
        )
    }

    pub fn wheel(&self, name: &str) -> Option<&Wheel> {
        self.wheels.iter().find(|w| w.name == name)
    }

    pub fn model(&self, name: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.name == name)
    }

    pub fn top_level_geometry(&self, name: &str) -> Option<&Geometry> {
        self.geometries.iter().find(|g| g.name == name)
    }

    /// Find a geometry by name anywhere in the trees.
    pub fn find_geometry(&self, name: &str) -> Option<&Geometry> {
        self.geometries.iter().find_map(|g| g.find(name))
    }

    /// Root geometry of a mode (falls back to the first top-level geometry).
    pub fn mode_root(&self, mode: &DmxMode) -> Option<&Geometry> {
        self.top_level_geometry(&mode.geometry)
            .or_else(|| self.geometries.first())
    }

    /// The mode's geometry tree flattened, with references expanded and
    /// transforms accumulated (meters, relative to the fixture origin).
    pub fn geometry_instances(&self, mode: &DmxMode) -> Vec<GeometryInstance<'_>> {
        match self.mode_root(mode) {
            Some(root) => flatten(root, &|n| self.top_level_geometry(n)),
            None => Vec::new(),
        }
    }

    /// All beams of a mode's geometry tree with their placement.
    pub fn beams(&self, mode: &DmxMode) -> Vec<(GeometryInstance<'_>, &Beam)> {
        self.geometry_instances(mode)
            .into_iter()
            .filter_map(|g| g.geometry.beam().map(|b| (g.clone(), b)))
            .collect()
    }

    /// The axis geometry driven by `attribute` in `mode` (e.g. `"Pan"`).
    pub fn axis_for_attribute(&self, mode: &DmxMode, attribute: &str) -> Option<&Geometry> {
        let name = mode.geometry_for_attribute(attribute)?;
        self.find_geometry(name).filter(|g| g.is_axis())
    }

    /// Expand the mode's channels to absolute offsets, instantiating
    /// template channels once per geometry reference.
    pub fn mode_channels<'a>(&'a self, mode: &'a DmxMode) -> Vec<ChannelInstance<'a>> {
        let instances = self.geometry_instances(mode);
        // (reference name, cell, breaks, names of template geometries)
        struct RefInfo<'b> {
            name: &'b str,
            cell: usize,
            breaks: &'b [crate::geometry::Break],
            templates: Vec<&'b str>,
        }
        let mut refs: Vec<RefInfo<'_>> = Vec::new();
        for inst in &instances {
            if let GeometryKind::Reference { geometry, breaks } = &inst.geometry.kind {
                let templates = self
                    .top_level_geometry(geometry)
                    .map(|t| t.iter().map(|g| g.name.as_str()).collect())
                    .unwrap_or_default();
                refs.push(RefInfo {
                    name: &inst.geometry.name,
                    cell: inst.cell.unwrap_or(refs.len()),
                    breaks,
                    templates,
                });
            }
        }
        // Cell index of a reference is its order among references.
        for (i, r) in refs.iter_mut().enumerate() {
            r.cell = i;
        }
        let mut out = Vec::new();
        for ch in &mode.channels {
            let templ: Vec<&RefInfo<'_>> = refs
                .iter()
                .filter(|r| r.templates.contains(&ch.geometry.as_str()))
                .collect();
            if !templ.is_empty() {
                for r in templ {
                    let brk = r
                        .breaks
                        .iter()
                        .find(|b| Some(b.dmx_break) == ch.dmx_break)
                        .or_else(|| r.breaks.first())
                        .copied()
                        .unwrap_or(crate::geometry::Break {
                            dmx_offset: 1,
                            dmx_break: 1,
                        });
                    out.push(ChannelInstance {
                        channel: ch,
                        offsets: ch.offset.iter().map(|o| o + brk.dmx_offset - 1).collect(),
                        dmx_break: brk.dmx_break,
                        reference: Some(r.name.to_string()),
                        cell: Some(r.cell),
                    });
                }
                continue;
            }
            let direct_ref = refs.iter().find(|r| r.name == ch.geometry);
            out.push(ChannelInstance {
                channel: ch,
                offsets: ch.offset.clone(),
                dmx_break: ch.dmx_break.unwrap_or(1),
                reference: direct_ref.map(|r| r.name.to_string()),
                cell: direct_ref.map(|r| r.cell),
            });
        }
        out
    }

    /// Image bytes for a wheel slot media file (`wheels/<name>.<ext>`).
    pub fn wheel_image(&self, media_file_name: &str) -> Option<(&str, &[u8])> {
        self.resource_with_stem("wheels/", media_file_name, &["png", "jpg", "jpeg", "svg"])
    }

    /// Mesh file for a model: glTF binary first (GDTF 1.2:
    /// `models/gltf/<file>.glb`, then the `gltf_low` / `gltf_high` level of
    /// detail folders), then 3DS (GDTF 1.0/1.1: `models/3ds/<file>.3ds`,
    /// `3ds_low`, `3ds_high`). SVG drawings are ignored.
    pub fn model_file(&self, model: &Model) -> Option<(&str, &[u8])> {
        let file = model.file.as_deref()?;
        const DIRS: &[(&str, &[&str])] = &[
            ("models/gltf/", &["glb"]),
            ("models/gltf_low/", &["glb"]),
            ("models/gltf_high/", &["glb"]),
            ("models/3ds/", &["3ds"]),
            ("models/3ds_low/", &["3ds"]),
            ("models/3ds_high/", &["3ds"]),
        ];
        DIRS.iter()
            .find_map(|(dir, exts)| self.resource_with_stem(dir, file, exts))
    }

    /// The model's mesh, sized to its `Length × Width × Height` (see
    /// [`crate::model_mesh::load_gdtf_model`]). `None` if the model has no
    /// mesh file in the archive.
    pub fn model_mesh(
        &self,
        model: &Model,
    ) -> Option<Result<crate::ModelMesh, crate::ModelMeshError>> {
        let (path, bytes) = self.model_file(model)?;
        Some(crate::model_mesh::load_gdtf_model(
            path,
            bytes,
            glam::Vec3::new(model.length, model.width, model.height),
        ))
    }

    fn resource_with_stem(&self, dir: &str, stem: &str, exts: &[&str]) -> Option<(&str, &[u8])> {
        // Exact name first (some files include the extension).
        let direct = format!("{dir}{stem}");
        if let Some((k, v)) = self.resources.get_key_value(&direct) {
            return Some((k.as_str(), v.as_slice()));
        }
        for ext in exts {
            let wanted = format!("{dir}{stem}.{ext}");
            if let Some((k, v)) = self
                .resources
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&wanted))
            {
                return Some((k.as_str(), v.as_slice()));
            }
        }
        None
    }
}
