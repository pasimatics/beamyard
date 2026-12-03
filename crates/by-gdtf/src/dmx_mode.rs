//! `<DMXModes>`: modes, channels, logical channels, channel functions, sets.

use crate::values::{DmxValue, parse_f32};
use crate::xml::Element;
use serde::{Deserialize, Serialize};

/// Which master a logical channel reacts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Master {
    #[default]
    None,
    Grand,
    Group,
}

/// Snap behaviour of a logical channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Snap {
    #[default]
    No,
    Yes,
    On,
    Off,
}

/// A named DMX sub-range of a channel function (e.g. "Closed", "Red").
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChannelSet {
    pub name: String,
    pub dmx_from: DmxValue,
    /// Falls back to the channel function's physical range when absent.
    pub physical_from: Option<f32>,
    pub physical_to: Option<f32>,
    /// 1-based wheel slot index (0/absent = not a slot).
    pub wheel_slot_index: Option<u32>,
}

/// A channel function: a DMX range mapped to an attribute and a physical
/// range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelFunction {
    pub name: String,
    pub attribute: String,
    pub original_attribute: Option<String>,
    pub dmx_from: DmxValue,
    pub default: DmxValue,
    pub physical_from: f32,
    pub physical_to: f32,
    pub real_fade: f32,
    pub real_acceleration: f32,
    pub wheel: Option<String>,
    pub emitter: Option<String>,
    pub filter: Option<String>,
    pub color_space: Option<String>,
    pub gamut: Option<String>,
    /// Name of a DMX channel (`Geometry_Attribute`) or channel function
    /// (`Geometry_Attribute.Attribute.Function`) that enables this function.
    pub mode_master: Option<String>,
    pub mode_from: DmxValue,
    pub mode_to: DmxValue,
    pub dmx_profile: Option<String>,
    pub min: f32,
    pub max: f32,
    pub custom_name: Option<String>,
    pub channel_sets: Vec<ChannelSet>,
}

impl ChannelFunction {
    fn parse(el: &Element, index: usize, legacy_default: Option<DmxValue>) -> Self {
        let dmx = |n: &str| el.attr_nonempty(n).and_then(|s| s.parse::<DmxValue>().ok());
        let f = |n: &str| el.attr_nonempty(n).and_then(parse_f32);
        let attribute = el
            .attr_nonempty("Attribute")
            .unwrap_or("NoFeature")
            .to_string();
        let physical_from = f("PhysicalFrom").unwrap_or(0.0);
        let physical_to = f("PhysicalTo").unwrap_or(1.0);
        let dmx_from = dmx("DMXFrom").unwrap_or(DmxValue::ZERO);
        Self {
            name: el
                .attr_nonempty("Name")
                .map(String::from)
                .unwrap_or_else(|| format!("{attribute} {}", index + 1)),
            original_attribute: el.attr_nonempty("OriginalAttribute").map(String::from),
            dmx_from,
            default: dmx("Default").or(legacy_default).unwrap_or(dmx_from),
            physical_from,
            physical_to,
            real_fade: f("RealFade").unwrap_or(0.0),
            real_acceleration: f("RealAcceleration").unwrap_or(0.0),
            wheel: el.attr_nonempty("Wheel").map(String::from),
            emitter: el.attr_nonempty("Emitter").map(String::from),
            filter: el.attr_nonempty("Filter").map(String::from),
            color_space: el.attr_nonempty("ColorSpace").map(String::from),
            gamut: el.attr_nonempty("Gamut").map(String::from),
            mode_master: el.attr_nonempty("ModeMaster").map(String::from),
            mode_from: dmx("ModeFrom").unwrap_or(DmxValue::ZERO),
            mode_to: dmx("ModeTo").unwrap_or(DmxValue::ZERO),
            dmx_profile: el.attr_nonempty("DMXProfile").map(String::from),
            min: f("Min").unwrap_or(physical_from),
            max: f("Max").unwrap_or(physical_to),
            custom_name: el.attr_nonempty("CustomName").map(String::from),
            channel_sets: el
                .children_named("ChannelSet")
                .map(|s| ChannelSet {
                    name: s.attr_string("Name"),
                    dmx_from: s
                        .attr_nonempty("DMXFrom")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(DmxValue::ZERO),
                    physical_from: s.attr_nonempty("PhysicalFrom").and_then(parse_f32),
                    physical_to: s.attr_nonempty("PhysicalTo").and_then(parse_f32),
                    wheel_slot_index: s
                        .attr_nonempty("WheelSlotIndex")
                        .and_then(|v| v.parse::<u32>().ok())
                        .filter(|&i| i > 0),
                })
                .collect(),
            attribute,
        }
    }
}

