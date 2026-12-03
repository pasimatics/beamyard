//! Editor UI (egui): library browser, scene list + properties, DMX monitor.
//!
//! All scene edits go through [`by_core::History::execute`] on the
//! [`SceneResource`]; the renderer re-syncs its entities from the scene.

use crate::demo::{GENERIC_FIXTURES, next_free_address};
use crate::{DemoGenerator, EditorHistory, NetStatus};
use bevy::camera::Viewport;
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
use by_render::library::LibraryCatalog;
use by_render::{DmxSource, RenderSettings, SceneResource, Selection, ViewportInput};

/// Persistent UI state.
#[derive(Resource)]
pub struct UiState {
    pub monitor_universe: u16,
    pub library_filter: String,
    /// Transform being edited (object, value before the edit started).
    editing: Option<(ObjectId, CoreTransform)>,
    name_buf: Option<(ObjectId, String)>,
    patch_buf: Option<(ObjectId, u16, u16)>,
    pub show_monitor: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            monitor_universe: 0,
            library_filter: String::new(),
            editing: None,
            name_buf: None,
            patch_buf: None,
            show_monitor: true,
        }
    }
}

fn execute(scene: &mut SceneResource, history: &mut EditorHistory, cmd: SceneCommand) {
    if let Err(e) = history.0.execute(&mut scene.0, cmd) {
        warn!("scene command failed: {e}");
    }
}

/// Draws all panels, then fits the 3D camera viewport into the free area.
#[allow(clippy::too_many_arguments)]
pub fn ui_system(
    mut contexts: EguiContexts,
    mut state: ResMut<UiState>,
    mut scene: ResMut<SceneResource>,
    mut history: ResMut<EditorHistory>,
    mut selection: ResMut<Selection>,
    mut settings: ResMut<RenderSettings>,
    mut demo: ResMut<DemoGenerator>,
    mut input: ResMut<ViewportInput>,
    net: Res<NetStatus>,
    catalog: Res<LibraryCatalog>,
    profiles: Res<FixtureProfiles>,
    dmx: Res<DmxSource>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<&mut Camera, With<MainCamera>>,
) -> Result {
    let ctx = contexts.ctx_mut()?.clone();
    let mut root = egui::Ui::new(
        ctx.clone(),
        "root".into(),
        egui::UiBuilder::new()
            .layer_id(egui::LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );

    // Keyboard shortcuts (only when no text field has focus).
    if !ctx.egui_wants_keyboard_input() {
        let (undo, redo, delete) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            (
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                cmd && (i.key_pressed(egui::Key::Y)
                    || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                i.key_pressed(egui::Key::Delete),
            )
        });
        if undo {
            let _ = history.0.undo(&mut scene.0);
        }
        if redo {
            let _ = history.0.redo(&mut scene.0);
        }
        if delete && let Some(id) = selection.0 {
            execute(&mut scene, &mut history, SceneCommand::Remove { id });
        }
    }

    // --- Top bar ---------------------------------------------------------
    let top = egui::Panel::top("top_bar")
        .show(&mut root, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Beamyard");
                ui.separator();
                if ui
                    .add_enabled(history.0.can_undo(), egui::Button::new("Undo"))
                    .clicked()
                {
                    let _ = history.0.undo(&mut scene.0);
                }
                if ui
                    .add_enabled(history.0.can_redo(), egui::Button::new("Redo"))
                    .clicked()
                {
                    let _ = history.0.redo(&mut scene.0);
                }
                ui.separator();
                ui.checkbox(&mut demo.enabled, "Demo DMX");
                ui.checkbox(&mut settings.beams, "Beams");
                ui.add(egui::Slider::new(&mut settings.haze, 0.0..=1.0).text("Haze"));
                ui.checkbox(&mut settings.work_light, "Work light");
                ui.checkbox(&mut settings.grid, "Grid");
                ui.checkbox(&mut state.show_monitor, "DMX monitor");
                ui.separator();
                ui.label(&net.0);
            });
        })
        .response
        .rect
        .height();

    // --- Left: library ---------------------------------------------------
    let left = egui::Panel::left("library")
        .resizable(true)
        .default_size(240.0)
        .show(&mut root, |ui| {
            ui.heading("Library");
            ui.add(egui::TextEdit::singleline(&mut state.library_filter).hint_text("Filter…"));
            let filter = state.library_filter.to_lowercase();
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::CollapsingHeader::new("Fixtures")
                    .default_open(true)
                    .show(ui, |ui| {
                        for (id, name, mode) in GENERIC_FIXTURES {
                            if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                                continue;
                            }
                            if ui.button(name).on_hover_text(id).clicked() {
                                let address = next_free_address(
                                    &scene.0,
                                    0,
                                    profiles.footprint(id, mode),
                                    &profiles,
                                );
                                let object = SceneObject {
                                    id: ObjectId::new(),
                                    name: name.into(),
                                    kind: ObjectKind::Fixture {
                                        fixture_type: id.into(),
                                        mode: mode.into(),
                                        address,
                                        fid: None,
                                    },
                                    transform: CoreTransform::from_translation(glam::Vec3::new(
                                        0.0, 0.0, 3.0,
                                    )),
                                    parent: None,
                                };
                                selection.0 = Some(object.id);
                                execute(&mut scene, &mut history, SceneCommand::Add { object });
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
                                    let object = SceneObject {
                                        id: ObjectId::new(),
                                        name: item.name.clone(),
                                        kind: ObjectKind::LibraryItem {
                                            item: item.id.clone(),
                                        },
                                        transform: CoreTransform::default(),
                                        parent: None,
                                    };
                                    selection.0 = Some(object.id);
                                    execute(&mut scene, &mut history, SceneCommand::Add { object });
                                }
                            }
                        });
                }
            });
        })
        .response
        .rect
        .width();

    // --- Right: scene + properties ---------------------------------------
    let right = egui::Panel::right("scene")
        .resizable(true)
        .default_size(300.0)
        .show(&mut root, |ui| {
            ui.heading("Scene");
            egui::ScrollArea::vertical()
                .id_salt("scene_list")
                .max_height(ui.available_height() * 0.45)
                .show(ui, |ui| {
                    for o in &scene.0.objects {
                        let label = match &o.kind {
                            ObjectKind::Fixture { address: Some(a), .. } => format!("💡 {}  ({a})", o.name),
                            ObjectKind::Fixture { .. } => format!("💡 {}", o.name),
                            ObjectKind::LibraryItem { .. } => o.name.clone(),
                            ObjectKind::Group => format!("▸ {}", o.name),
                        };
                        if ui.selectable_label(selection.0 == Some(o.id), label).clicked() {
                            selection.0 = Some(o.id);
                        }
                    }
                });
            ui.separator();
            ui.heading("Properties");
            match selection.0.and_then(|id| scene.0.get(id).cloned()) {
                Some(obj) => properties(ui, &mut state, &mut scene, &mut history, &profiles, &obj),
                None => {
                    ui.label("Nothing selected. Click an object in the viewport or the list; F frames it.");
                }
            }
        })
        .response
        .rect
        .width();

    // --- Bottom: DMX monitor ---------------------------------------------
    let bottom = if state.show_monitor {
        egui::Panel::bottom("dmx_monitor")
            .resizable(true)
            .default_size(230.0)
            .show(&mut root, |ui| dmx_monitor(ui, &mut state, &dmx))
            .response
            .rect
            .height()
    } else {
        0.0
    };

    // --- Viewport --------------------------------------------------------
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
        if camera
            .viewport
            .as_ref()
            .map(|v| (v.physical_position, v.physical_size))
            != Some((vp.physical_position, vp.physical_size))
        {
            camera.viewport = Some(vp);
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
    let blocked = ctx.egui_is_using_pointer()
        || (!pointer_in_viewport && !(dragging && !input.pointer_blocked));
    input.pointer_blocked = blocked;
    input.keyboard_blocked = ctx.egui_wants_keyboard_input();
    Ok(())
}

