//! Builder tools (Tools menu): build stage, truss span, truss rectangle,
//! hang fixtures, auto-patch and rig validation.
//!
//! They call the same `by-builder` operations as the MCP tools
//! (`by-mcp`), with the same defaults, and execute the result as one undo
//! step.

use crate::EditorHistory;
use crate::demo::{GENERIC_FIXTURES, default_mode};
use crate::editing::execute;
use crate::user_fixtures::UserFixtures;
use bevy_egui::egui;
use by_builder::fixtures::{Aim, FixtureOrientation, HangFixtures, HangLayout};
use by_builder::patch::AutoPatch;
use by_builder::stage::{StageOptions, StairsSide};
use by_builder::truss::{HangMode, TrussFamily, TrussRectangle};
use by_builder::validate::{FixtureInfo, ValidationReport};
use by_builder::{BuildError, BuildOutput};
use by_core::{ObjectId, ObjectKind, Scene, SceneCommand};
use by_render::fixture::FixtureProfiles;
use by_render::integration::builtin_footprint;
use by_render::{SceneResource, Selection};
use glam::Vec3;

/// Which tool window is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Stage,
    TrussSpan,
    TrussRectangle,
    HangFixtures,
    AutoPatch,
    Validate,
}

impl Tool {
    pub const ALL: [Tool; 6] = [
        Tool::Stage,
        Tool::TrussSpan,
        Tool::TrussRectangle,
        Tool::HangFixtures,
        Tool::AutoPatch,
        Tool::Validate,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tool::Stage => "Build stage",
            Tool::TrussSpan => "Truss span",
            Tool::TrussRectangle => "Truss rectangle",
            Tool::HangFixtures => "Hang fixtures on selected truss",
            Tool::AutoPatch => "Auto-patch selection",
            Tool::Validate => "Validate rig",
        }
    }
}

/// Parameters of all tool dialogs (kept between openings).
#[derive(Debug, Clone)]
pub struct ToolsState {
    pub open: Option<Tool>,
    pub stage: StageOptions,
    stage_stairs: [bool; 4],
    stage_railings: [bool; 4],
    stage_name: String,
    span_family: String,
    span_start: Vec3,
    span_end: Vec3,
    span_name: String,
    rect: TrussRectangle,
    rect_name: String,
    hang_type: String,
    hang_mode: String,
    hang_use_count: bool,
    hang_count: u32,
    hang_spacing: f32,
    hang_standing: bool,
    hang_aim: usize,
    hang_margin: f32,
    hang_fid: Option<u32>,
    hang_patch: String,
    patch_start: String,
    patch_gap: u16,
    patch_fid: Option<u32>,
    /// Last validation result.
    pub report: Option<ValidationReport>,
    /// Result line of the last tool run.
    pub message: String,
}

impl Default for ToolsState {
    fn default() -> Self {
        Self {
            open: None,
            stage: StageOptions::default(),
            stage_stairs: [true, false, false, false],
            stage_railings: [false; 4],
            stage_name: "Stage".into(),
            span_family: "f34".into(),
            span_start: Vec3::new(-4.0, 0.0, 6.0),
            span_end: Vec3::new(4.0, 0.0, 6.0),
            span_name: "Truss".into(),
            rect: TrussRectangle::default(),
            rect_name: "Truss rectangle".into(),
            hang_type: GENERIC_FIXTURES[0].0.into(),
            hang_mode: GENERIC_FIXTURES[0].2.into(),
            hang_use_count: true,
            hang_count: 4,
            hang_spacing: 1.0,
            hang_standing: false,
            hang_aim: 0,
            hang_margin: 0.0,
            hang_fid: None,
            hang_patch: String::new(),
            patch_start: "1.001".into(),
            patch_gap: 0,
            patch_fid: None,
            report: None,
            message: String::new(),
        }
    }
}

const SIDES: [(StairsSide, &str); 4] = [
    (StairsSide::Front, "front"),
    (StairsSide::Left, "left"),
    (StairsSide::Right, "right"),
    (StairsSide::Back, "back"),
];

const AIMS: [(&str, Aim); 4] = [
    ("down", Aim::Down),
    ("up", Aim::Up),
    ("front (audience)", Aim::Front),
    ("back", Aim::Back),
];

