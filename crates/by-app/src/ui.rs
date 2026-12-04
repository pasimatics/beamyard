//! Editor UI (egui): menu bar, gizmo toolbar, library browser, scene tree
//! with context menu, properties, DMX monitor, tool windows.
//!
//! All scene edits go through [`by_core::History::execute`] on the
//! [`SceneResource`]; the renderer re-syncs its entities from the scene.
//!
//! Shortcuts (when no text field has focus): Ctrl+Z / Ctrl+Y undo/redo,
//! Ctrl+N/O/S new/open/save (Shift+Ctrl+S save as), Ctrl+D duplicate,
//! Delete, Ctrl+A select all, Ctrl+G / Shift+Ctrl+G group/ungroup, H hide
//! selection, Alt+H unhide all. The viewport handles W/E (move/rotate),
//! L (local/world), F (frame), V (walk mode) and Esc; in walk mode
//! WASD/arrows walk, Shift runs, the right mouse button looks around and
//! Esc returns to the orbit camera.

use crate::demo::next_free_address;
use crate::editing::{self, execute, tree_order};
use crate::project::{ProjectAction, ProjectActions, ProjectState, RecentFiles, StatusMessage};
use crate::tools::{Tool, ToolCtx, ToolsState, fixture_choices, tools_window};
use crate::user_fixtures::UserFixtures;
use crate::{DemoGenerator, EditorHistory, NetStatus};
use bevy::camera::Viewport;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, egui};
use by_core::{
    DmxAddress, ObjectId, ObjectKind, SceneCommand, SceneObject, Transform as CoreTransform,
    UniverseId,
};
use by_library::Category;
use by_render::camera::MainCamera;
use by_render::coords::{core_rotation_from_euler_deg, core_rotation_to_euler_deg};
use by_render::fixture::FixtureProfiles;
use by_render::gizmo::{GizmoMode, GizmoSpace, Placement, TransformGizmo};
use by_render::library::LibraryCatalog;
use by_render::walk::WalkCamera;
use by_render::{
    DmxSource, HiddenObjects, RenderSettings, SceneResource, Selection, ViewportInput,
};

/// Persistent UI state.
#[derive(Resource)]
pub struct UiState {
    pub monitor_universe: u16,
    pub library_filter: String,
    /// Transform being edited (object, value before the edit started).
    editing: Option<(ObjectId, CoreTransform)>,
    name_buf: Option<(ObjectId, String)>,
    patch_buf: Option<(ObjectId, u16, u16)>,
    /// Rename popup from the scene list context menu.
    rename: Option<(ObjectId, String)>,
    pub show_monitor: bool,
    pub tools: ToolsState,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            monitor_universe: 0,
            library_filter: String::new(),
            editing: None,
            name_buf: None,
            patch_buf: None,
            rename: None,
            show_monitor: true,
            tools: ToolsState::default(),
        }
    }
}

/// Editor resources the UI works on.
#[derive(SystemParam)]
pub struct EditorRes<'w> {
    pub scene: ResMut<'w, SceneResource>,
    pub history: ResMut<'w, EditorHistory>,
    pub selection: ResMut<'w, Selection>,
    pub hidden: ResMut<'w, HiddenObjects>,
    pub gizmo: ResMut<'w, TransformGizmo>,
    pub placement: ResMut<'w, Placement>,
    pub project: Res<'w, ProjectState>,
    pub actions: ResMut<'w, ProjectActions>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub recent: Res<'w, RecentFiles>,
    pub status: Res<'w, StatusMessage>,
    pub user: Res<'w, UserFixtures>,
}

/// View / input resources.
#[derive(SystemParam)]
pub struct ViewRes<'w, 's> {
    pub settings: ResMut<'w, RenderSettings>,
    pub demo: ResMut<'w, DemoGenerator>,
    pub input: ResMut<'w, ViewportInput>,
    pub net: Res<'w, NetStatus>,
    pub dmx: Res<'w, DmxSource>,
    pub window: Single<'w, 's, &'static Window, With<PrimaryWindow>>,
    pub camera: Single<'w, 's, &'static mut Camera, With<MainCamera>>,
    pub walk: ResMut<'w, WalkCamera>,
}

