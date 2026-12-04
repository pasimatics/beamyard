//! The MCP server: tools, resources and prompts.

use crate::backend::Backend;
use crate::fixtures::FixtureLibrary;
use crate::params::*;
use by_builder::{
    self as builder, BuildOutput, fixtures as bfix, layout, patch as bpatch, stage as bstage,
    truss as btruss,
};
use by_core::{ObjectId, ObjectKind, Scene, SceneCommand, SceneObject, Transform};
use by_library::{Catalog, Category};
use glam::Vec3;
use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, ListResourcesResult, PaginatedRequestParams, PromptMessage,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, Role, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, prompt, prompt_handler, prompt_router, tool,
    tool_handler, tool_router,
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Server instructions shown to the AI client.
pub const INSTRUCTIONS: &str = "Beamyard builds stages and lighting rigs in a 3D visualizer. \
Units: meters and degrees. Coordinates: Z is up, X runs stage left↔right, the audience is at −Y \
(front of stage), upstage is +Y. Typical workflow: list_library / list_fixture_types to see what \
exists, build_stage for decks, build_truss_span or build_truss_rectangle for truss, hang_fixtures \
to put lights on a truss (optionally patching them), auto_patch, then validate_rig and \
save_project. Every change is one undo step (undo/redo). Objects are referenced by id (UUID) or \
by exact name. DMX addresses are written \"universe.channel\" with universes counted from 1 \
(\"1.001\").";

/// The Beamyard MCP server. Cheap to clone (shared state).
#[derive(Clone)]
pub struct BeamyardServer {
    backend: Arc<Mutex<Backend>>,
    catalog: Arc<Catalog>,
    fixtures: Arc<FixtureLibrary>,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
}

type ToolResult = Result<CallToolResult, ErrorData>;

/// A tool-level failure (shown to the model).
fn fail(msg: impl std::fmt::Display) -> ToolResult {
    Ok(CallToolResult::error(vec![ContentBlock::text(format!(
        "Error: {msg}"
    ))]))
}

/// Text summary plus structured JSON.
fn done(summary: impl Into<String>, data: Value) -> ToolResult {
    let mut r = CallToolResult::structured(data);
    let json_text = r.content.pop();
    r.content = vec![ContentBlock::text(summary.into())];
    r.content.extend(json_text);
    Ok(r)
}

macro_rules! tri {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return fail(e),
        }
    };
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::from_array(a)
}

fn round3(v: f32) -> f32 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == -0.0 { 0.0 } else { r }
}

fn arr(v: Vec3) -> [f32; 3] {
    [round3(v.x), round3(v.y), round3(v.z)]
}