/// Footprint function for `by-builder` (profiles, then built-in table).
pub fn footprint_fn(profiles: &FixtureProfiles) -> impl Fn(&str, &str) -> Option<u16> + '_ {
    |t, m| Some(profiles.footprint(t, m) as u16)
}

/// Validator info: footprint and weight from loaded profiles.
pub fn fixture_info(profiles: &FixtureProfiles, t: &str, m: &str) -> Option<FixtureInfo> {
    match profiles.peek(t, m) {
        Some(p) if p.gdtf.is_some() => Some(FixtureInfo {
            footprint: Some(p.footprint as u16),
            weight_kg: p.gdtf.as_ref().and_then(|g| g.physical_descriptions.weight),
        }),
        _ => builtin_footprint(t, m).map(|f| FixtureInfo {
            footprint: Some(f as u16),
            weight_kg: None,
        }),
    }
}

/// Fixture types offered by the tools / library: `(id, name, modes)`.
pub fn fixture_choices(
    profiles: &FixtureProfiles,
    user: &UserFixtures,
) -> Vec<(String, String, Vec<String>)> {
    let mut out = Vec::new();
    for (id, name, mode) in GENERIC_FIXTURES {
        let modes = profiles
            .peek(id, mode)
            .and_then(|p| p.gdtf.clone())
            .map(|g| g.dmx_modes.iter().map(|m| m.name.clone()).collect())
            .unwrap_or_else(|| vec![mode.to_string()]);
        out.push((id.to_string(), name.to_string(), modes));
    }
    for t in &user.types {
        out.push((
            t.id.clone(),
            t.name.clone(),
            t.modes.iter().map(|m| m.0.clone()).collect(),
        ));
    }
    out
}

/// Context of a tool run.
pub struct ToolCtx<'a> {
    pub scene: &'a mut SceneResource,
    pub history: &'a mut EditorHistory,
    pub selection: &'a mut Selection,
    pub catalog: &'a by_library::Catalog,
    pub profiles: &'a FixtureProfiles,
    pub user: &'a UserFixtures,
    pub floor_z: f32,
}

impl ToolCtx<'_> {
    /// Executes a build result and selects what it created.
    fn run(&mut self, out: Result<BuildOutput, BuildError>) -> String {
        match out {
            Ok(out) => {
                if execute(self.scene, self.history, out.command.clone()) {
                    match out.group {
                        Some(g) => self.selection.set(Some(g)),
                        None => self.selection.set_many(out.created.iter().map(|c| c.id)),
                    }
                    with_warnings(&out.summary, &out.warnings)
                } else {
                    "failed to apply".into()
                }
            }
            Err(e) => format!("Error: {e}"),
        }
    }
}

fn with_warnings(summary: &str, warnings: &[String]) -> String {
    let mut s = summary.to_string();
    for w in warnings {
        s.push_str(&format!("\nWarning: {w}"));
    }
    s
}

fn vec3_edit(ui: &mut egui::Ui, label: &str, v: &mut Vec3) {
    ui.label(label);
    ui.horizontal(|ui| {
        for c in [&mut v.x, &mut v.y, &mut v.z] {
            ui.add(egui::DragValue::new(c).speed(0.05).fixed_decimals(2));
        }
    });
    ui.end_row();
}

fn opt_u32(ui: &mut egui::Ui, label: &str, v: &mut Option<u32>) {
    ui.label(label);
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        ui.checkbox(&mut on, "");
        let mut n = v.unwrap_or(101);
        if on {
            ui.add(egui::DragValue::new(&mut n).range(1..=99_999));
        }
        *v = on.then_some(n);
    });
    ui.end_row();
}