impl EditorRes<'_> {
    fn exec(&mut self, cmd: SceneCommand) -> bool {
        execute(&mut self.scene, &mut self.history, cmd)
    }

    fn undo(&mut self) {
        self.cancel_placement();
        let _ = self.history.0.undo(&mut self.scene.0);
    }

    fn redo(&mut self) {
        self.cancel_placement();
        let _ = self.history.0.redo(&mut self.scene.0);
    }

    /// Drops a pending placement preview (not in the history).
    fn cancel_placement(&mut self) {
        if let Some(id) = self.placement.object.take() {
            self.scene.0.objects.retain(|o| o.id != id);
            self.selection.remove(id);
        }
    }

    /// Adds `object` as a placement preview that follows the mouse.
    fn place(&mut self, object: SceneObject) {
        self.cancel_placement();
        self.selection.set(Some(object.id));
        self.placement.object = Some(object.id);
        self.scene.0.objects.push(object);
    }

    fn duplicate(&mut self) {
        self.cancel_placement();
        if let Some((cmd, roots)) = editing::duplicate(&self.scene.0, self.selection.ids())
            && self.exec(cmd)
        {
            self.selection.set_many(roots);
        }
    }

    fn delete(&mut self) {
        self.cancel_placement();
        if let Some(cmd) = editing::delete(&self.scene.0, self.selection.ids()) {
            self.exec(cmd);
            self.selection.clear();
        }
    }

    fn group(&mut self) {
        self.cancel_placement();
        if let Some((cmd, gid)) = editing::group(&self.scene.0, self.selection.ids(), "Group")
            && self.exec(cmd)
        {
            self.selection.set(Some(gid));
        }
    }

    fn ungroup(&mut self) {
        self.cancel_placement();
        if let Some((cmd, kids)) = editing::ungroup(&self.scene.0, self.selection.ids())
            && self.exec(cmd)
        {
            self.selection.set_many(kids);
        }
    }

    fn select_all(&mut self) {
        let ids: Vec<ObjectId> = self
            .scene
            .0
            .objects
            .iter()
            .filter(|o| !self.hidden.0.contains(&o.id))
            .map(|o| o.id)
            .collect();
        self.selection.set_many(ids);
    }

    fn hide_selection(&mut self) {
        self.cancel_placement();
        let ids = editing_ids(&self.scene.0, self.selection.ids());
        self.hidden.0.extend(ids);
        self.selection.clear();
    }

    fn action(&mut self, a: ProjectAction) {
        self.cancel_placement();
        self.actions.0.push(a);
    }
}

/// Selection plus descendants (what hide / show act on).
fn editing_ids(scene: &by_core::Scene, ids: &[ObjectId]) -> Vec<ObjectId> {
    by_render::selection::expand_descendants(scene, ids)
}

