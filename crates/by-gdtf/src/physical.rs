//! `<PhysicalDescriptions>` and `<Models>`.

use crate::values::{ColorCie, parse_f32};
use crate::xml::Element;
use serde::{Deserialize, Serialize};

/// A light source emitter (e.g. the red LED die).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Emitter {
    pub name: String,
    pub color: Option<ColorCie>,
    /// Dominant wavelength in nm.
    pub dominant_wave_length: Option<f32>,
    pub diode_part: Option<String>,
}

/// A subtractive filter (e.g. a CMY flag or a wheel filter).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Filter {
    pub name: String,
    pub color: ColorCie,
}

/// Color space of the fixture's additive mixing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorSpace {
    pub name: String,
    /// `Custom`, `sRGB`, `ProPhoto` or `ANSI`.
    pub mode: String,
    pub red: Option<ColorCie>,
    pub green: Option<ColorCie>,
    pub blue: Option<ColorCie>,
    pub white_point: Option<ColorCie>,
}

impl Default for ColorSpace {
    fn default() -> Self {
        Self {
            name: String::new(),
            mode: "sRGB".into(),
            red: None,
            green: None,
            blue: None,
            white_point: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PhysicalDescriptions {
    pub emitters: Vec<Emitter>,
    pub filters: Vec<Filter>,
    pub color_space: ColorSpace,
    pub additional_color_spaces: Vec<ColorSpace>,
    /// Weight in kg, if given.
    pub weight: Option<f32>,
    /// Leg height in m, if given.
    pub leg_height: Option<f32>,
}

fn parse_color_space(el: &Element) -> ColorSpace {
    let c = |n: &str| el.attr_nonempty(n).and_then(ColorCie::parse);
    ColorSpace {
        name: el.attr_string("Name"),
        mode: el.attr_nonempty("Mode").unwrap_or("sRGB").to_string(),
        red: c("Red"),
        green: c("Green"),
        blue: c("Blue"),
        white_point: c("WhitePoint"),
    }
}

impl PhysicalDescriptions {
    pub(crate) fn parse(el: Option<&Element>) -> Self {
        let Some(el) = el else {
            return Self::default();
        };
        let props = el.child("Properties");
        let prop_value = |name: &str| {
            props
                .and_then(|p| p.child(name))
                .and_then(|e| e.attr_nonempty("Value"))
                .and_then(parse_f32)
        };
        Self {
            emitters: el
                .list("Emitters", "Emitter")
                .map(|e| Emitter {
                    name: e.attr_string("Name"),
                    color: e.attr_nonempty("Color").and_then(ColorCie::parse),
                    dominant_wave_length: e.attr_nonempty("DominantWaveLength").and_then(parse_f32),
                    diode_part: e.attr_nonempty("DiodePart").map(String::from),
                })
                .collect(),
            filters: el
                .list("Filters", "Filter")
                .map(|f| Filter {
                    name: f.attr_string("Name"),
                    color: f
                        .attr_nonempty("Color")
                        .and_then(ColorCie::parse)
                        .unwrap_or_default(),
                })
                .collect(),
            color_space: el
                .child("ColorSpace")
                .map(parse_color_space)
                .unwrap_or_default(),
            additional_color_spaces: el
                .list("AdditionalColorSpaces", "ColorSpace")
                .map(parse_color_space)
                .collect(),
            weight: prop_value("Weight"),
            leg_height: prop_value("LegHeight"),
        }
    }

    pub fn emitter(&self, name: &str) -> Option<&Emitter> {
        self.emitters.iter().find(|e| e.name == name)
    }

    pub fn filter(&self, name: &str) -> Option<&Filter> {
        self.filters.iter().find(|f| f.name == name)
    }
}

/// Basic shape of a model when no mesh file is supplied.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PrimitiveType {
    #[default]
    Undefined,
    Cube,
    Cylinder,
    Sphere,
    Base,
    Yoke,
    Head,
    Scanner,
    Conventional,
    Pigtail,
    Base1_1,
    Scanner1_1,
    Conventional1_1,
    Other(String),
}

impl PrimitiveType {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "" | "Undefined" => Self::Undefined,
            "Cube" => Self::Cube,
            "Cylinder" => Self::Cylinder,
            "Sphere" => Self::Sphere,
            "Base" => Self::Base,
            "Yoke" => Self::Yoke,
            "Head" => Self::Head,
            "Scanner" => Self::Scanner,
            "Conventional" => Self::Conventional,
            "Pigtail" => Self::Pigtail,
            "Base1_1" => Self::Base1_1,
            "Scanner1_1" => Self::Scanner1_1,
            "Conventional1_1" => Self::Conventional1_1,
            other => Self::Other(other.to_string()),
        }
    }
}

/// A model: bounding dimensions plus optional mesh file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    /// Size along X in meters.
    pub length: f32,
    /// Size along Y in meters.
    pub width: f32,
    /// Size along Z in meters.
    pub height: f32,
    pub primitive_type: PrimitiveType,
    /// Mesh file name **without** extension (`models/gltf/<file>.glb`,
    /// `models/3ds/<file>.3ds`, …).
    pub file: Option<String>,
}

impl Model {
    pub(crate) fn parse(el: &Element) -> Self {
        let f = |n: &str| el.attr_nonempty(n).and_then(parse_f32).unwrap_or(0.0);
        Self {
            name: el.attr_string("Name"),
            length: f("Length"),
            width: f("Width"),
            height: f("Height"),
            primitive_type: PrimitiveType::parse(el.attr("PrimitiveType").unwrap_or("")),
            file: el.attr_nonempty("File").map(String::from),
        }
    }
}