/// A logical channel: one attribute (e.g. `Shutter1`) with its functions.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LogicalChannel {
    pub attribute: String,
    pub snap: Snap,
    pub master: Master,
    pub mib_fade: f32,
    pub dmx_change_time_limit: f32,
    pub channel_functions: Vec<ChannelFunction>,
}

/// A DMX channel of a mode (possibly 16/24-bit or virtual).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DmxChannel {
    /// DMX break; `None` means `Overwrite` (template channels of geometry
    /// references).
    pub dmx_break: Option<u32>,
    /// 1-based offsets, most significant byte first. Empty = virtual
    /// channel (not patched to DMX).
    pub offset: Vec<u32>,
    /// `Channel.LogicalChannel.ChannelFunction` name of the initial function.
    pub initial_function: Option<String>,
    pub highlight: Option<DmxValue>,
    /// Geometry this channel controls.
    pub geometry: String,
    pub logical_channels: Vec<LogicalChannel>,
}

impl DmxChannel {
    /// Name as used in references: `<Geometry>_<Attribute>`.
    pub fn name(&self) -> String {
        format!("{}_{}", self.geometry, self.attribute())
    }

    /// Attribute of the first logical channel.
    pub fn attribute(&self) -> &str {
        self.logical_channels
            .first()
            .map(|l| l.attribute.as_str())
            .unwrap_or("")
    }

    /// Resolution in bytes (1 for virtual channels).
    pub fn bytes(&self) -> u8 {
        self.offset.len().clamp(1, 4) as u8
    }

    pub fn is_virtual(&self) -> bool {
        self.offset.is_empty()
    }

    /// All channel functions across logical channels.
    pub fn functions(&self) -> impl Iterator<Item = &ChannelFunction> {
        self.logical_channels
            .iter()
            .flat_map(|l| l.channel_functions.iter())
    }

    /// The initial function (or the first function when not specified).
    pub fn initial(&self) -> Option<&ChannelFunction> {
        if let Some(init) = &self.initial_function {
            let fname = init.rsplit('.').next().unwrap_or(init);
            if let Some(f) = self.functions().find(|f| f.name == fname) {
                return Some(f);
            }
        }
        self.functions().next()
    }

    /// Default DMX value at channel resolution.
    pub fn default_value(&self) -> u32 {
        self.initial()
            .map(|f| f.default.to_resolution(self.bytes()))
            .unwrap_or(0)
    }