/// Fixtures among `roots` and their descendants, in order.
pub fn fixtures_in(scene: &Scene, roots: &[ObjectId]) -> Vec<ObjectId> {
    let mut ids = Vec::new();
    for r in roots {
        for id in by_builder::with_descendants(scene, *r) {
            if matches!(
                scene.get(id).map(|o| &o.kind),
                Some(ObjectKind::Fixture { .. })
            ) && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
    }
    ids
}

/// Draws the open tool window.
pub fn tools_window(ctx: &egui::Context, st: &mut ToolsState, tc: &mut ToolCtx) {
    let Some(tool) = st.open else { return };
    let mut open = true;
    egui::Window::new(tool.title())
        .open(&mut open)
        .resizable(true)
        .default_width(340.0)
        .show(ctx, |ui| {
            match tool {
                Tool::Stage => stage_ui(ui, st, tc),
                Tool::TrussSpan => span_ui(ui, st, tc),
                Tool::TrussRectangle => rect_ui(ui, st, tc),
                Tool::HangFixtures => hang_ui(ui, st, tc),
                Tool::AutoPatch => patch_ui(ui, st, tc),
                Tool::Validate => validate_ui(ui, st, tc),
            }
            if !st.message.is_empty() && tool != Tool::Validate {
                ui.separator();
                ui.label(&st.message);
            }
        });
    if !open {
        st.open = None;
        st.message.clear();
    }
}

fn family_combo(ui: &mut egui::Ui, id: &str, family: &mut String, catalog: &by_library::Catalog) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(family.to_uppercase())
        .show_ui(ui, |ui| {
            for f in TrussFamily::list(catalog) {
                let label = f.to_uppercase();
                ui.selectable_value(family, f, label);
            }
        });
}

fn stage_ui(ui: &mut egui::Ui, st: &mut ToolsState, tc: &mut ToolCtx) {
    egui::Grid::new("stage").num_columns(2).show(ui, |ui| {
        ui.label("Width × depth (m)");
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut st.stage.width)
                    .speed(0.1)
                    .range(0.5..=100.0),
            );
            ui.add(
                egui::DragValue::new(&mut st.stage.depth)
                    .speed(0.1)
                    .range(0.5..=100.0),
            );
        });
        ui.end_row();
        ui.label("Deck height (m)");
        ui.add(
            egui::DragValue::new(&mut st.stage.height)
                .speed(0.05)
                .range(0.1..=3.0),
        );
        ui.end_row();
        vec3_edit(ui, "Center (floor)", &mut st.stage.center);
        ui.label("Stairs");
        ui.horizontal(|ui| {
            for (i, (_, n)) in SIDES.iter().enumerate() {
                ui.checkbox(&mut st.stage_stairs[i], *n);
            }
        });
        ui.end_row();
        ui.label("Railings");
        ui.horizontal(|ui| {
            for (i, (_, n)) in SIDES.iter().enumerate() {
                ui.checkbox(&mut st.stage_railings[i], *n);
            }
        });
        ui.end_row();
        ui.label("Name");
        ui.text_edit_singleline(&mut st.stage_name);
        ui.end_row();
    });
    if ui.button("Build stage").clicked() {
        let mut opts = st.stage.clone();
        opts.stairs = SIDES
            .iter()
            .zip(st.stage_stairs)
            .filter(|(_, on)| *on)
            .map(|((s, _), _)| *s)
            .collect();
        opts.railings = SIDES
            .iter()
            .zip(st.stage_railings)
            .filter(|(_, on)| *on)
            .map(|((s, _), _)| *s)
            .collect();
        opts.name = (!st.stage_name.trim().is_empty()).then(|| st.stage_name.clone());
        st.message = tc.run(by_builder::stage(tc.catalog, &opts));
    }
}

fn span_ui(ui: &mut egui::Ui, st: &mut ToolsState, tc: &mut ToolCtx) {
    egui::Grid::new("span").num_columns(2).show(ui, |ui| {
        ui.label("Family");
        family_combo(ui, "span_family", &mut st.span_family, tc.catalog);
        ui.end_row();
        vec3_edit(ui, "Start (m)", &mut st.span_start);
        vec3_edit(ui, "End (m)", &mut st.span_end);
        ui.label("Length");
        ui.label(format!("{:.2} m", (st.span_end - st.span_start).length()));
        ui.end_row();
        ui.label("Name");
        ui.text_edit_singleline(&mut st.span_name);
        ui.end_row();
    });
    if ui.button("Build truss span").clicked() {
        let name = (!st.span_name.trim().is_empty()).then_some(st.span_name.as_str());
        let r = by_builder::truss_span(
            tc.catalog,
            &st.span_family,
            st.span_start,
            st.span_end,
            name,
        )
        .map(|(out, _)| out);
        st.message = tc.run(r);
    }
}