/// Draws all panels, then fits the 3D camera viewport into the free area.
pub fn ui_system(
    mut contexts: EguiContexts,
    mut state: ResMut<UiState>,
    mut ed: EditorRes,
    mut view: ViewRes,
    catalog: Res<LibraryCatalog>,
    profiles: Res<FixtureProfiles>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );

    shortcuts(&ctx, &mut ed);

    // --- Top: menu bar + toolbar ------------------------------------------
    let top = egui::Panel::top("top_bar")
        .show(&mut root, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                menus(ui, &mut ed, &mut state);
            });
            ui.horizontal(|ui| {
                toolbar(ui, &mut ed);
                ui.separator();
                walk_controls(ui, &mut view.walk);
                ui.separator();
                ui.checkbox(&mut view.demo.enabled, "Demo DMX");
                ui.checkbox(&mut view.settings.beams, "Beams");
                ui.add(egui::Slider::new(&mut view.settings.haze, 0.0..=1.0).text("Haze"));
                ui.checkbox(&mut view.settings.work_light, "Work light");
                ui.checkbox(&mut view.settings.grid, "Grid");
                ui.checkbox(&mut state.show_monitor, "DMX monitor");
            });
        })
        .response
        .rect
        .height();

    // --- Bottom: status line ----------------------------------------------
    let status = egui::Panel::bottom("status")
        .show(&mut root, |ui| {
            ui.horizontal(|ui| {
                ui.label(&view.net.0);
                ui.separator();
                if view.walk.active() {
                    ui.label(egui::RichText::new(walk_hud(&view.walk)).strong());
                    ui.separator();
                }
                let hint = if ed.placement.object.is_some() {
                    "Click to place · Esc / right click cancels".to_string()
                } else {
                    ed.status.0.clone()
                };
                ui.label(hint);
            });
        })
        .response
        .rect
        .height();

    // --- Left: library -----------------------------------------------------
    let left = egui::Panel::left("library")
        .resizable(true)
        .default_size(240.0)
        .show(&mut root, |ui| {
            library(ui, &mut state, &mut ed, &catalog, &profiles)
        })
        .response
        .rect
        .width();

    // --- Right: scene + properties -----------------------------------------
    let right = egui::Panel::right("scene")
        .resizable(true)
        .default_size(300.0)
        .show(&mut root, |ui| {
            ui.heading("Scene");
            egui::ScrollArea::vertical()
                .id_salt("scene_list")
                .max_height(ui.available_height() * 0.45)
                .show(ui, |ui| scene_list(ui, &mut state, &mut ed));
            ui.separator();
            ui.heading("Properties");
            let n = ed.selection.len();
            if n > 1 {
                ui.label(format!(
                    "{n} objects selected (properties of the last one; the gizmo moves all)."
                ));
            }
            match ed.selection.primary().and_then(|id| ed.scene.0.get(id).cloned()) {
                Some(obj) => properties(ui, &mut state, &mut ed, &profiles, &obj),
                None => {
                    ui.label("Nothing selected. Click an object in the viewport or the list (Shift/Ctrl adds); F frames it.");
                }
            }
        })
        .response
        .rect
        .width();

    // --- Bottom: DMX monitor -----------------------------------------------
    let bottom = if state.show_monitor {
        egui::Panel::bottom("dmx_monitor")
            .resizable(true)
            .default_size(230.0)
            .show(&mut root, |ui| dmx_monitor(ui, &mut state, &view.dmx))
            .response
            .rect
            .height()
    } else {
        0.0
    } + status;

    // --- Windows -------------------------------------------------------------
    rename_window(&ctx, &mut state, &mut ed);
    {
        let floor_z = ed.project.settings.floor_z;
        let EditorRes {
            scene,
            history,
            selection,
            user,
            ..
        } = &mut ed;
        let mut tc = ToolCtx {
            scene,
            history,
            selection,
            catalog: &catalog.0,
            profiles: &profiles,
            user,
            floor_z,
        };
        tools_window(&ctx, &mut state.tools, &mut tc);
    }

    // --- Viewport ------------------------------------------------------------
    let window = &*view.window;
    let sf = window.scale_factor();
    let pos = UVec2::new((left * sf) as u32, (top * sf) as u32);
    let full = UVec2::new(window.physical_width(), window.physical_height());
    let used = pos + UVec2::new((right * sf) as u32, (bottom * sf) as u32);
    let size = full.saturating_sub(used).max(UVec2::ONE);
    if pos.x + size.x <= full.x && pos.y + size.y <= full.y {
        let vp = Viewport {
            physical_position: pos,
            physical_size: size,
            ..default()
        };
        if view
            .camera
            .viewport
            .as_ref()
            .map(|v| (v.physical_position, v.physical_size))
            != Some((vp.physical_position, vp.physical_size))
        {
            view.camera.viewport = Some(vp);
        }
    }

    let viewport_rect = egui::Rect::from_min_size(
        egui::pos2(left, top),
        egui::vec2(size.x as f32 / sf, size.y as f32 / sf),
    );
    let pointer_in_viewport = ctx
        .pointer_latest_pos()
        .is_some_and(|p| viewport_rect.contains(p));
    // Keep a drag that started in the viewport going even across panels.
    let dragging = ctx.input(|i| i.pointer.any_down());
    // Floating windows / popups over the viewport take the pointer.
    let over_window = ctx
        .pointer_latest_pos()
        .and_then(|p| ctx.layer_id_at(p))
        .is_some_and(|l| l.order != egui::Order::Background);
    let continuing = dragging && !view.input.pointer_blocked;
    let blocked = ctx.egui_is_using_pointer()
        || (over_window && !continuing)
        || (!pointer_in_viewport && !continuing);
    view.input.pointer_blocked = blocked;
    view.input.keyboard_blocked = ctx.egui_wants_keyboard_input();
    Ok(())
}