fn properties(
    ui: &mut egui::Ui,
    state: &mut UiState,
    scene: &mut SceneResource,
    history: &mut EditorHistory,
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
        execute(scene, history, SceneCommand::Rename { id: obj.id, name });
    }
    if !r.inner.has_focus() && *name != obj.name && !r.inner.lost_focus() {
        // Changed by undo/redo etc.
        *name = obj.name.clone();
    }

    // Transform (core coordinates: Z up, meters, degrees).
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
    });
    if changed {
        t.rotation = core_rotation_from_euler_deg(euler);
        if state.editing.is_none_or(|(id, _)| id != obj.id) {
            state.editing = Some((obj.id, obj.transform));
        }
        // Live preview without an undo step.
        if let Some(o) = scene.0.get_mut(obj.id) {
            o.transform = t;
        }
    }
    if released && let Some((id, original)) = state.editing.take() {
        if let Some(o) = scene.0.get_mut(id) {
            let final_t = o.transform;
            o.transform = original;
            execute(
                scene,
                history,
                SceneCommand::SetTransform {
                    id,
                    transform: final_t,
                },
            );
        }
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
        if let Some(fid) = fid {
            ui.label(format!("FID: {fid}"));
        }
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
                execute(
                    scene,
                    history,
                    SceneCommand::SetPatch {
                        id: obj.id,
                        address: Some(a),
                        fid: *fid,
                    },
                );
            }
            if address.is_some() && ui.button("Unpatch").clicked() {
                execute(
                    scene,
                    history,
                    SceneCommand::SetPatch {
                        id: obj.id,
                        address: None,
                        fid: *fid,
                    },
                );
                state.patch_buf = None;
            }
        });
    }
    ui.separator();
    if ui.button("Delete").clicked() {
        execute(scene, history, SceneCommand::Remove { id: obj.id });
    }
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
                        format!("Universe {}", u.0),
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