fn rect_ui(ui: &mut egui::Ui, st: &mut ToolsState, tc: &mut ToolCtx) {
    let r = &mut st.rect;
    egui::Grid::new("rect").num_columns(2).show(ui, |ui| {
        ui.label("Family");
        family_combo(ui, "rect_family", &mut r.family, tc.catalog);
        ui.end_row();
        ui.label("Width × depth (m)");
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut r.width)
                    .speed(0.1)
                    .range(1.0..=100.0),
            );
            ui.add(
                egui::DragValue::new(&mut r.depth)
                    .speed(0.1)
                    .range(1.0..=100.0),
            );
        });
        ui.end_row();
        ui.label("Height (m)");
        ui.add(
            egui::DragValue::new(&mut r.height)
                .speed(0.1)
                .range(0.0..=30.0),
        );
        ui.end_row();
        vec3_edit(ui, "Center (floor)", &mut r.center);
        ui.label("Support");
        egui::ComboBox::from_id_salt("rect_mode")
            .selected_text(format!("{:?}", r.mode))
            .show_ui(ui, |ui| {
                for m in [HangMode::Hoists, HangMode::GroundSupport, HangMode::Floor] {
                    ui.selectable_value(&mut r.mode, m, format!("{m:?}"));
                }
            });
        ui.end_row();
        if r.mode == HangMode::Hoists {
            ui.label("Max hoist spacing (m)");
            ui.add(
                egui::DragValue::new(&mut r.max_hoist_spacing)
                    .speed(0.1)
                    .range(1.0..=20.0),
            );
            ui.end_row();
        }
        ui.label("Name");
        ui.text_edit_singleline(&mut st.rect_name);
        ui.end_row();
    });
    if ui.button("Build truss rectangle").clicked() {
        let mut p = st.rect.clone();
        p.name = (!st.rect_name.trim().is_empty()).then(|| st.rect_name.clone());
        st.message = tc.run(by_builder::truss_rectangle(tc.catalog, &p));
    }
}

fn hang_ui(ui: &mut egui::Ui, st: &mut ToolsState, tc: &mut ToolCtx) {
    let target = tc.selection.primary();
    let target_name = target
        .and_then(|id| tc.scene.0.get(id))
        .map(|o| o.name.clone());
    ui.label(match &target_name {
        Some(n) => format!("Target truss: {n}"),
        None => "Select a truss (segment or group) first.".into(),
    });
    let choices = fixture_choices(tc.profiles, tc.user);
    egui::Grid::new("hang").num_columns(2).show(ui, |ui| {
        ui.label("Fixture type");
        let current = choices
            .iter()
            .find(|c| c.0 == st.hang_type)
            .map(|c| c.1.clone())
            .unwrap_or_else(|| st.hang_type.clone());
        egui::ComboBox::from_id_salt("hang_type")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (id, name, modes) in &choices {
                    if ui.selectable_label(st.hang_type == *id, name).clicked() {
                        st.hang_type = id.clone();
                        st.hang_mode = modes
                            .first()
                            .cloned()
                            .unwrap_or_else(|| default_mode(id).into());
                    }
                }
            });
        ui.end_row();
        ui.label("Mode");
        let modes = choices
            .iter()
            .find(|c| c.0 == st.hang_type)
            .map(|c| c.2.clone())
            .unwrap_or_default();
        egui::ComboBox::from_id_salt("hang_mode")
            .selected_text(st.hang_mode.clone())
            .show_ui(ui, |ui| {
                for m in modes {
                    ui.selectable_value(&mut st.hang_mode, m.clone(), m);
                }
            });
        ui.end_row();
        ui.label("Layout");
        ui.horizontal(|ui| {
            ui.radio_value(&mut st.hang_use_count, true, "count");
            ui.radio_value(&mut st.hang_use_count, false, "spacing");
            if st.hang_use_count {
                ui.add(egui::DragValue::new(&mut st.hang_count).range(1..=200));
            } else {
                ui.add(
                    egui::DragValue::new(&mut st.hang_spacing)
                        .speed(0.05)
                        .range(0.1..=20.0)
                        .suffix(" m"),
                );
            }
        });
        ui.end_row();
        ui.label("Mounting");
        ui.horizontal(|ui| {
            ui.radio_value(&mut st.hang_standing, false, "hanging");
            ui.radio_value(&mut st.hang_standing, true, "standing");
        });
        ui.end_row();
        ui.label("Aim");
        egui::ComboBox::from_id_salt("hang_aim")
            .selected_text(AIMS[st.hang_aim].0)
            .show_ui(ui, |ui| {
                for (i, (n, _)) in AIMS.iter().enumerate() {
                    ui.selectable_value(&mut st.hang_aim, i, *n);
                }
            });
        ui.end_row();
        ui.label("End margin (m)");
        ui.add(
            egui::DragValue::new(&mut st.hang_margin)
                .speed(0.05)
                .range(0.0..=10.0),
        );
        ui.end_row();
        opt_u32(ui, "Start FID", &mut st.hang_fid);
        ui.label("Patch from");
        ui.add(
            egui::TextEdit::singleline(&mut st.hang_patch)
                .hint_text("e.g. 1.001 (empty = unpatched)"),
        );
        ui.end_row();
    });
    let Some(target) = target else { return };
    if ui.button("Hang fixtures").clicked() {
        st.message = hang(st, tc, target);
    }
}