fn shortcuts(ctx: &egui::Context, ed: &mut EditorRes) {
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    use egui::Key;
    let k = ctx.input(|i| {
        let cmd = i.modifiers.command;
        let shift = i.modifiers.shift;
        let alt = i.modifiers.alt;
        let p = |key| i.key_pressed(key);
        [
            cmd && !shift && p(Key::Z),
            cmd && (p(Key::Y) || (shift && p(Key::Z))),
            p(Key::Delete) || (!cmd && p(Key::Backspace) && i.modifiers.mac_cmd),
            cmd && p(Key::D),
            cmd && p(Key::A),
            !cmd && !alt && p(Key::H),
            alt && p(Key::H),
            cmd && !shift && p(Key::G),
            cmd && shift && p(Key::G),
            cmd && !shift && p(Key::S),
            cmd && shift && p(Key::S),
            cmd && p(Key::O),
            cmd && p(Key::N),
        ]
    });
    let [
        undo,
        redo,
        delete,
        dup,
        all,
        hide,
        unhide,
        group,
        ungroup,
        save,
        save_as,
        open,
        new,
    ] = k;
    if undo {
        ed.undo();
    }
    if redo {
        ed.redo();
    }
    if delete {
        ed.delete();
    }
    if dup {
        ed.duplicate();
    }
    if all {
        ed.select_all();
    }
    if hide {
        ed.hide_selection();
    }
    if unhide {
        ed.hidden.0.clear();
    }
    if group {
        ed.group();
    }
    if ungroup {
        ed.ungroup();
    }
    if save {
        ed.action(ProjectAction::Save);
    }
    if save_as {
        ed.action(ProjectAction::SaveAs);
    }
    if open {
        ed.action(ProjectAction::Open);
    }
    if new {
        ed.action(ProjectAction::New);
    }
}

fn menus(ui: &mut egui::Ui, ed: &mut EditorRes, state: &mut UiState) {
    ui.strong("Beamyard");
    ui.menu_button("File", |ui| {
        if ui
            .add(egui::Button::new("New").shortcut_text("Ctrl+N"))
            .clicked()
        {
            ed.action(ProjectAction::New);
        }
        if ui
            .add(egui::Button::new("Open…").shortcut_text("Ctrl+O"))
            .clicked()
        {
            ed.action(ProjectAction::Open);
        }
        #[cfg(not(target_arch = "wasm32"))]
        ui.menu_button("Open recent", |ui| {
            if ed.recent.0.is_empty() {
                ui.label("(none)");
            }
            for p in ed.recent.0.clone() {
                if ui.button(p.display().to_string()).clicked() {
                    ed.action(ProjectAction::OpenPath(p));
                }
            }
        });
        let save_label = if cfg!(target_arch = "wasm32") {
            "Save (download)"
        } else {
            "Save"
        };
        if ui
            .add(egui::Button::new(save_label).shortcut_text("Ctrl+S"))
            .clicked()
        {
            ed.action(ProjectAction::Save);
        }
        if ui
            .add(egui::Button::new("Save as…").shortcut_text("Shift+Ctrl+S"))
            .clicked()
        {
            ed.action(ProjectAction::SaveAs);
        }
        ui.separator();
        if ui.button("Import MVR…").clicked() {
            ed.action(ProjectAction::ImportMvr);
        }
        if ui.button("Import GDTF fixture type…").clicked() {
            ed.action(ProjectAction::ImportGdtf);
        }
        if crate::project::autosave_exists() && ui.button("Recover autosave").clicked() {
            ed.action(ProjectAction::RecoverAutosave);
        }
    });
    ui.menu_button("Edit", |ui| {
        if ui
            .add_enabled(
                ed.history.0.can_undo(),
                egui::Button::new("Undo").shortcut_text("Ctrl+Z"),
            )
            .clicked()
        {
            ed.undo();
        }
        if ui
            .add_enabled(
                ed.history.0.can_redo(),
                egui::Button::new("Redo").shortcut_text("Ctrl+Y"),
            )
            .clicked()
        {
            ed.redo();
        }
        ui.separator();
        let any = !ed.selection.is_empty();
        if ui
            .add_enabled(any, egui::Button::new("Duplicate").shortcut_text("Ctrl+D"))
            .clicked()
        {
            ed.duplicate();
        }
        if ui
            .add_enabled(any, egui::Button::new("Delete").shortcut_text("Del"))
            .clicked()
        {
            ed.delete();
        }
        if ui
            .add(egui::Button::new("Select all").shortcut_text("Ctrl+A"))
            .clicked()
        {
            ed.select_all();
        }
        if ui
            .add_enabled(any, egui::Button::new("Group").shortcut_text("Ctrl+G"))
            .clicked()
        {
            ed.group();
        }
        if ui
            .add_enabled(
                any,
                egui::Button::new("Ungroup").shortcut_text("Shift+Ctrl+G"),
            )
            .clicked()
        {
            ed.ungroup();
        }
        ui.separator();
        if ui
            .add_enabled(any, egui::Button::new("Hide selection").shortcut_text("H"))
            .clicked()
        {
            ed.hide_selection();
        }
        if ui
            .add_enabled(
                !ed.hidden.0.is_empty(),
                egui::Button::new("Unhide all").shortcut_text("Alt+H"),
            )
            .clicked()
        {
            ed.hidden.0.clear();
        }
    });
    ui.menu_button("Tools", |ui| {
        for t in Tool::ALL {
            if ui.button(t.title()).clicked() {
                state.tools.open = Some(t);
                state.tools.message.clear();
                if t == Tool::Validate {
                    state.tools.report = None;
                }
            }
        }
    });
    ui.separator();
    ui.label(egui::RichText::new(ed.project.title().replace(" — Beamyard", "")).weak());
}

