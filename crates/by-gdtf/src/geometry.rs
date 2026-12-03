//! `<Geometries>`: the fixture's kinematic tree.
//!
//! Positions are converted to [`Affine3A`] with translations in meters,
//! relative to the parent geometry. GDTF is Z-up, right-handed; a beam is
//! emitted along the **-Z** axis of its geometry.

use crate::values::{parse_f32, parse_gdtf_matrix};
use crate::xml::Element;
use glam::Affine3A;
use serde::{Deserialize, Serialize};

/// Beam shape/optics type.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BeamType {
    #[default]
    Wash,
    Spot,
    None,
    Rectangle,
    Pc,
    Fresnel,
    Glow,
    Other(String),
}

impl BeamType {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "" | "Wash" => Self::Wash,
            "Spot" => Self::Spot,
            "None" => Self::None,
            "Rectangle" => Self::Rectangle,
            "PC" => Self::Pc,
            "Fresnel" => Self::Fresnel,
            "Glow" => Self::Glow,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Light output parameters of a `<Beam>` geometry (defaults per GDTF spec).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Beam {
    /// `Discharge`, `Tungsten`, `Halogen`, `LED`.
    pub lamp_type: String,
    /// Watts.
    pub power_consumption: f32,
    /// Lumens.
    pub luminous_flux: f32,
    /// Kelvin.
    pub color_temperature: f32,
    /// Degrees (full angle, 50% intensity).
    pub beam_angle: f32,
    /// Degrees (full angle, 10% intensity).
    pub field_angle: f32,
    pub throw_ratio: f32,
    pub rectangle_ratio: f32,
    /// Radius of the light-emitting surface in meters.
    pub beam_radius: f32,
    pub beam_type: BeamType,
    pub color_rendering_index: f32,
    pub emitter_spectrum: Option<String>,
}

impl Default for Beam {
    fn default() -> Self {
        Self {
            lamp_type: "Discharge".into(),
            power_consumption: 1000.0,
            luminous_flux: 10000.0,
            color_temperature: 6000.0,
            beam_angle: 25.0,
            field_angle: 25.0,
            throw_ratio: 1.0,
            rectangle_ratio: 1.7777,
            beam_radius: 0.05,
            beam_type: BeamType::Wash,
            color_rendering_index: 100.0,
            emitter_spectrum: None,
        }
    }
}

impl Beam {
    fn parse(el: &Element) -> Self {
        let d = Self::default();
        let f = |n: &str, def: f32| el.attr_nonempty(n).and_then(parse_f32).unwrap_or(def);
        let beam_angle = f("BeamAngle", d.beam_angle);
        Self {
            lamp_type: el
                .attr_nonempty("LampType")
                .unwrap_or("Discharge")
                .to_string(),
            power_consumption: f("PowerConsumption", d.power_consumption),
            luminous_flux: f("LuminousFlux", d.luminous_flux),
            color_temperature: f("ColorTemperature", d.color_temperature),
            beam_angle,
            field_angle: f("FieldAngle", beam_angle),
            throw_ratio: f("ThrowRatio", d.throw_ratio),
            rectangle_ratio: f("RectangleRatio", d.rectangle_ratio),
            beam_radius: f("BeamRadius", d.beam_radius),
            beam_type: BeamType::parse(el.attr("BeamType").unwrap_or("")),
            color_rendering_index: f("ColorRenderingIndex", d.color_rendering_index),
            emitter_spectrum: el.attr_nonempty("EmitterSpectrum").map(String::from),
        }
    }
}

/// DMX break offset of a geometry reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Break {
    /// 1-based DMX offset where the referenced channels start.
    pub dmx_offset: u32,
    pub dmx_break: u32,
}

