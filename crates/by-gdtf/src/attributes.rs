//! `<AttributeDefinitions>`: activation groups, feature groups, attributes.

use crate::values::ColorCie;
use crate::xml::Element;
use serde::{Deserialize, Serialize};

/// Physical unit of an attribute (GDTF `PhysicalUnit`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PhysicalUnit {
    #[default]
    None,
    Percent,
    Length,
    Mass,
    Time,
    Temperature,
    LuminousIntensity,
    Angle,
    Force,
    Frequency,
    Current,
    Voltage,
    Power,
    Energy,
    Area,
    Volume,
    Speed,
    Acceleration,
    AngularSpeed,
    AngularAccc,
    WaveLength,
    ColorComponent,
    /// Unknown unit name, kept verbatim.
    Other(String),
}

impl PhysicalUnit {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "" | "None" => Self::None,
            "Percent" => Self::Percent,
            "Length" => Self::Length,
            "Mass" => Self::Mass,
            "Time" => Self::Time,
            "Temperature" => Self::Temperature,
            "LuminousIntensity" => Self::LuminousIntensity,
            "Angle" => Self::Angle,
            "Force" => Self::Force,
            "Frequency" => Self::Frequency,
            "Current" => Self::Current,
            "Voltage" => Self::Voltage,
            "Power" => Self::Power,
            "Energy" => Self::Energy,
            "Area" => Self::Area,
            "Volume" => Self::Volume,
            "Speed" => Self::Speed,
            "Acceleration" => Self::Acceleration,
            "AngularSpeed" => Self::AngularSpeed,
            "AngularAccc" | "AngularAcceleration" => Self::AngularAccc,
            "WaveLength" => Self::WaveLength,
            "ColorComponent" => Self::ColorComponent,
            other => Self::Other(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ActivationGroup {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FeatureGroup {
    pub name: String,
    pub pretty: String,
    pub features: Vec<String>,
}

/// A fixture attribute such as `Pan`, `Dimmer`, `ColorAdd_R`, `Gobo1`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Attribute {
    pub name: String,
    pub pretty: String,
    pub activation_group: Option<String>,
    /// `"FeatureGroup.Feature"`.
    pub feature: Option<String>,
    pub main_attribute: Option<String>,
    pub physical_unit: PhysicalUnit,
    pub color: Option<ColorCie>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AttributeDefinitions {
    pub activation_groups: Vec<ActivationGroup>,
    pub feature_groups: Vec<FeatureGroup>,
    pub attributes: Vec<Attribute>,
}

impl AttributeDefinitions {
    pub(crate) fn parse(el: Option<&Element>) -> Self {
        let Some(el) = el else {
            return Self::default();
        };
        Self {
            activation_groups: el
                .list("ActivationGroups", "ActivationGroup")
                .map(|g| ActivationGroup {
                    name: g.attr_string("Name"),
                })
                .collect(),
            feature_groups: el
                .list("FeatureGroups", "FeatureGroup")
                .map(|g| FeatureGroup {
                    name: g.attr_string("Name"),
                    pretty: g.attr_string("Pretty"),
                    features: g
                        .children_named("Feature")
                        .map(|f| f.attr_string("Name"))
                        .collect(),
                })
                .collect(),
            attributes: el
                .list("Attributes", "Attribute")
                .map(|a| Attribute {
                    name: a.attr_string("Name"),
                    pretty: a.attr_string("Pretty"),
                    activation_group: a.attr_nonempty("ActivationGroup").map(String::from),
                    feature: a.attr_nonempty("Feature").map(String::from),
                    main_attribute: a.attr_nonempty("MainAttribute").map(String::from),
                    physical_unit: PhysicalUnit::parse(a.attr("PhysicalUnit").unwrap_or("")),
                    color: a.attr_nonempty("Color").and_then(ColorCie::parse),
                })
                .collect(),
        }
    }

    /// Look up an attribute definition by name.
    pub fn get(&self, name: &str) -> Option<&Attribute> {
        self.attributes.iter().find(|a| a.name == name)
    }
}