fn toolbar(ui: &mut egui::Ui, ed: &mut EditorRes) {
    let g = &mut *ed.gizmo;
    ui.selectable_value(&mut g.mode, GizmoMode::Move, "Move (W)");
    ui.selectable_value(&mut g.mode, GizmoMode::Rotate, "Rotate (E)");
    egui::ComboBox::from_id_salt("gizmo_space")
        .selected_text(match g.space {
            GizmoSpace::World => "World",
            GizmoSpace::Local => "Local",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut g.space, GizmoSpace::World, "World");
            ui.selectable_value(&mut g.space, GizmoSpace::Local, "Local");
        })
        .response
        .on_hover_text("Gizmo axes (L toggles)");
    ui.checkbox(&mut g.snap, "Snap");
    egui::ComboBox::from_id_salt("grid_step")
        .width(64.0)
        .selected_text(format!("{} m", g.grid_step))
        .show_ui(ui, |ui| {
            for s in [0.1f32, 0.25, 0.5, 1.0] {
                ui.selectable_value(&mut g.grid_step, s, format!("{s} m"));
            }
        });
    egui::ComboBox::from_id_salt("angle_step")
        .width(52.0)
        .selected_text(format!("{}°", g.angle_step_deg))
        .show_ui(ui, |ui| {
            for s in [5.0f32, 15.0, 45.0, 90.0] {
                ui.selectable_value(&mut g.angle_step_deg, s, format!("{s}°"));
            }
        });
    ui.checkbox(&mut g.connector_snap, "Connectors")
        .on_hover_text("Snap truss and other library items onto each other's connectors");
}

/// Walk-mode toggle and its settings (next to the gizmo controls).
fn walk_controls(ui: &mut egui::Ui, walk: &mut WalkCamera) {
    ui.toggle_value(&mut walk.enabled, "Walk (V)")
        .on_hover_text(
            "First-person walk mode: WASD/arrows move, Shift runs, hold the right mouse button \
         to look, wheel changes the speed, Esc leaves",
        );
    if walk.enabled {
        ui.checkbox(&mut walk.fly, "Fly")
            .on_hover_text("Fly freely: Space/E up, C/Q down");
        ui.checkbox(&mut walk.pointer_lock, "Lock pointer")
            .on_hover_text("Hide and lock the pointer while looking around");
        ui.add(
            egui::Slider::new(&mut walk.fov_deg, 30.0..=110.0)
                .text("FOV")
                .suffix("°")
                .integer(),
        );
    }
}

/// One-line HUD of the walk camera for the status bar.
pub fn walk_hud(walk: &WalkCamera) -> String {
    let mode = match (walk.fly, walk.running) {
        (true, _) => "Fly",
        (false, true) => "Walk (running)",
        (false, false) => "Walk",
    };
    format!(
        "{mode} · {:.1} m/s (Shift {:.1}) · eye {:.2} m (ground {:.2} m) · WASD move · RMB look · wheel speed · Esc exit",
        walk.current_speed(),
        walk.run_speed,
        walk.eye.y,
        walk.feet,
    )
}