/// Resolves an object reference (UUID or exact, then case-insensitive name).
pub fn resolve(scene: &Scene, r: &str) -> Result<ObjectId, String> {
    let r = r.trim();
    if let Ok(u) = r.parse::<uuid::Uuid>() {
        let id = ObjectId(u);
        return scene
            .get(id)
            .map(|_| id)
            .ok_or_else(|| format!("no object with id {r}"));
    }
    let exact: Vec<&SceneObject> = scene.objects.iter().filter(|o| o.name == r).collect();
    let found = if exact.is_empty() {
        scene
            .objects
            .iter()
            .filter(|o| o.name.eq_ignore_ascii_case(r))
            .collect()
    } else {
        exact
    };
    match found.as_slice() {
        [o] => Ok(o.id),
        [] => Err(format!(
            "no object named {r:?}; use get_scene to list objects"
        )),
        many => Err(format!(
            "{} objects are named {r:?}; use an id: {}",
            many.len(),
            many.iter()
                .map(|o| o.id.0.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn resolve_all(scene: &Scene, refs: &[String]) -> Result<Vec<ObjectId>, String> {
    refs.iter().map(|r| resolve(scene, r)).collect()
}

/// JSON view of one object.
pub fn object_json(scene: &Scene, o: &SceneObject) -> Value {
    let mut v = json!({
        "id": o.id.0.to_string(),
        "name": o.name,
        "position": arr(o.transform.translation),
        "rotation_deg": arr(builder::rotation_to_deg(o.transform.rotation)),
        "parent": o.parent.map(|p| p.0.to_string()),
    });
    match &o.kind {
        ObjectKind::Fixture {
            fixture_type,
            mode,
            address,
            fid,
        } => {
            v["kind"] = "fixture".into();
            v["fixture_type"] = fixture_type.clone().into();
            v["mode"] = mode.clone().into();
            v["address"] = address.map(bpatch::format_address).into();
            v["fid"] = (*fid).into();
        }
        ObjectKind::LibraryItem { item } => {
            v["kind"] = "item".into();
            v["item"] = item.clone().into();
        }
        ObjectKind::Mesh { resource } => {
            v["kind"] = "mesh".into();
            v["resource"] = resource.clone().into();
        }
        ObjectKind::Group => {
            v["kind"] = "group".into();
            v["children"] = scene
                .objects
                .iter()
                .filter(|c| c.parent == Some(o.id))
                .count()
                .into();
        }
    }
    if o.transform.scale != Vec3::ONE {
        v["scale"] = json!(arr(o.transform.scale));
    }
    v
}

/// Human-readable hierarchical scene summary.
pub fn scene_summary(scene: &Scene) -> String {
    let fixtures = scene.fixtures().count();
    let patched = scene
        .fixtures()
        .filter(|f| {
            matches!(
                f.kind,
                ObjectKind::Fixture {
                    address: Some(_),
                    ..
                }
            )
        })
        .count();
    let items = scene
        .objects
        .iter()
        .filter(|o| matches!(o.kind, ObjectKind::LibraryItem { .. }))
        .count();
    let mut out = format!(
        "Scene: {} objects ({} library items, {} fixtures, {} patched)\n",
        scene.objects.len(),
        items,
        fixtures,
        patched
    );
    fn walk(scene: &Scene, parent: Option<ObjectId>, depth: usize, out: &mut String) {
        let indent = "  ".repeat(depth);
        let children: Vec<&SceneObject> = scene
            .objects
            .iter()
            .filter(|o| o.parent == parent)
            .collect();
        let mut item_counts: Vec<(String, usize)> = Vec::new();
        for o in &children {
            match &o.kind {
                ObjectKind::Group => {
                    let p = o.transform.translation;
                    out.push_str(&format!(
                        "{indent}- group \"{}\" id={} at [{}, {}, {}]\n",
                        o.name,
                        o.id.0,
                        round3(p.x),
                        round3(p.y),
                        round3(p.z)
                    ));
                    walk(scene, Some(o.id), depth + 1, out);
                }
                ObjectKind::Fixture {
                    fixture_type,
                    mode,
                    address,
                    fid,
                } => {
                    let p = o.transform.translation;
                    out.push_str(&format!(
                        "{indent}- fixture \"{}\" id={} {fixture_type} ({mode}){}{} at [{}, {}, {}]\n",
                        o.name,
                        o.id.0,
                        fid.map(|f| format!(" FID {f}")).unwrap_or_default(),
                        address.map(|a| format!(" @ {}", bpatch::format_address(a))).unwrap_or_else(|| " unpatched".into()),
                        round3(p.x),
                        round3(p.y),
                        round3(p.z)
                    ));
                }
                ObjectKind::Mesh { resource } => {
                    let p = o.transform.translation;
                    out.push_str(&format!(
                        "{indent}- mesh \"{}\" id={} {resource} at [{}, {}, {}]\n",
                        o.name,
                        o.id.0,
                        round3(p.x),
                        round3(p.y),
                        round3(p.z)
                    ));
                }
                ObjectKind::LibraryItem { item } => {
                    match item_counts.iter_mut().find(|c| &c.0 == item) {
                        Some(c) => c.1 += 1,
                        None => item_counts.push((item.clone(), 1)),
                    }
                }
            }
        }
        for (item, n) in item_counts {
            if n == 1 {
                let o = children
                    .iter()
                    .find(|o| matches!(&o.kind, ObjectKind::LibraryItem { item: i } if *i == item))
                    .expect("counted");
                let p = o.transform.translation;
                out.push_str(&format!(
                    "{indent}- item \"{}\" id={} {item} at [{}, {}, {}]\n",
                    o.name,
                    o.id.0,
                    round3(p.x),
                    round3(p.y),
                    round3(p.z)
                ));
            } else {
                out.push_str(&format!("{indent}- {n}× {item}\n"));
            }
        }
    }
    walk(scene, None, 0, &mut out);
    out
}

fn created_json(out: &BuildOutput) -> Value {
    json!({
        "group": out.group.map(|g| g.0.to_string()),
        "created": out.created.iter().map(|c| json!({"id": c.id.0.to_string(), "name": c.name, "what": c.what})).collect::<Vec<_>>(),
        "warnings": out.warnings,
    })
}

fn summary_with_warnings(out: &BuildOutput) -> String {
    let mut s = out.summary.clone();
    for w in &out.warnings {
        s.push_str(&format!("\nWarning: {w}"));
    }
    s
}

fn category_from(s: &str) -> Option<Category> {
    let s = s.trim().to_ascii_lowercase();
    Category::ALL
        .into_iter()
        .find(|c| c.as_str() == s || c.as_str().trim_end_matches('s') == s.trim_end_matches('s'))
}

impl BeamyardServer {
    pub fn new(backend: Backend, catalog: Catalog, fixtures: FixtureLibrary) -> Self {
        Self {
            backend: Arc::new(Mutex::new(backend)),
            catalog: Arc::new(catalog),
            fixtures: Arc::new(fixtures),
            tool_router: Self::tool_router(),
            prompt_router: Self::prompt_router(),
        }
    }

    /// Shared backend (for tests and the HTTP transport).
    pub fn backend(&self) -> Arc<Mutex<Backend>> {
        self.backend.clone()
    }

    /// Executes a builder result and reports it.
    async fn run_build(&self, out: BuildOutput) -> ToolResult {
        let mut be = self.backend.lock().await;
        tri!(be.execute(out.command.clone()).await);
        done(summary_with_warnings(&out), created_json(&out))
    }

    /// Canonical fixture type id + mode (validated against the library).
    fn fixture_type(&self, ty: &str, mode: Option<&str>) -> Result<(String, String), String> {
        let Some(t) = self.fixtures.find(ty) else {
            let known: Vec<&str> = self.fixtures.types.iter().map(|t| t.id.as_str()).collect();
            return Err(format!(
                "unknown fixture type {ty:?}; known types: {}",
                known.join(", ")
            ));
        };
        let Some(m) = t.mode(mode) else {
            let modes: Vec<&str> = t.modes.iter().map(|m| m.name.as_str()).collect();
            return Err(format!(
                "fixture type {} has no mode {:?}; modes: {}",
                t.id,
                mode.unwrap_or(""),
                modes.join(", ")
            ));
        };
        Ok((t.id.clone(), m.name.clone()))
    }

    /// Display name of a fixture type (GDTF long name, else the id).
    fn display_name(&self, ty: &str) -> String {
        self.fixtures
            .find(ty)
            .map(|t| t.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| ty.rsplit('/').next().unwrap_or(ty).to_string())
    }

    fn footprint_fn(&self) -> impl Fn(&str, &str) -> Option<u16> + '_ {
        move |t, m| self.fixtures.footprint(t, m)
    }

    fn library_json(&self) -> Value {
        json!({
            "truss_families": btruss::TrussFamily::list(&self.catalog),
            "items": self.catalog.items().iter().map(|i| json!({
                "id": i.id, "name": i.name, "category": i.category.as_str(), "weight_kg": i.weight_kg,
            })).collect::<Vec<_>>(),
            "fixture_types": self.fixtures.types,
        })
    }
}

#[tool_router]
impl BeamyardServer {
    #[tool(
        description = "List library items (truss segments and corners, ground support, stage decks, stairs, railings, hoists, pipes, LED walls, screens, hazers, props). Returns ids to use with add_item and the available truss family codes (e.g. f34 = 290 mm 4-chord box truss).",
        annotations(read_only_hint = true)
    )]
    async fn list_library(&self, Parameters(p): Parameters<ListLibrary>) -> ToolResult {
        let cat = match p.category.as_deref() {
            Some(c) => match category_from(c) {
                Some(c) => Some(c),
                None => {
                    return fail(format!(
                        "unknown category {c:?}; use truss, stage, rigging, video, atmosphere, props"
                    ));
                }
            },
            None => None,
        };
        let q = p.search.as_deref().map(str::to_ascii_lowercase);
        let limit = p.limit.unwrap_or(200);
        let items: Vec<_> = self
            .catalog
            .items()
            .iter()
            .filter(|i| cat.is_none_or(|c| i.category == c))
            .filter(|i| {
                q.as_ref().is_none_or(|q| {
                    i.id.to_ascii_lowercase().contains(q)
                        || i.name.to_ascii_lowercase().contains(q)
                        || i.tags.iter().any(|t| t.to_ascii_lowercase().contains(q))
                })
            })
            .collect();
        let total = items.len();
        let mut text = format!(
            "{total} item(s){}\n",
            if total > limit {
                format!(", showing {limit}")
            } else {
                String::new()
            }
        );
        let rows: Vec<Value> = items
            .iter()
            .take(limit)
            .map(|i| {
                text.push_str(&format!(
                    "{} — {}{}\n",
                    i.id,
                    i.name,
                    i.weight_kg.map(|w| format!(" ({w} kg)")).unwrap_or_default()
                ));
                json!({"id": i.id, "name": i.name, "category": i.category.as_str(), "weight_kg": i.weight_kg, "tags": i.tags})
            })
            .collect();
        let families = btruss::TrussFamily::list(&self.catalog);
        text.push_str(&format!("Truss families: {}", families.join(", ")));
        done(
            text,
            json!({"total": total, "items": rows, "truss_families": families}),
        )
    }

    #[tool(
        description = "Describe one library item: generator parameters (dimensions in meters), weight, bounding box size and snapping connectors (item-local coordinates).",
        annotations(read_only_hint = true)
    )]
    async fn describe_item(&self, Parameters(p): Parameters<ItemId>) -> ToolResult {
        let Some(item) = self.catalog.get(&p.id) else {
            return fail(format!("unknown library item {:?}; use list_library", p.id));
        };
        let (lo, hi) = item.mesh().bounds();
        let connectors: Vec<Value> = item
            .connectors()
            .iter()
            .map(|c| json!({"name": c.name, "position": arr(c.position), "direction": arr(c.direction)}))
            .collect();
        let data = json!({
            "id": item.id, "name": item.name, "category": item.category.as_str(),
            "weight_kg": item.weight_kg, "tags": item.tags,
            "params": serde_json::to_value(&item.params).unwrap_or(Value::Null),
            "bounds_min": arr(lo), "bounds_max": arr(hi), "size": arr(hi - lo),
            "connectors": connectors,
        });
        let s = hi - lo;
        done(
            format!(
                "{} — {}: size {} × {} × {} m{}",
                item.id,
                item.name,
                round3(s.x),
                round3(s.y),
                round3(s.z),
                item.weight_kg
                    .map(|w| format!(", {w} kg"))
                    .unwrap_or_default()
            ),
            data,
        )
    }

    #[tool(
        description = "List the GDTF fixture types available for add_fixture / hang_fixtures with their DMX modes and channel footprints.",
        annotations(read_only_hint = true)
    )]
    async fn list_fixture_types(&self) -> ToolResult {
        let mut text = format!("{} fixture type(s)\n", self.fixtures.types.len());
        for t in &self.fixtures.types {
            let modes: Vec<String> = t
                .modes
                .iter()
                .map(|m| format!("{} ({} ch)", m.name, m.footprint))
                .collect();
            text.push_str(&format!("{} — {}: {}\n", t.id, t.name, modes.join(", ")));
        }
        done(text, json!({"fixture_types": self.fixtures.types}))
    }

    #[tool(
        description = "Get the current scene. detail=\"summary\" (default) gives a compact hierarchy with group ids, fixtures and patch; \"full\" lists every object with position and rotation.",
        annotations(read_only_hint = true)
    )]
    async fn get_scene(&self, Parameters(p): Parameters<GetScene>) -> ToolResult {
        let scene = tri!(self.backend.lock().await.scene().await);
        let summary = scene_summary(&scene);
        match p.detail {
            Detail::Summary => done(summary, json!({"objects": scene.objects.len()})),
            Detail::Full => {
                let objs: Vec<Value> = scene
                    .objects
                    .iter()
                    .map(|o| object_json(&scene, o))
                    .collect();
                done(summary, json!({"objects": objs}))
            }
        }
    }

    #[tool(
        description = "Get one object (by id or name) with kind, position, rotation, patch and parent.",
        annotations(read_only_hint = true)
    )]
    async fn get_object(&self, Parameters(p): Parameters<ObjectRef>) -> ToolResult {
        let scene = tri!(self.backend.lock().await.scene().await);
        let id = tri!(resolve(&scene, &p.id));
        let o = scene.get(id).expect("resolved");
        let v = object_json(&scene, o);
        done(format!("{}", v), v)
    }

    #[tool(
        description = "Place one library item (deck, truss segment, hoist, LED wall, prop, ...) at a position with an optional rotation."
    )]
    async fn add_item(&self, Parameters(p): Parameters<AddItem>) -> ToolResult {
        let Some(item) = self.catalog.get(&p.item_id) else {
            return fail(format!(
                "unknown library item {:?}; use list_library",
                p.item_id
            ));
        };
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let parent = match &p.parent {
            Some(r) => Some(tri!(resolve(&scene, r))),
            None => None,
        };
        let object = SceneObject {
            id: ObjectId::new(),
            name: p.name.unwrap_or_else(|| item.name.clone()),
            kind: ObjectKind::LibraryItem {
                item: item.id.clone(),
            },
            transform: builder::transform(
                v3(p.position),
                builder::rotation_from_deg(v3(p.rotation_deg.unwrap_or_default())),
            ),
            parent,
        };
        let v = object_json(&scene, &object);
        let summary = format!("added \"{}\" ({}) id={}", object.name, item.id, object.id.0);
        tri!(be.execute(SceneCommand::Add { object }).await);
        done(summary, v)
    }

    #[tool(
        description = "Place one fixture. Hanging fixtures (default) point down; standing ones point up. Optionally patch it (address \"1.001\") and give it a FID."
    )]
    async fn add_fixture(&self, Parameters(p): Parameters<AddFixture>) -> ToolResult {
        let (ty, mode) = tri!(self.fixture_type(&p.fixture_type, p.mode.as_deref()));
        let address = match &p.address {
            Some(a) => Some(tri!(bpatch::parse_address(a))),
            None => None,
        };
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let parent = match &p.parent {
            Some(r) => Some(tri!(resolve(&scene, r))),
            None => None,
        };
        let pos = v3(p.position);
        let orient = match p.orientation {
            Orientation::Hanging => bfix::FixtureOrientation::Hanging,
            Orientation::Standing => bfix::FixtureOrientation::Standing,
        };
        let aim = match orient {
            bfix::FixtureOrientation::Hanging => bfix::Aim::Down,
            bfix::FixtureOrientation::Standing => bfix::Aim::Up,
        };
        let rot = builder::rotation_from_deg(v3(p.rotation_deg.unwrap_or_default()))
            * bfix::fixture_rotation(orient, aim, pos);
        let object = SceneObject {
            id: ObjectId::new(),
            name: p.name.unwrap_or_else(|| self.display_name(&ty)),
            kind: ObjectKind::Fixture {
                fixture_type: ty.clone(),
                mode,
                address,
                fid: p.fid,
            },
            transform: builder::transform(pos, rot),
            parent,
        };
        let v = object_json(&scene, &object);
        let summary = format!(
            "added fixture \"{}\" ({ty}) id={}",
            object.name, object.id.0
        );
        tri!(be.execute(SceneCommand::Add { object }).await);
        done(summary, v)
    }

    #[tool(
        description = "Build a stage platform of width × depth meters at a deck height by tiling stage decks from the library (2×1 m decks preferred), optionally with stairs and railings. The stage front faces the audience (−Y). Returns the stage group id."
    )]
    async fn build_stage(&self, Parameters(p): Parameters<BuildStage>) -> ToolResult {
        let side = |s: SideIn| match s {
            SideIn::Front => bstage::StairsSide::Front,
            SideIn::Back => bstage::StairsSide::Back,
            SideIn::Left => bstage::StairsSide::Left,
            SideIn::Right => bstage::StairsSide::Right,
        };
        let opts = bstage::StageOptions {
            width: p.width,
            depth: p.depth,
            height: p.height,
            center: v3(p.center.unwrap_or_default()),
            deck_sizes: p.deck_sizes.unwrap_or_default(),
            stairs: p.stairs.into_iter().map(side).collect(),
            railings: p.railings.into_iter().map(side).collect(),
            name: p.name,
        };
        let out = tri!(bstage::stage(&self.catalog, &opts));
        self.run_build(out).await
    }

    #[tool(
        description = "Build a straight truss run between two points (truss center line) from the family's segment lengths (fewest pieces, exact fit when possible; any uncovered leftover is reported). Segments are grouped; returns the group id to use with hang_fixtures."
    )]
    async fn build_truss_span(&self, Parameters(p): Parameters<BuildTrussSpan>) -> ToolResult {
        let family = p.family.unwrap_or_else(|| "f34".into());
        let (out, span) = tri!(btruss::truss_span(
            &self.catalog,
            &family,
            v3(p.start),
            v3(p.end),
            p.name.as_deref()
        ));
        let mut data_extra = json!({"segments_m": span.segments, "length_m": span.length, "leftover_m": span.leftover});
        let mut be = self.backend.lock().await;
        tri!(be.execute(out.command.clone()).await);
        let mut data = created_json(&out);
        data.as_object_mut()
            .expect("object")
            .append(data_extra.as_object_mut().expect("object"));
        done(summary_with_warnings(&out), data)
    }

    #[tool(
        description = "Build a closed truss rectangle (width along X, depth along Y, corner center to corner center) with corner blocks, flown from hoists (default), on ground-support towers, or on the floor. Each side is its own group named \"<name> front|right|back|left\" for hang_fixtures."
    )]
    async fn build_truss_rectangle(
        &self,
        Parameters(p): Parameters<BuildTrussRectangle>,
    ) -> ToolResult {
        let params = btruss::TrussRectangle {
            family: p.family.unwrap_or_else(|| "f34".into()),
            width: p.width,
            depth: p.depth,
            height: p.height,
            center: v3(p.center.unwrap_or_default()),
            mode: match p.mode {
                HangModeIn::Hoists => btruss::HangMode::Hoists,
                HangModeIn::GroundSupport => btruss::HangMode::GroundSupport,
                HangModeIn::Floor => btruss::HangMode::Floor,
            },
            max_hoist_spacing: p.max_hoist_spacing.unwrap_or(6.0),
            name: p.name,
        };
        let out = tri!(btruss::truss_rectangle(&self.catalog, &params));
        self.run_build(out).await
    }

    #[tool(
        description = "Hang (or stand) several fixtures evenly along a straight truss: under the bottom chord when hanging, on the top chord when standing. Give count or spacing. Optionally assign FIDs and patch them consecutively from patch_start in the same undo step."
    )]
    async fn hang_fixtures(&self, Parameters(p): Parameters<HangFixtures>) -> ToolResult {
        let (ty, mode) = tri!(self.fixture_type(&p.fixture_type, p.mode.as_deref()));
        let layout = match (p.count, p.spacing) {
            (Some(n), _) => bfix::HangLayout::Count(n),
            (None, Some(s)) => bfix::HangLayout::Spacing(s),
            (None, None) => return fail("give either count or spacing"),
        };
        let patch_start = match &p.patch_start {
            Some(a) => Some(tri!(bpatch::parse_address(a))),
            None => None,
        };
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let target = tri!(resolve(&scene, &p.truss));
        let mut hp = bfix::HangFixtures::new(target, ty, mode, layout);
        hp.orientation = match p.orientation {
            Orientation::Hanging => bfix::FixtureOrientation::Hanging,
            Orientation::Standing => bfix::FixtureOrientation::Standing,
        };
        hp.aim = match p.aim {
            AimIn::Down => bfix::Aim::Down,
            AimIn::Up => bfix::Aim::Up,
            AimIn::Front => bfix::Aim::Front,
            AimIn::Back => bfix::Aim::Back,
            AimIn::Point => match p.aim_point {
                Some(pt) => bfix::Aim::Point(v3(pt)),
                None => return fail("aim = \"point\" needs aim_point"),
            },
        };
        hp.name = p.name.or_else(|| Some(self.display_name(&hp.fixture_type)));
        hp.end_margin = p.end_margin.unwrap_or(0.0);
        hp.start_fid = p.start_fid;
        let out = tri!(bfix::hang_fixtures(&scene, &self.catalog, &hp));
        let mut summary = out.summary.clone();
        let mut commands = vec![out.command.clone()];
        let mut warnings = out.warnings.clone();
        if let Some(start) = patch_start {
            let mut preview = scene.clone();
            tri!(preview.apply(out.command.clone()));
            let ap = bpatch::AutoPatch {
                fixtures: out.created.iter().map(|c| c.id).collect(),
                start,
                gap: 0,
                start_fid: None,
            };
            let po = tri!(bpatch::auto_patch(&preview, &ap, self.footprint_fn()));
            summary.push_str(&format!("; {}", po.summary));
            warnings.extend(po.warnings);
            commands.push(po.command);
        }
        tri!(
            be.execute(SceneCommand::Batch {
                label: "hang fixtures".into(),
                commands
            })
            .await
        );
        let after = tri!(be.scene().await);
        let fixtures: Vec<Value> = out
            .created
            .iter()
            .filter_map(|c| after.get(c.id))
            .map(|o| object_json(&after, o))
            .collect();
        for w in &warnings {
            summary.push_str(&format!("\nWarning: {w}"));
        }
        done(summary, json!({"fixtures": fixtures, "warnings": warnings}))
    }

    #[tool(
        description = "Patch fixtures consecutively from a start address (\"1.001\" = universe 1, channel 1) using each mode's channel footprint. Skips addresses used by other fixtures and moves to the next universe when a fixture does not fit. Groups are expanded to their fixtures."
    )]
    async fn auto_patch(&self, Parameters(p): Parameters<AutoPatch>) -> ToolResult {
        let start = tri!(bpatch::parse_address(&p.start));
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let roots = tri!(resolve_all(&scene, &p.fixtures));
        let mut ids = Vec::new();
        for r in roots {
            for id in builder::with_descendants(&scene, r) {
                if matches!(
                    scene.get(id).map(|o| &o.kind),
                    Some(ObjectKind::Fixture { .. })
                ) && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
        }
        if ids.is_empty() {
            return fail("no fixtures in the selection");
        }
        let ap = bpatch::AutoPatch {
            fixtures: ids,
            start,
            gap: p.gap.unwrap_or(0),
            start_fid: p.start_fid,
        };
        let out = tri!(bpatch::auto_patch(&scene, &ap, self.footprint_fn()));
        tri!(be.execute(out.command.clone()).await);
        let patch: Vec<Value> = match &out.command {
            SceneCommand::Batch { commands, .. } => commands
                .iter()
                .filter_map(|c| match c {
                    SceneCommand::SetPatch { id, address, fid } => Some(json!({
                        "id": id.0.to_string(),
                        "name": scene.get(*id).map(|o| o.name.clone()),
                        "address": address.map(bpatch::format_address),
                        "fid": fid,
                    })),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        done(
            summary_with_warnings(&out),
            json!({"patch": patch, "warnings": out.warnings}),
        )
    }

    #[tool(
        description = "Move objects by a delta [dx, dy, dz] (or so the first object lands at `to`). Group contents move along."
    )]
    async fn move_objects(&self, Parameters(p): Parameters<MoveObjects>) -> ToolResult {
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let ids = tri!(resolve_all(&scene, &p.ids));
        let Some(first) = ids.first() else {
            return fail("no objects given");
        };
        let delta = match (p.delta, p.to) {
            (Some(d), _) => v3(d),
            (None, Some(t)) => v3(t) - scene.get(*first).expect("resolved").transform.translation,
            (None, None) => return fail("give delta or to"),
        };
        let out = tri!(layout::translate(&scene, &ids, delta));
        tri!(be.execute(out.command.clone()).await);
        done(
            out.summary,
            json!({"moved": ids.iter().map(|i| i.0.to_string()).collect::<Vec<_>>(), "delta": arr(delta)}),
        )
    }

    #[tool(
        description = "Rotate objects by [x, y, z] degrees (yaw = z) about a pivot (default: their center). Group contents rotate along."
    )]
    async fn rotate_objects(&self, Parameters(p): Parameters<RotateObjects>) -> ToolResult {
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let ids = tri!(resolve_all(&scene, &p.ids));
        let out = tri!(layout::rotate(
            &scene,
            &ids,
            builder::rotation_from_deg(v3(p.rotation_deg)),
            p.pivot.map(v3)
        ));
        tri!(be.execute(out.command.clone()).await);
        done(
            out.summary,
            json!({"rotated": ids.iter().map(|i| i.0.to_string()).collect::<Vec<_>>()}),
        )
    }

    #[tool(
        description = "Delete objects (by default including everything inside groups).",
        annotations(destructive_hint = true)
    )]
    async fn delete_objects(&self, Parameters(p): Parameters<DeleteObjects>) -> ToolResult {
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let roots = tri!(resolve_all(&scene, &p.ids));
        let ids = if p.with_children.unwrap_or(true) {
            tri!(layout::expand(&scene, &roots))
        } else {
            roots
        };
        let cmds: Vec<SceneCommand> = ids
            .iter()
            .rev()
            .map(|id| SceneCommand::Remove { id: *id })
            .collect();
        tri!(
            be.execute(SceneCommand::Batch {
                label: "delete objects".into(),
                commands: cmds
            })
            .await
        );
        done(
            format!("deleted {} object(s)", ids.len()),
            json!({"deleted": ids.iter().map(|i| i.0.to_string()).collect::<Vec<_>>()}),
        )
    }

    #[tool(description = "Rename an object.")]
    async fn rename_object(&self, Parameters(p): Parameters<RenameObject>) -> ToolResult {
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let id = tri!(resolve(&scene, &p.id));
        tri!(
            be.execute(SceneCommand::Rename {
                id,
                name: p.name.clone()
            })
            .await
        );
        done(
            format!("renamed to \"{}\"", p.name),
            json!({"id": id.0.to_string(), "name": p.name}),
        )
    }

    #[tool(
        description = "Create a new group at the center of the given objects and put them into it. Returns the group id."
    )]
    async fn group_objects(&self, Parameters(p): Parameters<GroupObjects>) -> ToolResult {
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let ids = tri!(resolve_all(&scene, &p.ids));
        let center = layout::centroid(&scene, &ids).unwrap_or(Vec3::ZERO);
        let gid = ObjectId::new();
        let mut cmds = vec![SceneCommand::Add {
            object: SceneObject {
                id: gid,
                name: p.name.clone(),
                kind: ObjectKind::Group,
                transform: Transform::from_translation(center),
                parent: None,
            },
        }];
        cmds.extend(ids.iter().map(|id| SceneCommand::SetParent {
            id: *id,
            parent: Some(gid),
        }));
        tri!(
            be.execute(SceneCommand::Batch {
                label: "group objects".into(),
                commands: cmds
            })
            .await
        );
        done(
            format!(
                "grouped {} object(s) into \"{}\" id={}",
                ids.len(),
                p.name,
                gid.0
            ),
            json!({"group": gid.0.to_string()}),
        )
    }

    #[tool(description = "Align, distribute or snap objects to a grid (origins).")]
    async fn arrange_objects(&self, Parameters(p): Parameters<ArrangeObjects>) -> ToolResult {
        let mut be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let ids = tri!(resolve_all(&scene, &p.ids));
        let axis = match p.axis.unwrap_or(AxisIn::X) {
            AxisIn::X => layout::Axis::X,
            AxisIn::Y => layout::Axis::Y,
            AxisIn::Z => layout::Axis::Z,
        };
        let out = match p.op {
            ArrangeOp::Align => {
                let to = match p.align_to.unwrap_or(AlignToIn::Center) {
                    AlignToIn::Min => layout::AlignTo::Min,
                    AlignToIn::Center => layout::AlignTo::Center,
                    AlignToIn::Max => layout::AlignTo::Max,
                };
                tri!(layout::align(&scene, &ids, axis, to))
            }
            ArrangeOp::Distribute => tri!(layout::distribute(&scene, &ids, axis)),
            ArrangeOp::SnapToGrid => {
                tri!(layout::place_on_grid(&scene, &ids, p.grid.unwrap_or(0.5)))
            }
        };
        tri!(be.execute(out.command.clone()).await);
        done(out.summary, json!({}))
    }

    #[tool(description = "Undo the last change.")]
    async fn undo(&self) -> ToolResult {
        let changed = tri!(self.backend.lock().await.undo().await);
        done(
            if changed { "undone" } else { "nothing to undo" },
            json!({"changed": changed}),
        )
    }

    #[tool(description = "Redo the last undone change.")]
    async fn redo(&self) -> ToolResult {
        let changed = tri!(self.backend.lock().await.redo().await);
        done(
            if changed { "redone" } else { "nothing to redo" },
            json!({"changed": changed}),
        )
    }

    #[tool(
        description = "Check the rig: patch overlaps, unpatched fixtures, duplicate FIDs, objects below the floor, unknown items, and the total weight hanging on each truss group (truss + fixtures + other items).",
        annotations(read_only_hint = true)
    )]
    async fn validate_rig(&self) -> ToolResult {
        let be = self.backend.lock().await;
        let scene = tri!(be.scene().await);
        let floor = be.settings().floor_z;
        let fx = self.fixtures.clone();
        let report = builder::validate(
            &scene,
            &self.catalog,
            move |t, m| fx.fixture_info(t, m),
            floor,
        );
        done(
            report.summary(),
            serde_json::to_value(&report).unwrap_or(Value::Null),
        )
    }

    #[tool(
        description = "Save the project (project-file mode: writes the .byard file; live mode: asks the app to save)."
    )]
    async fn save_project(&self, Parameters(p): Parameters<SaveProject>) -> ToolResult {
        let path = tri!(self.backend.lock().await.save(p.path).await);
        done(format!("saved to {path}"), json!({"path": path}))
    }

    #[tool(
        description = "Start a new, empty project (clears the scene and the undo history).",
        annotations(destructive_hint = true)
    )]
    async fn new_project(&self, Parameters(p): Parameters<NewProject>) -> ToolResult {
        let name = p.name.unwrap_or_else(|| "Untitled".into());
        tri!(
            self.backend
                .lock()
                .await
                .new_project(name.clone(), p.path.map(Into::into))
                .await
        );
        done(format!("new project \"{name}\""), json!({"name": name}))
    }
}

