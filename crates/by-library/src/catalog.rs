//! Library items and the catalog that holds them.

use std::collections::HashMap;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{
    atmosphere::HazerSpec,
    geometry::{Geometry, MeshOptions, MeshPart},
    mesh::MeshData,
    props::{BoxSpec, DeskSpec, LineArraySpec, MannequinSpec, ModelSpec, SpeakerSpec},
    rigging::{BridleSpec, ClampSpec, HoistSpec, PipeSpec},
    stage::{DeckSpec, RailingSpec, RiserSpec, StairsSpec},
    truss::{GroundSupportSpec, TrussSpec},
    video::{LedWallSpec, ScreenSpec},
};

/// A snapping point on an item, in the item's local space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Connector {
    /// Stable name within the item, e.g. `"start"`, `"end"`, `"top"`.
    pub name: String,
    /// Position in meters (item-local, Z-up).
    pub position: Vec3,
    /// Outward unit direction. Two connectors mate when their positions
    /// coincide and their directions are opposite.
    pub direction: Vec3,
}

impl Connector {
    /// Creates a connector; `direction` is normalized.
    pub fn new(name: impl Into<String>, position: Vec3, direction: Vec3) -> Self {
        Self {
            name: name.into(),
            position,
            direction: direction.normalize_or(Vec3::Z),
        }
    }
}

/// Top-level library category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Truss,
    Stage,
    Rigging,
    Video,
    Atmosphere,
    Props,
    Fixture,
}

impl Category {
    /// All categories in display order.
    pub const ALL: [Category; 7] = [
        Category::Truss,
        Category::Stage,
        Category::Rigging,
        Category::Video,
        Category::Atmosphere,
        Category::Props,
        Category::Fixture,
    ];

    /// Lower-case name, also used as directory name under `assets/library`.
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Truss => "truss",
            Category::Stage => "stage",
            Category::Rigging => "rigging",
            Category::Video => "video",
            Category::Atmosphere => "atmosphere",
            Category::Props => "props",
            Category::Fixture => "fixtures",
        }
    }
}

/// Rendering hint for a surface. The renderer maps these to real materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MaterialHint {
    /// Bright brushed aluminium (truss, deck frames).
    Aluminium,
    /// Black powder-coated steel/aluminium.
    BlackSteel,
    /// Bright galvanized / chrome steel (chains, shackles, hooks).
    Steel,
    /// Stage deck top (dark, matte, non-slip).
    StageDeck,
    /// Textile (skirts, drapes, molton).
    Fabric,
    /// Emissive LED surface; UVs span the whole wall.
    LedPanel,
    /// Projection screen surface (bright, diffuse); UVs span the image.
    ProjectionSurface,
    /// Small emissive display (console screens).
    Display,
    /// Black plastic / painted wood housings (speakers, desks, hazers).
    BlackPlastic,
    /// Neutral mannequin surface.
    Mannequin,
    /// Anything else.
    Generic,
}

/// The generator parameters of a library item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ItemParams {
    Truss(TrussSpec),
    GroundSupport(GroundSupportSpec),
    Deck(DeckSpec),
    Stairs(StairsSpec),
    Railing(RailingSpec),
    Riser(RiserSpec),
    Hoist(HoistSpec),
    Pipe(PipeSpec),
    Clamp(ClampSpec),
    Bridle(BridleSpec),
    LedWall(LedWallSpec),
    Screen(ScreenSpec),
    Hazer(HazerSpec),
    Mannequin(MannequinSpec),
    Desk(DeskSpec),
    Speaker(SpeakerSpec),
    LineArray(LineArraySpec),
    /// Generic box-shaped prop.
    Box(BoxSpec),
    /// Externally provided model (glTF, GDTF, ...) shown as a placeholder box.
    Model(ModelSpec),
}

impl ItemParams {
    /// Generates geometry. `primary` is the item's main material.
    pub fn build(&self, primary: MaterialHint, opts: &MeshOptions) -> Geometry {
        match self {
            ItemParams::Truss(s) => s.build(primary, opts),
            ItemParams::GroundSupport(s) => s.build(primary, opts),
            ItemParams::Deck(s) => s.build(primary, opts),
            ItemParams::Stairs(s) => s.build(primary, opts),
            ItemParams::Railing(s) => s.build(primary, opts),
            ItemParams::Riser(s) => s.build(primary, opts),
            ItemParams::Hoist(s) => s.build(primary, opts),
            ItemParams::Pipe(s) => s.build(primary, opts),
            ItemParams::Clamp(s) => s.build(primary, opts),
            ItemParams::Bridle(s) => s.build(primary, opts),
            ItemParams::LedWall(s) => s.build(primary, opts),
            ItemParams::Screen(s) => s.build(primary, opts),
            ItemParams::Hazer(s) => s.build(primary, opts),
            ItemParams::Mannequin(s) => s.build(primary, opts),
            ItemParams::Desk(s) => s.build(primary, opts),
            ItemParams::Speaker(s) => s.build(primary, opts),
            ItemParams::LineArray(s) => s.build(primary, opts),
            ItemParams::Box(s) => s.build(primary, opts),
            ItemParams::Model(s) => s.build(primary, opts),
        }
    }
}