fn library(
    ui: &mut egui::Ui,
    state: &mut UiState,
    ed: &mut EditorRes,
    catalog: &LibraryCatalog,
    profiles: &FixtureProfiles,
) {
    ui.heading("Library");
    ui.add(egui::TextEdit::singleline(&mut state.library_filter).hint_text("Filter…"));
    ui.label(
        egui::RichText::new("Click an item, then click in the viewport to place it.")
            .small()
            .weak(),
    );
    let filter = state.library_filter.to_lowercase();
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::CollapsingHeader::new("Fixtures")
            .default_open(true)
            .show(ui, |ui| {
                for (id, name, modes) in fixture_choices(profiles, &ed.user) {
                    if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                        continue;
                    }
                    let mode = modes
                        .first()
                        .cloned()
                        .unwrap_or_else(|| crate::demo::default_mode(&id).into());
                    let mode = if id.starts_with("generic/") {
                        crate::demo::default_mode(&id).to_string()
                    } else {
                        mode
                    };
                    if ui.button(&name).on_hover_text(&id).clicked() {
                        let address = next_free_address(
                            &ed.scene.0,
                            0,
                            profiles.footprint(&id, &mode),
                            profiles,
                        );
                        ed.place(SceneObject {
                            id: ObjectId::new(),
                            name: name.clone(),
                            kind: ObjectKind::Fixture {
                                fixture_type: id.clone(),
                                mode,
                                address,
                                fid: None,
                            },
                            transform: CoreTransform::from_translation(glam::Vec3::new(
                                0.0, 0.0, 3.0,
                            )),
                            parent: None,
                        });
                    }
                }
            });
        for cat in Category::ALL {
            let items: Vec<_> = catalog
                .0
                .by_category(cat)
                .filter(|i| {
                    filter.is_empty()
                        || i.name.to_lowercase().contains(&filter)
                        || i.id.contains(&filter)
                })
                .collect();
            if items.is_empty() {
                continue;
            }
            egui::CollapsingHeader::new(format!("{:?} ({})", cat, items.len()))
                .default_open(!filter.is_empty())
                .show(ui, |ui| {
                    for item in items {
                        if ui.button(&item.name).on_hover_text(&item.id).clicked() {
                            ed.place(SceneObject {
                                id: ObjectId::new(),
                                name: item.name.clone(),
                                kind: ObjectKind::LibraryItem {
                                    item: item.id.clone(),
                                },
                                transform: CoreTransform::default(),
                                parent: None,
                            });
                        }
                    }
                });
        }
    });
}

fn scene_list(ui: &mut egui::Ui, state: &mut UiState, ed: &mut EditorRes) {
    let rows: Vec<(usize, ObjectId, String, bool)> = tree_order(&ed.scene.0)
        .into_iter()
        .map(|(depth, o)| {
            let label = match &o.kind {
                ObjectKind::Fixture {
                    address: Some(a), ..
                } => format!("💡 {}  ({a})", o.name),
                ObjectKind::Fixture { .. } => format!("💡 {}", o.name),
                ObjectKind::LibraryItem { .. } | ObjectKind::Mesh { .. } => o.name.clone(),
                ObjectKind::Group => format!("▸ {}", o.name),
            };
            (depth, o.id, label, o.kind == ObjectKind::Group)
        })
        .collect();
    for (depth, id, label, is_group) in rows {
        let hidden = ed.hidden.0.contains(&id);
        let text = if hidden {
            egui::RichText::new(format!("{label}  (hidden)")).weak()
        } else {
            egui::RichText::new(label)
        };
        let r = ui
            .horizontal(|ui| {
                ui.add_space(depth as f32 * 12.0);
                ui.selectable_label(ed.selection.contains(id), text)
            })
            .inner;
        if r.clicked() {
            let additive = ui.input(|i| i.modifiers.shift || i.modifiers.command);
            if additive {
                ed.selection.toggle(id);
            } else {
                ed.selection.set(Some(id));
            }
        }
        if r.secondary_clicked() && !ed.selection.contains(id) {
            ed.selection.set(Some(id));
        }
        r.context_menu(|ui| {
            if ui.button("Rename…").clicked() {
                let name = ed
                    .scene
                    .0
                    .get(id)
                    .map(|o| o.name.clone())
                    .unwrap_or_default();
                state.rename = Some((id, name));
            }
            if ui.button("Duplicate").clicked() {
                ed.duplicate();
            }
            if ui.button("Delete").clicked() {
                ed.delete();
            }
            ui.separator();
            if ui.button("Group selection").clicked() {
                ed.group();
            }
            if is_group && ui.button("Ungroup").clicked() {
                ed.ungroup();
            }
            ui.separator();
            if hidden {
                if ui.button("Show").clicked() {
                    for i in editing_ids(&ed.scene.0, &[id]) {
                        ed.hidden.0.remove(&i);
                    }
                }
            } else if ui.button("Hide").clicked() {
                ed.hide_selection();
            }
        });
    }
}

fn rename_window(ctx: &egui::Context, state: &mut UiState, ed: &mut EditorRes) {
    let Some((id, buf)) = &mut state.rename else {
        return;
    };
    let id = *id;
    let mut done = false;
    let mut cancel = false;
    egui::Window::new("Rename")
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            let r = ui.text_edit_singleline(buf);
            r.request_focus();
            ui.horizontal(|ui| {
                done = ui.button("OK").clicked()
                    || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel = ui.button("Cancel").clicked();
            });
        });
    if done {
        let name = buf.trim().to_string();
        if !name.is_empty() && ed.scene.0.get(id).is_some_and(|o| o.name != name) {
            ed.exec(SceneCommand::Rename { id, name });
        }
        state.rename = None;
        state.name_buf = None;
    } else if cancel {
        state.rename = None;
    }
}