/// Same steps as the MCP `hang_fixtures` tool: hang, then optionally
/// auto-patch the new fixtures, all in one undo step.
fn hang(st: &ToolsState, tc: &mut ToolCtx, target: ObjectId) -> String {
    let layout = if st.hang_use_count {
        HangLayout::Count(st.hang_count)
    } else {
        HangLayout::Spacing(st.hang_spacing)
    };
    let patch_start = if st.hang_patch.trim().is_empty() {
        None
    } else {
        match by_builder::parse_address(&st.hang_patch) {
            Ok(a) => Some(a),
            Err(e) => return format!("Error: {e}"),
        }
    };
    let mut hp = HangFixtures::new(target, st.hang_type.clone(), st.hang_mode.clone(), layout);
    hp.orientation = if st.hang_standing {
        FixtureOrientation::Standing
    } else {
        FixtureOrientation::Hanging
    };
    hp.aim = AIMS[st.hang_aim].1;
    hp.name = fixture_choices(tc.profiles, tc.user)
        .into_iter()
        .find(|c| c.0 == st.hang_type)
        .map(|c| c.1);
    hp.end_margin = st.hang_margin;
    hp.start_fid = st.hang_fid;
    let out = match by_builder::hang_fixtures(&tc.scene.0, tc.catalog, &hp) {
        Ok(o) => o,
        Err(e) => return format!("Error: {e}"),
    };
    let mut summary = out.summary.clone();
    let mut warnings = out.warnings.clone();
    let mut commands = vec![out.command.clone()];
    if let Some(start) = patch_start {
        let mut preview = tc.scene.0.clone();
        if let Err(e) = preview.apply(out.command.clone()) {
            return format!("Error: {e}");
        }
        let ap = AutoPatch {
            fixtures: out.created.iter().map(|c| c.id).collect(),
            start,
            gap: 0,
            start_fid: None,
        };
        match by_builder::auto_patch(&preview, &ap, footprint_fn(tc.profiles)) {
            Ok(po) => {
                summary.push_str(&format!("; {}", po.summary));
                warnings.extend(po.warnings);
                commands.push(po.command);
            }
            Err(e) => return format!("Error: {e}"),
        }
    }
    if execute(
        tc.scene,
        tc.history,
        SceneCommand::Batch {
            label: "hang fixtures".into(),
            commands,
        },
    ) {
        tc.selection.set_many(out.created.iter().map(|c| c.id));
        with_warnings(&summary, &warnings)
    } else {
        "failed to apply".into()
    }
}