/// One entry of the library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryItem {
    /// Stable id, e.g. `"truss/f34/2000"`. Referenced by
    /// `by_core::scene::ObjectKind::LibraryItem`.
    pub id: String,
    /// Display name.
    pub name: String,
    pub category: Category,
    /// Main material; generators may use additional fixed materials for
    /// sub-parts (see [`LibraryItem::parts`]).
    pub material: MaterialHint,
    pub params: ItemParams,
    #[serde(default)]
    pub weight_kg: Option<f32>,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl LibraryItem {
    /// Generates the full geometry (parts + connectors).
    pub fn geometry(&self, opts: &MeshOptions) -> Geometry {
        self.params.build(self.material, opts)
    }

    /// The whole item as one mesh (default detail). Use [`LibraryItem::parts`]
    /// to render sub-parts with their own materials.
    pub fn mesh(&self) -> MeshData {
        self.mesh_with(&MeshOptions::default())
    }

    /// The whole item as one mesh with explicit detail options.
    pub fn mesh_with(&self, opts: &MeshOptions) -> MeshData {
        self.geometry(opts).merged()
    }

    /// The item split by material (default detail).
    pub fn parts(&self) -> Vec<MeshPart> {
        self.geometry(&MeshOptions::default()).parts
    }

    /// Snapping connectors in item-local space.
    pub fn connectors(&self) -> Vec<Connector> {
        self.geometry(&MeshOptions::low()).connectors
    }
}

/// Errors when loading a catalog.
#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("catalog parse error: {0}")]
    Parse(#[from] ron::error::SpannedError),
    #[error("duplicate item id {0:?}")]
    DuplicateId(String),
}

#[derive(Serialize, Deserialize)]
struct CatalogFile {
    items: Vec<LibraryItem>,
}

/// A collection of library items with lookup by id.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    items: Vec<LibraryItem>,
    index: HashMap<String, usize>,
}

impl PartialEq for Catalog {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

/// Header of catalog files: lets newtype variants be written without
/// double parentheses, e.g. `Truss(profile: Square, ...)`.
const RON_HEADER: &str = "#![enable(unwrap_variant_newtypes)]\n";

impl Catalog {
    /// The built-in catalog (generic truss, staging, rigging, video, props).
    pub fn builtin() -> Catalog {
        Catalog::from_items(crate::builtin::items()).expect("builtin catalog has unique ids")
    }

    /// Builds a catalog, rejecting duplicate ids.
    pub fn from_items(items: Vec<LibraryItem>) -> Result<Catalog, CatalogError> {
        let mut c = Catalog::default();
        for item in items {
            c.insert(item)?;
        }
        Ok(c)
    }

    /// Parses a catalog from RON text (`(items: [ ... ])`).
    pub fn from_ron(text: &str) -> Result<Catalog, CatalogError> {
        let file: CatalogFile = ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::UNWRAP_VARIANT_NEWTYPES)
            .from_str(text)?;
        Catalog::from_items(file.items)
    }

    /// Serializes the catalog as pretty RON (the format of
    /// `assets/library/catalog.ron`).
    pub fn to_ron(&self) -> String {
        let cfg = ron::ser::PrettyConfig::new()
            .indentor("  ")
            .compact_arrays(true)
            .extensions(ron::extensions::Extensions::UNWRAP_VARIANT_NEWTYPES);
        let file = CatalogFile {
            items: self.items.clone(),
        };
        let body = ron::ser::to_string_pretty(&file, cfg).expect("catalog serializes");
        // `to_string_pretty` already emits the enable header for configured
        // extensions; make sure it is present exactly once.
        let mut out = if body.starts_with("#![enable") {
            body
        } else {
            format!("{RON_HEADER}{body}")
        };
        out.push('\n');
        out
    }

    /// Adds an item; fails if the id already exists.
    pub fn insert(&mut self, item: LibraryItem) -> Result<(), CatalogError> {
        if self.index.contains_key(&item.id) {
            return Err(CatalogError::DuplicateId(item.id));
        }
        self.index.insert(item.id.clone(), self.items.len());
        self.items.push(item);
        Ok(())
    }

    /// Adds all items of `other`; items with an existing id replace the
    /// existing entry (user catalogs override built-ins).
    pub fn extend(&mut self, other: Catalog) {
        for item in other.items {
            match self.index.get(&item.id) {
                Some(&i) => self.items[i] = item,
                None => {
                    self.index.insert(item.id.clone(), self.items.len());
                    self.items.push(item);
                }
            }
        }
    }

    /// All items in catalog order.
    pub fn items(&self) -> &[LibraryItem] {
        &self.items
    }

    /// Looks up an item by id.
    pub fn get(&self, id: &str) -> Option<&LibraryItem> {
        self.index.get(id).map(|&i| &self.items[i])
    }

    /// Items of one category.
    pub fn by_category(&self, category: Category) -> impl Iterator<Item = &LibraryItem> {
        self.items.iter().filter(move |i| i.category == category)
    }

    /// Number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// `true` if the catalog has no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}