#[prompt_router]
impl BeamyardServer {
    /// Turn a free-text stage description into a sequence of Beamyard tool calls.
    #[prompt(name = "build_stage_from_description")]
    async fn build_stage_from_description(
        &self,
        Parameters(p): Parameters<StageDescription>,
    ) -> Vec<PromptMessage> {
        let text = format!(
            "Build this stage in Beamyard:\n\n{}\n\n\
Work step by step with the Beamyard tools:\n\
1. Call list_library (category \"stage\" and \"truss\") and list_fixture_types to see available decks, truss families and fixtures.\n\
2. build_stage for the platform (width along X, depth along Y, deck height; audience at −Y; center at the origin unless told otherwise).\n\
3. build_truss_span / build_truss_rectangle for truss. Heights are to the truss center line. A front truss usually runs along X slightly downstage of the stage front edge (y = −depth/2 − 1).\n\
4. hang_fixtures on the truss group returned by step 3 (count or spacing, hanging by default), with start_fid and patch_start if a patch was requested (\"1.001\" = universe 1 channel 1).\n\
5. validate_rig, fix problems, then get_scene to summarize and save_project.\n\
Use meters and degrees. Report created group ids, fixture FIDs and patch at the end.",
            p.description
        );
        vec![PromptMessage::new_text(Role::User, text)]
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for BeamyardServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::new(
            "beamyard",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult::with_all_items(vec![
            Resource::new("beamyard://library", "library")
                .with_description("Library catalog (truss, stage, rigging, video, props) and GDTF fixture types as JSON")
                .with_mime_type("application/json"),
            Resource::new("beamyard://scene", "scene")
                .with_description("The current scene: summary text and all objects as JSON")
                .with_mime_type("application/json"),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let uri = request.uri.as_str();
        let value = match uri {
            "beamyard://library" => self.library_json(),
            "beamyard://scene" => {
                let scene = self
                    .backend
                    .lock()
                    .await
                    .scene()
                    .await
                    .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
                json!({
                    "summary": scene_summary(&scene),
                    "objects": scene.objects.iter().map(|o| object_json(&scene, o)).collect::<Vec<_>>(),
                })
            }
            _ => {
                return Err(ErrorData::resource_not_found(
                    format!("unknown resource {uri}"),
                    None,
                ));
            }
        };
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        Ok(ReadResourceResult::new(vec![
            ResourceContents::text(text, uri).with_mime_type("application/json"),
        ])
        .into())
    }
}