fn patch_ui(ui: &mut egui::Ui, st: &mut ToolsState, tc: &mut ToolCtx) {
    let fixtures = fixtures_in(&tc.scene.0, tc.selection.ids());
    ui.label(format!(
        "{} fixture(s) in the selection (groups are expanded).",
        fixtures.len()
    ));
    egui::Grid::new("patch").num_columns(2).show(ui, |ui| {
        ui.label("Start address");
        ui.add(egui::TextEdit::singleline(&mut st.patch_start).hint_text("1.001"));
        ui.end_row();
        ui.label("Gap (channels)");
        ui.add(egui::DragValue::new(&mut st.patch_gap).range(0..=511));
        ui.end_row();
        opt_u32(ui, "Start FID", &mut st.patch_fid);
    });
    if ui
        .add_enabled(!fixtures.is_empty(), egui::Button::new("Auto-patch"))
        .clicked()
    {
        st.message = match by_builder::parse_address(&st.patch_start) {
            Ok(start) => {
                let ap = AutoPatch {
                    fixtures,
                    start,
                    gap: st.patch_gap,
                    start_fid: st.patch_fid,
                };
                let r = by_builder::auto_patch(&tc.scene.0, &ap, footprint_fn(tc.profiles));
                match r {
                    Ok(out) => {
                        if execute(tc.scene, tc.history, out.command.clone()) {
                            with_warnings(&out.summary, &out.warnings)
                        } else {
                            "failed to apply".into()
                        }
                    }
                    Err(e) => format!("Error: {e}"),
                }
            }
            Err(e) => format!("Error: {e}"),
        };
    }
}

fn validate_ui(ui: &mut egui::Ui, st: &mut ToolsState, tc: &mut ToolCtx) {
    if ui.button("Run validation").clicked() || st.report.is_none() {
        let profiles = tc.profiles;
        st.report = Some(by_builder::validate(
            &tc.scene.0,
            tc.catalog,
            |t, m| fixture_info(profiles, t, m),
            tc.floor_z,
        ));
    }
    let Some(report) = &st.report else { return };
    ui.label(format!(
        "{} fixtures ({} patched), {} issue(s)",
        report.fixtures,
        report.patched,
        report.issues.len()
    ));
    ui.separator();
    egui::ScrollArea::vertical()
        .max_height(360.0)
        .show(ui, |ui| {
            if report.issues.is_empty() {
                ui.label("No issues found.");
            }
            for issue in &report.issues {
                let color = match issue.severity {
                    by_builder::Severity::Error => egui::Color32::from_rgb(255, 110, 100),
                    by_builder::Severity::Warning => egui::Color32::from_rgb(255, 200, 80),
                    by_builder::Severity::Info => egui::Color32::LIGHT_GRAY,
                };
                let text = egui::RichText::new(format!("[{:?}] {}", issue.severity, issue.message))
                    .color(color);
                let r = ui
                    .add(egui::Label::new(text).sense(egui::Sense::click()))
                    .on_hover_text("Click to select the objects");
                if r.clicked() && !issue.objects.is_empty() {
                    tc.selection.set_many(issue.objects.iter().copied());
                }
            }
            if !report.loads.is_empty() {
                ui.separator();
                ui.strong("Loads");
                for l in &report.loads {
                    let r = ui.add(
                        egui::Label::new(format!(
                            "{}: {:.0} kg (truss {:.0}, fixtures {:.0}, other {:.0}){}",
                            l.name,
                            l.total_kg,
                            l.truss_kg,
                            l.fixtures_kg,
                            l.other_kg,
                            if l.unknown_weight > 0 {
                                format!(", {} without weight", l.unknown_weight)
                            } else {
                                String::new()
                            }
                        ))
                        .sense(egui::Sense::click()),
                    );
                    if r.clicked() {
                        tc.selection.set(Some(l.id));
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixtures_in_expands_groups() {
        let mut s = Scene::default();
        let g = s.add("g", ObjectKind::Group, by_core::Transform::default());
        let f = s.add(
            "f",
            ObjectKind::Fixture {
                fixture_type: "generic/generic-led-par".into(),
                mode: "5ch".into(),
                address: None,
                fid: None,
            },
            by_core::Transform::default(),
        );
        s.get_mut(f).unwrap().parent = Some(g);
        assert_eq!(fixtures_in(&s, &[g, f]), vec![f]);
        assert_eq!(Tool::ALL.len(), 6);
        assert!(
            fixture_info(
                &FixtureProfiles::default(),
                "generic/generic-led-par",
                "5ch"
            )
            .is_some()
        );
    }
}
