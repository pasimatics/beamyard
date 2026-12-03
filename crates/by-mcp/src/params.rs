//! Tool input types (JSON schemas are generated with schemars).

use schemars::JsonSchema;
use serde::Deserialize;

/// `[x, y, z]` in meters (Z up, audience at −Y).
pub type Vec3In = [f32; 3];

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListLibrary {
    /// Optional category filter: truss, stage, rigging, video, atmosphere, props.
    pub category: Option<String>,
    /// Optional case-insensitive text filter on id, name and tags (e.g. "f34", "deck", "hoist").
    pub search: Option<String>,
    /// Maximum number of items to return (default 200).
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ItemId {
    /// Library item id, e.g. "truss/f34/2000".
    pub id: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detail {
    /// Hierarchical overview with counts, fixtures and patch.
    #[default]
    Summary,
    /// Every object with id, kind, position and rotation.
    Full,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetScene {
    /// "summary" (default) or "full".
    #[serde(default)]
    pub detail: Detail,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ObjectRef {
    /// Object id (UUID) or exact object name.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddItem {
    /// Library item id from list_library, e.g. "stage/deck/2000x1000/1000".
    pub item_id: String,
    /// Origin position [x, y, z] in meters. Floor items have their origin at floor level in the center of their footprint; truss runs along local +X from its origin.
    pub position: Vec3In,
    /// Rotation [x, y, z] in degrees, applied as roll (X), then pitch (Y), then yaw (Z). Default [0, 0, 0].
    pub rotation_deg: Option<Vec3In>,
    /// Display name (default: the item name).
    pub name: Option<String>,
    /// Parent group (id or name).
    pub parent: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// Base up, beam down (under a truss).
    #[default]
    Hanging,
    /// Base down, beam up (on the floor or on top of a truss).
    Standing,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddFixture {
    /// Fixture type id from list_fixture_types (or an unambiguous part of its name, e.g. "moving spot").
    pub fixture_type: String,
    /// DMX mode name (default: the first mode).
    pub mode: Option<String>,
    /// Position [x, y, z] in meters.
    pub position: Vec3In,
    /// Extra rotation [x, y, z] in degrees applied after the orientation.
    pub rotation_deg: Option<Vec3In>,
    /// "hanging" (default) or "standing".
    #[serde(default)]
    pub orientation: Orientation,
    /// DMX start address "universe.channel" with universes counted from 1, e.g. "1.001". Omit to leave unpatched.
    pub address: Option<String>,
    /// Fixture id (FID) as on a lighting console.
    pub fid: Option<u32>,
    pub name: Option<String>,
    /// Parent group (id or name).
    pub parent: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SideIn {
    /// Audience side (−Y).
    Front,
    /// Upstage (+Y).
    Back,
    /// −X side.
    Left,
    /// +X side.
    Right,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildStage {
    /// Stage width along X in meters.
    pub width: f32,
    /// Stage depth along Y in meters.
    pub depth: f32,
    /// Deck top height in meters; must match a deck height in the library (0.2, 0.4, 0.6, 0.8, 1.0, 1.2 in the built-in library).
    pub height: f32,
    /// Floor point below the stage center [x, y, z] (default [0, 0, 0]).
    pub center: Option<Vec3In>,
    /// Allowed deck footprints in meters, e.g. [[2, 1]]; default: all decks of that height (2×1 preferred).
    pub deck_sizes: Option<Vec<[f32; 2]>>,
    /// Sides that get stairs: "front", "back", "left", "right".
    #[serde(default)]
    pub stairs: Vec<SideIn>,
    /// Sides that get a railing on the deck edge.
    #[serde(default)]
    pub railings: Vec<SideIn>,
    /// Group name (default "Stage").
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildTrussSpan {
    /// Truss family code, e.g. "f34" (290 mm box), "f44", "f33", "f32" (default "f34"). See list_library(category="truss").
    pub family: Option<String>,
    /// Start point of the truss center line [x, y, z] in meters.
    pub start: Vec3In,
    /// End point of the truss center line [x, y, z] in meters.
    pub end: Vec3In,
    /// Group name, e.g. "Front truss".
    pub name: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HangModeIn {
    /// Flown from chain hoists (default).
    #[default]
    Hoists,
    /// Standing on ground-support towers at the corners.
    GroundSupport,
    /// Lying on the floor.
    Floor,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildTrussRectangle {
    /// Truss family code (default "f34").
    pub family: Option<String>,
    /// Size along X in meters, measured between corner centers.
    pub width: f32,
    /// Size along Y in meters, measured between corner centers.
    pub depth: f32,
    /// Height of the truss center line in meters (ignored for "floor").
    pub height: f32,
    /// Floor point below the rectangle center (default [0, 0, 0]).
    pub center: Option<Vec3In>,
    /// "hoists" (default), "ground_support" or "floor".
    #[serde(default)]
    pub mode: HangModeIn,
    /// Maximum hoist spacing in meters (default 6).
    pub max_hoist_spacing: Option<f32>,
    pub name: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AimIn {
    /// Beam straight down (default).
    #[default]
    Down,
    /// Beam straight up.
    Up,
    /// Beam horizontal towards the audience (−Y).
    Front,
    /// Beam horizontal upstage (+Y).
    Back,
    /// Beam at `aim_point`.
    Point,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HangFixtures {
    /// Truss to hang on: the group returned by build_truss_span (or one side group of a rectangle, e.g. "Truss rectangle front"), by id or name.
    pub truss: String,
    /// Fixture type id from list_fixture_types (or an unambiguous part of its name).
    pub fixture_type: String,
    /// DMX mode (default: first mode).
    pub mode: Option<String>,
    /// Number of fixtures, evenly spread (half spacing at the ends). Give either count or spacing.
    pub count: Option<u32>,
    /// Distance between fixtures in meters, centered on the truss.
    pub spacing: Option<f32>,
    /// "hanging" (under the truss, default) or "standing" (on top).
    #[serde(default)]
    pub orientation: Orientation,
    /// "down" (default), "up", "front", "back" or "point".
    #[serde(default)]
    pub aim: AimIn,
    /// Target point [x, y, z] when aim = "point".
    pub aim_point: Option<Vec3In>,
    /// Keep this distance in meters from the truss ends (default 0).
    pub end_margin: Option<f32>,
    /// First fixture id (FID); consecutive FIDs are assigned.
    pub start_fid: Option<u32>,
    /// If set, patch the new fixtures consecutively from this address ("1.001" = universe 1 channel 1).
    pub patch_start: Option<String>,
    /// Name prefix (fixtures are numbered from 1).
    pub name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AutoPatch {
    /// Fixtures to patch in order (ids or names). Groups are expanded to the fixtures inside them.
    pub fixtures: Vec<String>,
    /// First address "universe.channel", universes from 1, e.g. "1.001".
    pub start: String,
    /// Free channels between fixtures (default 0).
    pub gap: Option<u16>,
    /// Assign consecutive FIDs from this number (skipping FIDs in use).
    pub start_fid: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveObjects {
    /// Objects (ids or names). Children of groups move along.
    pub ids: Vec<String>,
    /// Offset [dx, dy, dz] in meters.
    pub delta: Option<Vec3In>,
    /// Alternatively: absolute target position of the first object's origin; the others keep their relative offsets.
    pub to: Option<Vec3In>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RotateObjects {
    /// Objects (ids or names). Children of groups rotate along.
    pub ids: Vec<String>,
    /// Rotation [x, y, z] in degrees (roll, pitch, yaw); yaw about Z is the usual one.
    pub rotation_deg: Vec3In,
    /// Pivot point [x, y, z] (default: center of the selected objects).
    pub pivot: Option<Vec3In>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteObjects {
    /// Objects (ids or names).
    pub ids: Vec<String>,
    /// Also delete everything inside groups (default true).
    pub with_children: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RenameObject {
    /// Object id or current name.
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GroupObjects {
    /// Objects to put into the new group (ids or names).
    pub ids: Vec<String>,
    /// Name of the new group.
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArrangeOp {
    /// Align origins on an axis (to min, center or max).
    Align,
    /// Space evenly between the outermost objects on an axis.
    Distribute,
    /// Snap X/Y to a grid.
    SnapToGrid,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AxisIn {
    X,
    Y,
    Z,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignToIn {
    Min,
    Center,
    Max,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ArrangeObjects {
    /// Objects (ids or names).
    pub ids: Vec<String>,
    /// "align", "distribute" or "snap_to_grid".
    pub op: ArrangeOp,
    /// Axis for align/distribute (default "x").
    pub axis: Option<AxisIn>,
    /// For align: "min", "center" (default) or "max".
    pub align_to: Option<AlignToIn>,
    /// Grid size in meters for snap_to_grid (default 0.5).
    pub grid: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveProject {
    /// File path (.byard). Default: the current project file.
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NewProject {
    /// Project name (default "Untitled").
    pub name: Option<String>,
    /// File to save to later (optional, project-file mode only).
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StageDescription {
    /// Free-text description of the stage and rig to build.
    pub description: String,
}
