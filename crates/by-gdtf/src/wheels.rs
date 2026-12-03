//! `<Wheels>`: color, gobo, prism and animation wheels.

use crate::values::{ColorCie, parse_gdtf_rotation};
use crate::xml::Element;
use glam::Mat3;
use serde::{Deserialize, Serialize};

/// One prism facet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrismFacet {
    pub color: ColorCie,
    /// Rotation/offset of the facet image (3x3, as in the file).
    pub rotation: Mat3,
}

/// One slot of a wheel.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WheelSlot {
    pub name: String,
    /// Filter color (default white).
    pub color: ColorCie,
    /// Name of a filter in the physical description, if referenced.
    pub filter: Option<String>,
    /// Gobo image file name **without** extension (lives in `wheels/`).
    pub media_file_name: Option<String>,
    /// Prism facets; non-empty for prism slots.
    pub facets: Vec<PrismFacet>,
}

impl WheelSlot {
    /// `true` for slots that are an open hole (no gobo image, no prism,
    /// white).
    pub fn is_open(&self) -> bool {
        self.media_file_name.is_none() && self.facets.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Wheel {
    pub name: String,
    pub slots: Vec<WheelSlot>,
}

impl Wheel {
    /// Slot by 1-based index (as used by `WheelSlotIndex`).
    pub fn slot(&self, index_1based: u32) -> Option<&WheelSlot> {
        let i = index_1based.checked_sub(1)?;
        self.slots.get(i as usize)
    }

    pub(crate) fn parse(el: &Element) -> Self {
        Self {
            name: el.attr_string("Name"),
            slots: el
                .children_named("Slot")
                .map(|s| WheelSlot {
                    name: s.attr_string("Name"),
                    color: s
                        .attr_nonempty("Color")
                        .and_then(ColorCie::parse)
                        .unwrap_or_default(),
                    filter: s.attr_nonempty("Filter").map(String::from),
                    media_file_name: s.attr_nonempty("MediaFileName").map(String::from),
                    facets: s
                        .children_named("Facet")
                        .map(|f| PrismFacet {
                            color: f
                                .attr_nonempty("Color")
                                .and_then(ColorCie::parse)
                                .unwrap_or_default(),
                            rotation: f
                                .attr_nonempty("Rotation")
                                .and_then(parse_gdtf_rotation)
                                .unwrap_or(Mat3::IDENTITY),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}