/// Kind-specific data of a geometry node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeometryKind {
    /// Plain `<Geometry>`.
    General,
    /// Rotating axis (pan, tilt, …). Which attribute drives it is defined by
    /// the DMX channels referencing this geometry.
    Axis,
    Beam(Beam),
    FilterBeam,
    FilterColor,
    FilterGobo,
    FilterShaper,
    MediaServerLayer,
    MediaServerCamera,
    MediaServerMaster,
    Display,
    Laser,
    WiringObject,
    Inventory,
    Structure,
    Support,
    Magnet,
    /// Instance of a top-level geometry (`<GeometryReference>`), used for
    /// multi-instance fixtures (e.g. LED cells).
    Reference {
        /// Name of the referenced top-level geometry.
        geometry: String,
        breaks: Vec<Break>,
    },
    /// Unknown geometry element (kept so the tree is preserved).
    Other(String),
}

/// One node of the geometry tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    pub name: String,
    /// Model name, if any.
    pub model: Option<String>,
    /// Transform relative to the parent (meters).
    pub position: Affine3A,
    pub kind: GeometryKind,
    pub children: Vec<Geometry>,
}

/// Elements below a geometry that are not geometries themselves.
const NON_GEOMETRY: &[&str] = &[
    "Break",
    "Protocol",
    "PinPatch",
    "SubPhysicalUnit",
    "Wire",
    "Pin",
];

impl Geometry {
    pub(crate) fn parse(el: &Element, warnings: &mut Vec<String>) -> Option<Self> {
        if NON_GEOMETRY.contains(&el.name.as_str()) {
            return None;
        }
        let kind = match el.name.as_str() {
            "Geometry" => GeometryKind::General,
            "Axis" => GeometryKind::Axis,
            "Beam" => GeometryKind::Beam(Beam::parse(el)),
            "FilterBeam" => GeometryKind::FilterBeam,
            "FilterColor" => GeometryKind::FilterColor,
            "FilterGobo" => GeometryKind::FilterGobo,
            "FilterShaper" => GeometryKind::FilterShaper,
            "MediaServerLayer" => GeometryKind::MediaServerLayer,
            "MediaServerCamera" => GeometryKind::MediaServerCamera,
            "MediaServerMaster" => GeometryKind::MediaServerMaster,
            "Display" => GeometryKind::Display,
            "Laser" => GeometryKind::Laser,
            "WiringObject" => GeometryKind::WiringObject,
            "Inventory" => GeometryKind::Inventory,
            "Structure" => GeometryKind::Structure,
            "Support" => GeometryKind::Support,
            "Magnet" => GeometryKind::Magnet,
            "GeometryReference" => GeometryKind::Reference {
                geometry: el.attr_string("Geometry"),
                breaks: el
                    .children_named("Break")
                    .map(|b| Break {
                        dmx_offset: b
                            .attr_nonempty("DMXOffset")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(1),
                        dmx_break: b
                            .attr_nonempty("DMXBreak")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(1),
                    })
                    .collect(),
            },
            other => {
                el.attr("Name")?;
                warnings.push(format!("unknown geometry element <{other}>"));
                GeometryKind::Other(other.to_string())
            }
        };
        let position = match el.attr_nonempty("Position") {
            None => Affine3A::IDENTITY,
            Some(s) => parse_gdtf_matrix(s).unwrap_or_else(|| {
                warnings.push(format!(
                    "geometry {:?}: invalid Position {s:?}, using identity",
                    el.attr("Name").unwrap_or_default()
                ));
                Affine3A::IDENTITY
            }),
        };
        let children = el
            .children
            .iter()
            .filter_map(|c| Geometry::parse(c, warnings))
            .collect();
        Some(Self {
            name: el.attr_string("Name"),
            model: el.attr_nonempty("Model").map(String::from),
            position,
            kind,
            children,
        })
    }

    /// Depth-first search for a geometry by name in this subtree.
    pub fn find(&self, name: &str) -> Option<&Geometry> {
        if self.name == name {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(name))
    }

    /// Beam data, if this is a beam.
    pub fn beam(&self) -> Option<&Beam> {
        match &self.kind {
            GeometryKind::Beam(b) => Some(b),
            _ => None,
        }
    }