fn properties(
    ui: &mut egui::Ui,
    state: &mut UiState,
    ed: &mut EditorRes,
    profiles: &FixtureProfiles,
    obj: &SceneObject,
) {
    // Name.
    let name = match &mut state.name_buf {
        Some((id, n)) if *id == obj.id => n,
        buf => {
            *buf = Some((obj.id, obj.name.clone()));
            &mut buf.as_mut().unwrap().1
        }
    };
    let r = ui.horizontal(|ui| {
        ui.label("Name");
        ui.text_edit_singleline(name)
    });
    if r.inner.lost_focus() && *name != obj.name {
        let name = name.clone();
        ed.exec(SceneCommand::Rename { id: obj.id, name });
    }
    if !r.inner.has_focus() && *name != obj.name && !r.inner.lost_focus() {
        // Changed by undo/redo etc.
        *name = obj.name.clone();
    }

    // Transform (core coordinates: Z up, meters, degrees). Values can be
    // dragged or typed (double click).
    let mut t = obj.transform;
    let mut euler = core_rotation_to_euler_deg(t.rotation);
    let mut changed = false;
    let mut released = false;
    egui::Grid::new("xform").num_columns(4).show(ui, |ui| {
        ui.label("Position (m)");
        for v in [
            &mut t.translation.x,
            &mut t.translation.y,
            &mut t.translation.z,
        ] {
            let r = ui.add(egui::DragValue::new(v).speed(0.01).fixed_decimals(2));
            changed |= r.changed();
            released |= r.drag_stopped() || r.lost_focus();
        }
        ui.end_row();
        ui.label("Rotation (°)");
        for v in [&mut euler.x, &mut euler.y, &mut euler.z] {
            let r = ui.add(egui::DragValue::new(v).speed(0.5).fixed_decimals(1));
            changed |= r.changed();
            released |= r.drag_stopped() || r.lost_focus();
        }
        ui.end_row();
        if t.scale != glam::Vec3::ONE {
            ui.label("Scale");
            for v in [&mut t.scale.x, &mut t.scale.y, &mut t.scale.z] {
                let r = ui.add(
                    egui::DragValue::new(v)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .range(0.01..=100.0),
                );
                changed |= r.changed();
                released |= r.drag_stopped() || r.lost_focus();
            }
            ui.end_row();
        }
    });
    if changed {
        t.rotation = core_rotation_from_euler_deg(euler);
        if state.editing.is_none_or(|(id, _)| id != obj.id) {
            state.editing = Some((obj.id, obj.transform));
        }
        // Live preview without an undo step.
        if let Some(o) = ed.scene.0.get_mut(obj.id) {
            o.transform = t;
        }
    }
    if released
        && let Some((id, original)) = state.editing.take()
        && let Some(o) = ed.scene.0.get_mut(id)
    {
        let final_t = o.transform;
        o.transform = original;
        if final_t != original {
            ed.exec(SceneCommand::SetTransform {
                id,
                transform: final_t,
            });
        }
    }
    if let ObjectKind::LibraryItem { item } = &obj.kind {
        ui.label(format!("Item: {item}"));
    }
    if let ObjectKind::Mesh { resource } = &obj.kind {
        ui.label(format!("Mesh: {resource}"));
    }

    // Fixture patch.
    if let ObjectKind::Fixture {
        fixture_type,
        mode,
        address,
        fid,
    } = &obj.kind
    {
        ui.separator();
        ui.label(format!("Type: {fixture_type}"));
        ui.label(format!("Mode: {mode}"));
        match profiles.peek(fixture_type, mode) {
            Some(p) if p.evaluator.is_some() => {
                ui.label(format!("{} — {} channels", p.name, p.footprint));
            }
            _ => {
                ui.label("GDTF not loaded (placeholder body)");
            }
        }
        let mut fid_v = fid.unwrap_or(0);
        ui.horizontal(|ui| {
            ui.label("FID");
            let r = ui.add(egui::DragValue::new(&mut fid_v).range(0..=99_999));
            if (r.lost_focus() || r.drag_stopped())
                && Some(fid_v) != *fid
                && !(fid_v == 0 && fid.is_none())
            {
                ed.exec(SceneCommand::SetPatch {
                    id: obj.id,
                    address: *address,
                    fid: (fid_v > 0).then_some(fid_v),
                });
            } else if r.changed() {
                // Applied on release.
            }
        });
        let (u, c) = address.map(|a| (a.universe.0, a.channel)).unwrap_or((0, 1));
        let buf = match &mut state.patch_buf {
            Some((id, ..)) if *id == obj.id => state.patch_buf.as_mut().unwrap(),
            b => {
                // User-facing universes are 1-based.
                *b = Some((obj.id, u + 1, c));
                b.as_mut().unwrap()
            }
        };
        ui.horizontal(|ui| {
            ui.label("Universe");
            ui.add(egui::DragValue::new(&mut buf.1).range(1..=UniverseId::MAX + 1));
            ui.label("Channel");
            ui.add(egui::DragValue::new(&mut buf.2).range(1..=512));
        });
        let (bu, bc) = (buf.1, buf.2);
        ui.horizontal(|ui| {
            ui.label(match address {
                Some(a) => format!("Patched: {a}"),
                None => "Unpatched".into(),
            });
            if ui.button("Patch").clicked()
                && let Ok(a) = DmxAddress::new(bu.saturating_sub(1), bc)
            {
                ed.exec(SceneCommand::SetPatch {
                    id: obj.id,
                    address: Some(a),
                    fid: *fid,
                });
            }
            if address.is_some() && ui.button("Unpatch").clicked() {
                ed.exec(SceneCommand::SetPatch {
                    id: obj.id,
                    address: None,
                    fid: *fid,
                });
                state.patch_buf = None;
            }
        });
    }
    ui.separator();
    ui.horizontal(|ui| {
        if ui.button("Duplicate").clicked() {
            ed.duplicate();
        }
        if ui.button("Delete").clicked() {
            ed.delete();
        }
    });
}