    fn parse(el: &Element) -> Self {
        let mut offset: Vec<u32> = match el.attr("Offset") {
            Some(s) => s
                .split(',')
                .filter_map(|p| p.trim().parse::<u32>().ok())
                .filter(|&o| o > 0)
                .collect(),
            None => Vec::new(),
        };
        if el.attr("Offset").is_none() {
            // GDTF 1.0: Coarse/Fine/Ultra/Uber.
            for n in ["Coarse", "Fine", "Ultra", "Uber"] {
                if let Some(o) = el.attr_nonempty(n).and_then(|s| s.parse::<u32>().ok()) {
                    offset.push(o);
                }
            }
        }
        let legacy_default = el.attr_nonempty("Default").and_then(|s| s.parse().ok());
        let dmx_break = match el.attr_nonempty("DMXBreak") {
            Some("Overwrite") => None,
            Some(s) => Some(s.parse().unwrap_or(1)),
            None => Some(1),
        };
        Self {
            dmx_break,
            offset,
            initial_function: el.attr_nonempty("InitialFunction").map(String::from),
            highlight: el.attr_nonempty("Highlight").and_then(|s| s.parse().ok()),
            geometry: el.attr_string("Geometry"),
            logical_channels: el
                .children_named("LogicalChannel")
                .map(|l| LogicalChannel {
                    attribute: l.attr_string("Attribute"),
                    snap: match l.attr("Snap").unwrap_or("No") {
                        "Yes" => Snap::Yes,
                        "On" => Snap::On,
                        "Off" => Snap::Off,
                        _ => Snap::No,
                    },
                    master: match l.attr("Master").unwrap_or("None") {
                        "Grand" => Master::Grand,
                        "Group" => Master::Group,
                        _ => Master::None,
                    },
                    mib_fade: l
                        .attr_nonempty("MibFade")
                        .and_then(parse_f32)
                        .unwrap_or(0.0),
                    dmx_change_time_limit: l
                        .attr_nonempty("DMXChangeTimeLimit")
                        .and_then(parse_f32)
                        .unwrap_or(0.0),
                    channel_functions: l
                        .children_named("ChannelFunction")
                        .enumerate()
                        .map(|(i, f)| ChannelFunction::parse(f, i, legacy_default))
                        .collect(),
                })
                .collect(),
        }
    }
}

/// Relation between channels (e.g. a virtual dimmer multiplying RGB).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Relation {
    pub name: String,
    pub master: String,
    pub follower: String,
    /// `Multiply` or `Override`.
    pub relation_type: String,
}

/// A DMX mode.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DmxMode {
    pub name: String,
    pub description: String,
    /// Name of the top-level geometry this mode uses.
    pub geometry: String,
    pub channels: Vec<DmxChannel>,
    pub relations: Vec<Relation>,
}

impl DmxMode {
    pub(crate) fn parse(el: &Element) -> Self {
        Self {
            name: el.attr_string("Name"),
            description: el.attr_string("Description"),
            geometry: el.attr_string("Geometry"),
            channels: el
                .list("DMXChannels", "DMXChannel")
                .map(DmxChannel::parse)
                .collect(),
            relations: el
                .list("Relations", "Relation")
                .map(|r| Relation {
                    name: r.attr_string("Name"),
                    master: r.attr_string("Master"),
                    follower: r.attr_string("Follower"),
                    relation_type: r.attr_string("Type"),
                })
                .collect(),
        }
    }

    /// Highest offset used by non-template channels of DMX break 1. This
    /// does not include channels instantiated through geometry references;
    /// use [`crate::FixtureType::mode_footprint`] for the full footprint.
    pub fn direct_footprint(&self) -> usize {
        self.channels
            .iter()
            .filter(|c| c.dmx_break == Some(1))
            .flat_map(|c| c.offset.iter())
            .copied()
            .max()
            .unwrap_or(0) as usize
    }

    /// First channel whose (first) logical channel has `attribute`.
    pub fn channel_for_attribute(&self, attribute: &str) -> Option<&DmxChannel> {
        self.channels.iter().find(|c| {
            c.logical_channels.iter().any(|l| l.attribute == attribute)
                || c.functions().any(|f| f.attribute == attribute)
        })
    }

    /// Name of the geometry driven by `attribute` (e.g. `"Pan"` → `"Yoke"`).
    pub fn geometry_for_attribute(&self, attribute: &str) -> Option<&str> {
        self.channel_for_attribute(attribute)
            .map(|c| c.geometry.as_str())
    }

    /// Find a channel by its `<Geometry>_<Attribute>` name.
    pub fn channel_by_name(&self, name: &str) -> Option<&DmxChannel> {
        self.channels.iter().find(|c| c.name() == name)
    }
}