    pub fn is_axis(&self) -> bool {
        matches!(self.kind, GeometryKind::Axis)
    }

    /// Iterate over this node and all descendants (depth-first, pre-order).
    pub fn iter(&self) -> impl Iterator<Item = &Geometry> {
        let mut stack = vec![self];
        std::iter::from_fn(move || {
            let g = stack.pop()?;
            stack.extend(g.children.iter().rev());
            Some(g)
        })
    }
}

/// A geometry node placed in the fixture: the tree flattened, with
/// [`GeometryKind::Reference`] nodes expanded into the referenced subtree.
#[derive(Debug, Clone)]
pub struct GeometryInstance<'a> {
    pub geometry: &'a Geometry,
    /// Unique instance path, e.g. `"Base/Yoke/Head/Beam"` or
    /// `"Body/Cell 2/Beam"`.
    pub path: String,
    /// Index of the parent instance in the flattened list.
    pub parent: Option<usize>,
    /// Transform relative to the parent instance (meters).
    pub local: Affine3A,
    /// Transform relative to the fixture origin (meters).
    pub transform: Affine3A,
    /// Name of the enclosing geometry reference (cell), if any.
    pub reference: Option<&'a str>,
    /// Index of the enclosing reference among all references in the tree
    /// (0-based, document order); used as cell index.
    pub cell: Option<usize>,
}

pub(crate) fn flatten<'a>(
    root: &'a Geometry,
    lookup: &dyn Fn(&str) -> Option<&'a Geometry>,
) -> Vec<GeometryInstance<'a>> {
    let mut out = Vec::new();
    let mut cells = 0usize;
    #[allow(clippy::too_many_arguments)]
    fn rec<'a>(
        g: &'a Geometry,
        parent: Option<usize>,
        parent_tf: Affine3A,
        parent_path: &str,
        reference: Option<(&'a str, usize)>,
        lookup: &dyn Fn(&str) -> Option<&'a Geometry>,
        out: &mut Vec<GeometryInstance<'a>>,
        cells: &mut usize,
        depth: usize,
    ) {
        if depth > 32 {
            return; // guard against reference cycles
        }
        let path = if parent_path.is_empty() {
            g.name.clone()
        } else {
            format!("{parent_path}/{}", g.name)
        };
        let transform = parent_tf * g.position;
        let idx = out.len();
        out.push(GeometryInstance {
            geometry: g,
            path: path.clone(),
            parent,
            local: g.position,
            transform,
            reference: reference.map(|r| r.0),
            cell: reference.map(|r| r.1),
        });
        if let GeometryKind::Reference { geometry, .. } = &g.kind {
            let cell = *cells;
            *cells += 1;
            if let Some(target) = lookup(geometry) {
                // The referenced geometry's own position is ignored; the
                // reference positions it. Its children are instantiated.
                for c in &target.children {
                    rec(
                        c,
                        Some(idx),
                        transform,
                        &path,
                        Some((&g.name, cell)),
                        lookup,
                        out,
                        cells,
                        depth + 1,
                    );
                }
                // A referenced geometry may itself be a beam etc.: expose it
                // as a child carrying its kind.
                if !matches!(target.kind, GeometryKind::General) {
                    out.push(GeometryInstance {
                        geometry: target,
                        path: format!("{path}/{}", target.name),
                        parent: Some(idx),
                        local: Affine3A::IDENTITY,
                        transform,
                        reference: Some(&g.name),
                        cell: Some(cell),
                    });
                }
            }
        }
        for c in &g.children {
            rec(
                c,
                Some(idx),
                transform,
                &path,
                reference,
                lookup,
                out,
                cells,
                depth + 1,
            );
        }
    }
    rec(
        root,
        None,
        Affine3A::IDENTITY,
        "",
        None,
        lookup,
        &mut out,
        &mut cells,
        0,
    );
    out
}