fn dmx_monitor(ui: &mut egui::Ui, state: &mut UiState, dmx: &DmxSource) {
    let mut universes = dmx.0.universes();
    if !universes.contains(&UniverseId(state.monitor_universe)) {
        universes.push(UniverseId(state.monitor_universe));
        universes.sort();
    }
    ui.horizontal(|ui| {
        ui.strong("DMX monitor");
        egui::ComboBox::from_id_salt("universe")
            .selected_text(format!("Universe {}", state.monitor_universe as u32 + 1))
            .show_ui(ui, |ui| {
                for u in &universes {
                    ui.selectable_value(
                        &mut state.monitor_universe,
                        u.0,
                        format!("Universe {}", u.0 as u32 + 1),
                    );
                }
            });
        let mut shown = state.monitor_universe as u32 + 1;
        if ui
            .add(egui::DragValue::new(&mut shown).range(1..=UniverseId::MAX as u32 + 1))
            .changed()
        {
            state.monitor_universe = (shown - 1) as u16;
        }
        if let Some(stats) = dmx.0.stats(UniverseId(state.monitor_universe)) {
            let sources: Vec<String> = stats
                .sources
                .iter()
                .map(|src| format!("{} (prio {})", src.id, src.priority))
                .collect();
            ui.label(format!(
                "{} packets · sources: {}",
                stats.packet_count,
                sources.join(", ")
            ));
        }
    });
    let data = dmx
        .0
        .snapshot(UniverseId(state.monitor_universe))
        .unwrap_or([0u8; 512]);
    egui::ScrollArea::vertical().show(ui, |ui| {
        const COLS: usize = 32;
        let w = (ui.available_width() / COLS as f32).floor().max(18.0);
        let h = 18.0;
        let rows = 512 / COLS;
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(w * COLS as f32, h * rows as f32),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);
        let font = egui::FontId::monospace(9.0);
        for (i, &v) in data.iter().enumerate() {
            let (r, c) = (i / COLS, i % COLS);
            let cell = egui::Rect::from_min_size(
                rect.min + egui::vec2(c as f32 * w, r as f32 * h),
                egui::vec2(w - 1.0, h - 1.0),
            );
            let level = v as f32 / 255.0;
            let fill = egui::Color32::from_rgb(
                (20.0 + 30.0 * level) as u8,
                (25.0 + 120.0 * level) as u8,
                (35.0 + 180.0 * level) as u8,
            );
            painter.rect_filled(cell, 1.0, fill);
            painter.text(
                cell.center(),
                egui::Align2::CENTER_CENTER,
                format!("{v}"),
                font.clone(),
                if level > 0.5 {
                    egui::Color32::BLACK
                } else {
                    egui::Color32::LIGHT_GRAY
                },
            );
        }
        if let Some(p) = resp.hover_pos() {
            let c = ((p.x - rect.min.x) / w) as usize;
            let r = ((p.y - rect.min.y) / h) as usize;
            let i = r * COLS + c;
            if i < 512 {
                resp.on_hover_text(format!("Channel {}: {}", i + 1, data[i]));
            }
        }
    });
}
