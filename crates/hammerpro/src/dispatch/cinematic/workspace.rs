//! The Cinematic workspace (stage 6): replaces the editor views while open (View > Cinematic workspace,
//! Ctrl+Alt+K, or the command palette). The dock layout and the Hammer / Hammer++ layout presets are not
//! touched: leaving the workspace shows the normal layout again.
//!
//! - Shot library (left): shots in sequence order with thumbnails, reorder, duplicate, rename, delete, presets,
//!   and each shot's takes (select, rating, notes).
//! - Cinematic viewport (centre): exactly the capture (clean render policy, letterbox, effects), with
//!   safe-frame guides drawn over it (never into renders), and a plan / side path view with draggable
//!   keyframe handles and Bezier tangents.
//! - Camera inspector (right): lens, FOV, roll, focus and aperture, interpolation, ease, look targets, handheld,
//!   motion blur, environment keys, presets, path collisions.
//! - Timeline (bottom): tracks for position, rotation, FOV, focus, environment and music (waveform and
//!   markers); keyframe diamonds dragged in time with snapping, add/delete, scrubber, play/pause, loop, fps and
//!   timecode. The render queue sits next to it.
//!
//! Every edit goes through the cinematic undo history (Ctrl+Z / Ctrl+Y act on it while the workspace is open;
//! the map's undo is separate).

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, pos2, vec2};
use glam::DVec3;
use hp_app::data_colors as dc;
use hp_app::{AppState, t, tf};
use hp_cine::timeline::{SnapMode, Track};
use hp_cine::{Interp, Keyframe, Shot};

use super::{effects, jobs, produce, render, scout};

pub(crate) const PREVIEW_VIEW: u32 = 0x4349_4E47;
const THUMB: [u32; 2] = [160, 90];
const DIAMOND: f32 = 6.0;
const LABEL_W: f32 = 92.0;
const ROW_H: f32 = 22.0;

struct Drag {
    shot: Shot,
    keys: Vec<usize>,
    t0: f64,
    env: bool,
}

#[derive(Default)]
struct Ws {
    preview: Option<egui::TextureHandle>,
    preview_key: u64,
    preview_at: f64,
    preview_error: Option<String>,
    thumbs: HashMap<String, (u64, egui::TextureHandle)>,
    drag: Option<Drag>,
    marker_drag: Option<(usize, f64, f64)>,
    rename: Option<(String, String)>,
    note_edit: Option<(String, String)>,
    path_drag: Option<(usize, bool, Shot)>,
    preset: usize,
    last_check: Option<serde_json::Value>,
}

thread_local! {
    static WS: RefCell<Ws> = RefCell::new(Ws::default());
}

fn hash_of(v: &impl serde::Serialize, extra: &[u64]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(v).unwrap_or_default().hash(&mut h);
    extra.hash(&mut h);
    h.finish()
}

/// Opens (true), closes (false) or toggles (None) the workspace.
pub(crate) fn open(state: &mut AppState, on: Option<bool>) -> bool {
    let rt = &mut state.runtime.cine;
    let on = on.unwrap_or(!rt.workspace);
    if on == rt.workspace {
        return on;
    }
    rt.workspace = on;
    rt.playing = None;
    produce::music_sync(state, None);
    if on {
        if state.runtime.cine.project.is_none() {
            super::new_project(state, None);
        }
        let rt = &mut state.runtime.cine;
        if rt.selected.is_none() {
            rt.selected = rt.project.as_ref().and_then(|p| p.ordered().first().map(|s| s.id.clone()));
        }
        if rt.preview_size == 0 {
            rt.preview_size = 960;
        }
        rt.guides = true;
        rt.commit_history(false);
        if state.gfx.is_some() {
            render::begin(state);
        }
        fit_timeline(state);
    } else {
        render::end(state);
        WS.with(|w| {
            let mut w = w.borrow_mut();
            w.drag = None;
            w.path_drag = None;
        });
    }
    on
}

pub(crate) fn fit_timeline(state: &mut AppState) {
    let d = state.runtime.cine.shot().map_or(5.0, Shot::duration).max(1.0);
    let tv = &mut state.runtime.cine.timeline;
    tv.start = -0.2;
    tv.end = d + 0.5;
}

fn edit(state: &mut AppState, label: &str) {
    let rt = &mut state.runtime.cine;
    rt.edit_label.get_or_insert_with(|| label.to_owned());
    rt.dirty = true;
}

/// The whole workspace (called instead of the editor views).
pub(crate) fn ui(ui: &mut egui::Ui, state: &mut AppState) {
    top_bar(ui, state);
    egui::Panel::left("cine_ws_shots").resizable(true).default_size(230.0).min_size(170.0).show(ui, |ui| shot_library(ui, state));
    egui::Panel::right("cine_ws_inspector").resizable(true).default_size(300.0).min_size(220.0).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| inspector(ui, state));
    });
    egui::Panel::bottom("cine_ws_timeline").resizable(true).default_size(250.0).min_size(160.0).show(ui, |ui| {
        egui::Panel::right("cine_ws_queue").resizable(true).default_size(300.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| render_queue(ui, state));
        });
        timeline(ui, state);
    });
    let rect = ui.available_rect_before_wrap();
    let path_w = (rect.width() * 0.28).clamp(160.0, 420.0);
    let view_rect = Rect::from_min_max(rect.min, pos2(rect.max.x - path_w - 6.0, rect.max.y));
    let path_rect = Rect::from_min_max(pos2(rect.max.x - path_w, rect.min.y), rect.max);
    viewport(ui, state, view_rect);
    path_view(ui, state, path_rect);
    ui.allocate_rect(rect, Sense::hover());
}

fn top_bar(ui: &mut egui::Ui, state: &mut AppState) {
    egui::Panel::top("cine_ws_top").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.button(t!("cine.ws_exit")).on_hover_text(t!("cine.ws_exit_tip")).clicked() {
                open(state, Some(false));
                return;
            }
            ui.separator();
            let now = state.frame.time;
            let rt = &mut state.runtime.cine;
            let d = rt.shot().map_or(0.0, Shot::duration);
            let playing = rt.playing.is_some();
            if ui.button(if playing { t!("cine.pause") } else { t!("cine.play") }).clicked() {
                toggle_play(state, now);
            }
            let rt = &mut state.runtime.cine;
            ui.toggle_value(&mut rt.timeline.looping, t!("cine.loop"));
            if let Some(p) = rt.playing.as_mut() {
                p.looping = rt.timeline.looping;
            }
            let fps = rt.project.as_ref().map_or(24, |p| p.render.fps);
            ui.monospace(format!(
                "{}  /  {}  ({} fps, frame {})",
                hp_cine::timeline::timecode(rt.playhead, fps),
                hp_cine::timeline::timecode(d, fps),
                fps,
                (rt.playhead * f64::from(fps) + 1e-6).floor() as u64
            ));
            ui.separator();
            let (u, r) = (rt.history.can_undo(), rt.history.can_redo());
            if ui.add_enabled(u, egui::Button::new(t!("cine.undo"))).clicked() {
                rt.undo();
            }
            if ui.add_enabled(r, egui::Button::new(t!("cine.redo"))).clicked() {
                rt.redo();
            }
            ui.separator();
            ui.label(t!("cine.snap"));
            egui::ComboBox::from_id_salt("cine_ws_snap").selected_text(rt.timeline.snap.id()).show_ui(ui, |ui| {
                for m in SnapMode::ALL {
                    ui.selectable_value(&mut rt.timeline.snap, m, m.id());
                }
            });
            ui.checkbox(&mut rt.guides, t!("cine.guides"));
            ui.checkbox(&mut rt.preview_motion_blur, t!("cine.preview_mb"));
            ui.checkbox(&mut rt.music_on, t!("cine.music_on"));
            ui.separator();
            let name = rt.project.as_ref().map(|p| p.name.clone()).unwrap_or_default();
            ui.label(format!("{name}{}", if rt.dirty { " *" } else { "" }));
            if ui.button(t!("cine.save")).clicked() {
                super::save(state);
            }
            if !state.runtime.cine.status.is_empty() {
                ui.small(state.runtime.cine.status.clone());
            }
        });
    });
}

pub(crate) fn toggle_play(state: &mut AppState, now: f64) {
    let rt = &mut state.runtime.cine;
    let d = rt.shot().map_or(0.0, Shot::duration);
    if rt.playing.is_some() {
        rt.playing = None;
        produce::music_sync(state, None);
    } else {
        let from = if rt.playhead >= d { 0.0 } else { rt.playhead };
        rt.playing = Some(hp_app::cinematic::Playback { started: now, from, looping: rt.timeline.looping });
        let seq = rt.shot_start() + from;
        produce::music_sync(state, Some(seq));
    }
}

// ---- shot library ----

fn shot_library(ui: &mut egui::Ui, state: &mut AppState) {
    ui.horizontal(|ui| {
        ui.strong(t!("cine.shots"));
        if ui.button(t!("cine.new_shot")).clicked() {
            let key = super::key_from_camera(state, 0.0);
            let mut key2 = key.clone();
            key2.time = 4.0;
            let rt = &mut state.runtime.cine;
            if let Some(p) = rt.project.as_mut() {
                let id = p.new_shot_id();
                let mut s = Shot::new(id.clone(), id.clone());
                s.keyframes = vec![key, key2];
                p.shots.push(s);
                if !p.sequence.is_empty() {
                    p.sequence.push(id.clone());
                }
                rt.selected = Some(id);
                rt.selected_keys.clear();
                rt.playhead = 0.0;
            }
            edit(state, "new shot");
        }
    });
    let presets = state.runtime.cine.project.as_ref().map(hp_cine::presets::of).unwrap_or_default();
    WS.with(|w| {
        let mut w = w.borrow_mut();
        ui.horizontal(|ui| {
            let sel = w.preset.min(presets.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("cine_ws_preset").selected_text(presets.get(sel).map_or("", |p| p.name.as_str())).show_ui(ui, |ui| {
                for (i, p) in presets.iter().enumerate() {
                    ui.selectable_value(&mut w.preset, i, &p.name).on_hover_text(&p.description);
                }
            });
            if ui.button(t!("cine.new_from_preset")).on_hover_text(t!("cine.new_from_preset_tip")).clicked()
                && let Some(pr) = presets.get(sel)
            {
                let c = &state.cameras.cam3d;
                let (pos, yaw) = (c.pos, c.yaw_deg);
                let rt = &mut state.runtime.cine;
                if let Some(p) = rt.project.as_mut() {
                    let id = p.new_shot_id();
                    let mut s = Shot::new(id.clone(), pr.name.clone());
                    pr.apply(&mut s, pos, yaw);
                    p.shots.push(s);
                    if !p.sequence.is_empty() {
                        p.sequence.push(id.clone());
                    }
                    rt.selected = Some(id);
                    rt.playhead = 0.0;
                }
                edit(state, "new shot from preset");
            }
        });
    });
    ui.separator();
    let ids: Vec<String> = state.runtime.cine.project.as_ref().map(|p| p.ordered().iter().map(|s| s.id.clone()).collect()).unwrap_or_default();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (i, id) in ids.iter().enumerate() {
            shot_card(ui, state, id, i, ids.len());
        }
    });
}

fn shot_card(ui: &mut egui::Ui, state: &mut AppState, id: &str, index: usize, count: usize) {
    let Some(shot) = state.runtime.cine.project.as_ref().and_then(|p| p.shot(id)).cloned() else { return };
    let selected = state.runtime.cine.selected.as_deref() == Some(id);
    let thumb = thumbnail(ui.ctx(), state, &shot);
    let frame = egui::Frame::group(ui.style()).fill(if selected { ui.visuals().selection.bg_fill.gamma_multiply(0.35) } else { ui.visuals().panel_fill });
    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(96.0, 54.0), Sense::click());
            match &thumb {
                Some(t) => {
                    ui.painter().image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    ui.painter().rect_filled(r, 2.0, Color32::from_gray(30));
                }
            }
            if resp.clicked() {
                select_shot(state, id);
            }
            ui.vertical(|ui| {
                let renaming = WS.with(|w| w.borrow().rename.as_ref().filter(|(s, _)| s == id).map(|(_, n)| n.clone()));
                if let Some(mut name) = renaming {
                    let r = ui.text_edit_singleline(&mut name);
                    let done = r.lost_focus();
                    WS.with(|w| w.borrow_mut().rename = Some((id.to_owned(), name.clone())));
                    if done {
                        if let Some(s) = state.runtime.cine.project.as_mut().and_then(|p| p.shot_mut(id)) {
                            s.name = name;
                        }
                        WS.with(|w| w.borrow_mut().rename = None);
                        edit(state, "rename shot");
                    } else {
                        r.request_focus();
                    }
                } else if ui.selectable_label(selected, format!("{}. {}", index + 1, shot.name)).clicked() {
                    select_shot(state, id);
                }
                let takes = state.runtime.cine.project.as_ref().map_or(0, |p| p.takes_of(id).len());
                ui.small(format!("{} · {:.1} s · {}", shot.interpolation.id(), shot.duration(), tf!("cine.take_count", takes)));
                ui.horizontal(|ui| {
                    if ui.add_enabled(index > 0, egui::Button::new("▲").small()).on_hover_text(t!("cine.move_up")).clicked() {
                        reorder(state, id, index - 1);
                    }
                    if ui.add_enabled(index + 1 < count, egui::Button::new("▼").small()).on_hover_text(t!("cine.move_down")).clicked() {
                        reorder(state, id, index + 1);
                    }
                    if ui.small_button(t!("cine.rename")).clicked() {
                        WS.with(|w| w.borrow_mut().rename = Some((id.to_owned(), shot.name.clone())));
                    }
                    if ui.small_button(t!("cine.duplicate")).clicked() {
                        duplicate(state, id);
                    }
                    if ui.small_button("🗑").on_hover_text(t!("cine.delete_shot")).clicked() {
                        if let Some(p) = state.runtime.cine.project.as_mut() {
                            p.shots.retain(|s| s.id != id);
                            p.sequence.retain(|s| s != id);
                        }
                        state.runtime.cine.fix_selection();
                        edit(state, "delete shot");
                    }
                });
            });
        });
        if selected {
            takes_list(ui, state, id);
        }
    });
}

fn select_shot(state: &mut AppState, id: &str) {
    let rt = &mut state.runtime.cine;
    if rt.selected.as_deref() != Some(id) {
        rt.selected = Some(id.to_owned());
        rt.selected_keys.clear();
        rt.selected_key = None;
        rt.playhead = 0.0;
        rt.playing = None;
        produce::music_sync(state, None);
        fit_timeline(state);
    }
}

/// Moves a shot to a new place in the sequence.
pub(crate) fn reorder(state: &mut AppState, id: &str, to: usize) {
    let Some(p) = state.runtime.cine.project.as_mut() else { return };
    let mut order: Vec<String> = p.ordered().iter().map(|s| s.id.clone()).collect();
    let Some(from) = order.iter().position(|s| s == id) else { return };
    let item = order.remove(from);
    order.insert(to.min(order.len()), item);
    p.sequence = order;
    edit(state, "reorder shots");
}

/// Duplicates a shot (new id, same keys and settings, no takes) right after it.
pub(crate) fn duplicate(state: &mut AppState, id: &str) -> Option<String> {
    let p = state.runtime.cine.project.as_mut()?;
    let mut s = p.shot(id)?.clone();
    let new = p.new_shot_id();
    s.id = new.clone();
    s.name = format!("{} copy", s.name);
    s.selected_take = None;
    let mut order: Vec<String> = p.ordered().iter().map(|x| x.id.clone()).collect();
    let at = order.iter().position(|x| x == id).map_or(order.len(), |i| i + 1);
    order.insert(at, new.clone());
    p.shots.push(s);
    p.sequence = order;
    state.runtime.cine.selected = Some(new.clone());
    edit(state, "duplicate shot");
    Some(new)
}

fn takes_list(ui: &mut egui::Ui, state: &mut AppState, id: &str) {
    let takes: Vec<hp_cine::production::Take> = state.runtime.cine.project.as_ref().map(|p| p.takes_of(id).into_iter().cloned().collect()).unwrap_or_default();
    if takes.is_empty() {
        ui.small(t!("cine.no_takes"));
        return;
    }
    let selected = state.runtime.cine.project.as_ref().and_then(|p| p.selected_take(id)).map(|t| t.id.clone());
    for take in takes.iter().rev() {
        ui.horizontal(|ui| {
            if ui.radio(selected.as_deref() == Some(take.id.as_str()), &take.id).on_hover_text(t!("cine.select_take")).clicked() {
                if let Some(s) = state.runtime.cine.project.as_mut().and_then(|p| p.shot_mut(id)) {
                    s.selected_take = Some(take.id.clone());
                }
                edit(state, "select take");
            }
            for star in 1..=5u8 {
                let on = take.rating >= star;
                if ui.small_button(if on { "★" } else { "☆" }).clicked() {
                    let r = if take.rating == star { 0 } else { star };
                    if let Some(t) = state.runtime.cine.project.as_mut().and_then(|p| p.take_mut(&take.id)) {
                        t.rating = r;
                    }
                    edit(state, "rate take");
                }
            }
        });
        let editing = WS.with(|w| w.borrow().note_edit.as_ref().filter(|(t, _)| t == &take.id).map(|(_, n)| n.clone()));
        let mut note = editing.unwrap_or_else(|| take.notes.clone());
        let r = ui.add(egui::TextEdit::singleline(&mut note).hint_text(t!("cine.take_notes")));
        if r.changed() {
            WS.with(|w| w.borrow_mut().note_edit = Some((take.id.clone(), note.clone())));
        }
        if r.lost_focus() {
            if let Some(t) = state.runtime.cine.project.as_mut().and_then(|p| p.take_mut(&take.id))
                && t.notes != note
            {
                t.notes = note;
                state.runtime.cine.edit_label = Some("take notes".into());
                state.runtime.cine.dirty = true;
            }
            WS.with(|w| w.borrow_mut().note_edit = None);
        }
    }
}

fn thumbnail(ctx: &egui::Context, state: &mut AppState, shot: &Shot) -> Option<egui::TextureHandle> {
    let key = hash_of(shot, &[]);
    let have = WS.with(|w| w.borrow().thumbs.get(&shot.id).map(|(k, t)| (*k == key, t.clone())));
    if let Some((true, t)) = &have {
        return Some(t.clone());
    }
    if shot.keyframes.is_empty() || state.gfx.is_none() || state.runtime.cine.queue.busy() {
        return have.map(|(_, t)| t);
    }
    let pose = shot.sample(shot.duration() * 0.5);
    render::begin(state);
    match render::render_pose(state, render::SCOUT_VIEW, &pose, &shot.lens, THUMB, shot.duration() * 0.5) {
        Ok(img) => {
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
            let tex = ctx.load_texture(format!("cine_thumb_{}", shot.id), ci, egui::TextureOptions::LINEAR);
            WS.with(|w| w.borrow_mut().thumbs.insert(shot.id.clone(), (key, tex.clone())));
            Some(tex)
        }
        Err(_) => have.map(|(_, t)| t),
    }
}

// ---- viewport ----

fn preview_size(state: &AppState, rect: Rect) -> [u32; 2] {
    let (pw, ph) = state.runtime.cine.project.as_ref().map_or((1920.0, 1080.0), |p| (f64::from(p.render.width), f64::from(p.render.height)));
    let long = f64::from(state.runtime.cine.preview_size.clamp(320, 3840));
    let fit = (f64::from(rect.width()) / pw).min(f64::from(rect.height()) / ph).max(0.05);
    let scale = (long / pw.max(ph)).min(fit * f64::from(1.0f32));
    let w = ((pw * scale).round() as u32).max(32) & !1;
    let h = ((ph * scale).round() as u32).max(18) & !1;
    [w, h]
}

fn viewport(ui: &mut egui::Ui, state: &mut AppState, rect: Rect) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_gray(12));
    let Some(shot) = state.runtime.cine.shot().cloned() else {
        painter.text(rect.center(), Align2::CENTER_CENTER, t!("cine.ws_no_shot"), FontId::proportional(16.0), Color32::GRAY);
        return;
    };
    let size = preview_size(state, rect);
    let t = state.runtime.cine.playhead;
    let mb = state.runtime.cine.preview_motion_blur;
    let fps = state.runtime.cine.project.as_ref().map_or(24, |p| p.render.fps);
    let lit = state.runtime.cine.project.as_ref().is_none_or(|p| p.render.lit);
    let key = hash_of(&shot, &[t.to_bits(), u64::from(size[0]), u64::from(size[1]), u64::from(mb), u64::from(lit)]);
    let now = state.frame.time;
    let (old_key, at) = WS.with(|w| {
        let w = w.borrow();
        (w.preview_key, w.preview_at)
    });
    let stale = key != old_key || (now - at > 1.0 && state.runtime.cine.playing.is_none());
    if stale && state.gfx.is_some() && !state.runtime.cine.queue.busy() {
        render::begin(state);
        let seq = state.runtime.cine.shot_start() + t;
        let r = effects::render_shot_frame(state, PREVIEW_VIEW, &shot, t, seq, fps, size, mb);
        WS.with(|w| {
            let mut w = w.borrow_mut();
            w.preview_key = key;
            w.preview_at = now;
            match r {
                Ok(img) => {
                    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                    match &mut w.preview {
                        Some(tex) => tex.set(ci, egui::TextureOptions::LINEAR),
                        None => w.preview = Some(ui.ctx().load_texture("cine_ws_preview", ci, egui::TextureOptions::LINEAR)),
                    }
                    w.preview_error = None;
                }
                Err(e) => w.preview_error = Some(e),
            }
        });
    }
    let (pw, ph) = (size[0] as f32, size[1] as f32);
    let scale = (rect.width() / pw).min(rect.height() / ph);
    let img_rect = Rect::from_center_size(rect.center(), vec2(pw * scale, ph * scale));
    WS.with(|w| {
        let w = w.borrow();
        if let Some(tex) = &w.preview {
            painter.image(tex.id(), img_rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        if let Some(e) = &w.preview_error {
            painter.text(img_rect.left_top() + vec2(8.0, 8.0), Align2::LEFT_TOP, e, FontId::proportional(13.0), dc::CINE_ERROR);
        }
    });
    if state.runtime.cine.guides {
        let [ax, ay, aw, ah] = hp_cine::path::active_area(size[0], size[1], shot.lens.ratio());
        let k = img_rect.width() / pw;
        let active = Rect::from_min_size(img_rect.min + vec2(ax as f32 * k, ay as f32 * k), vec2(aw as f32 * k, ah as f32 * k));
        let guide = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 70));
        painter.rect_stroke(active.shrink2(active.size() * 0.035), 0.0, guide, egui::StrokeKind::Inside);
        painter.rect_stroke(active.shrink2(active.size() * 0.05), 0.0, Stroke::new(1.0, dc::CINE_TITLE_SAFE), egui::StrokeKind::Inside);
        for i in 1..3 {
            let x = active.left() + active.width() * i as f32 / 3.0;
            let y = active.top() + active.height() * i as f32 / 3.0;
            painter.line_segment([pos2(x, active.top()), pos2(x, active.bottom())], Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 35)));
            painter.line_segment([pos2(active.left(), y), pos2(active.right(), y)], Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 35)));
        }
    }
    let fov = shot.sample(t).fov;
    let focal = hp_cine::dof::focal_length_mm(fov, shot.dof.as_ref().map_or(24.0, |d| d.sensor_height_mm));
    let mut info = format!("{}  ·  {}x{} preview  ·  {:.1}° / {:.0} mm", shot.name, size[0], size[1], fov, focal);
    if let Some(f) = shot.focus_at(t) {
        info.push_str(&format!("  ·  focus {f:.0} u  f/{:.1}", shot.dof.as_ref().map_or(0.0, |d| d.f_stop)));
    }
    painter.text(rect.left_bottom() + vec2(8.0, -6.0), Align2::LEFT_BOTTOM, info, FontId::monospace(12.0), Color32::from_gray(190));
}

// ---- path view ----

fn path_view(ui: &mut egui::Ui, state: &mut AppState, rect: Rect) {
    let side = state.runtime.cine.path_view_side;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_gray(22));
    let toggle = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(110.0, 20.0));
    let tr = ui.interact(toggle, ui.scope_id().with("cine_path_toggle"), Sense::click());
    painter.rect_filled(toggle, 3.0, Color32::from_gray(45));
    painter.text(toggle.center(), Align2::CENTER_CENTER, if side { t!("cine.path_side") } else { t!("cine.path_top") }, FontId::proportional(12.0), Color32::WHITE);
    if tr.clicked() {
        state.runtime.cine.path_view_side = !side;
    }
    let Some(shot) = state.runtime.cine.shot().cloned() else { return };
    if shot.keyframes.is_empty() {
        return;
    }
    let axes = |p: DVec3| if side { (p.x + p.y * 0.0, p.z) } else { (p.x, p.y) };
    let pts = shot.path_points(160);
    let mut lo = (f64::MAX, f64::MAX);
    let mut hi = (f64::MIN, f64::MIN);
    for p in pts.iter().chain(shot.keyframes.iter().map(|k| &k.position)) {
        let (x, y) = axes(*p);
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    let inner = rect.shrink(28.0);
    let span = ((hi.0 - lo.0).max(hi.1 - lo.1)).max(64.0) * 1.15;
    let c = ((lo.0 + hi.0) * 0.5, (lo.1 + hi.1) * 0.5);
    let scale = f64::from(inner.width().min(inner.height())) / span;
    let to_screen = |p: DVec3| {
        let (x, y) = axes(p);
        pos2(inner.center().x + ((x - c.0) * scale) as f32, inner.center().y - ((y - c.1) * scale) as f32)
    };
    let from_screen = |s: Pos2| -> (f64, f64) { (c.0 + f64::from(s.x - inner.center().x) / scale, c.1 - f64::from(s.y - inner.center().y) / scale) };
    let line: Vec<Pos2> = pts.iter().map(|p| to_screen(*p)).collect();
    painter.add(egui::Shape::line(line, Stroke::new(2.0, dc::CINE_PATH)));
    let pose = shot.sample(state.runtime.cine.playhead);
    let cam = to_screen(pose.pos);
    let fwd = to_screen(pose.pos + pose.forward() * (40.0 / scale));
    painter.circle_filled(cam, 5.0, dc::CINE_CAMERA);
    painter.line_segment([cam, fwd], Stroke::new(2.0, dc::CINE_CAMERA));
    let bezier = shot.interpolation == Interp::Bezier;
    let sel = state.runtime.cine.selected_keys.clone();
    let mut new_drag = None;
    let mut moved: Option<(usize, bool, (f64, f64))> = None;
    let mut clicked = None;
    for (i, k) in shot.keyframes.iter().enumerate() {
        let p = to_screen(k.position);
        let is_sel = sel.contains(&i);
        // Tangents: Bezier handles (editable), or the automatic direction of the path.
        let tangent = k.out_handle.unwrap_or_else(|| {
            let a = shot.keyframes.get(i.saturating_sub(1)).map_or(k.position, |x| x.position);
            let b = shot.keyframes.get(i + 1).map_or(k.position, |x| x.position);
            (b - a) / 6.0
        });
        let tp = to_screen(k.position + tangent);
        let tn = to_screen(k.position - k.in_handle.map_or(tangent, |h| -h));
        let tc = if bezier { dc::CINE_TANGENT } else { Color32::from_gray(90) };
        painter.line_segment([tn, tp], Stroke::new(1.0, tc));
        if bezier {
            painter.circle_stroke(tp, 4.0, Stroke::new(1.5, tc));
            let tr = ui.interact(Rect::from_center_size(tp, vec2(10.0, 10.0)), ui.scope_id().with(("cine_tan", i)), Sense::drag());
            if tr.drag_started() {
                new_drag = Some((i, true));
            }
            if tr.dragged()
                && let Some(m) = tr.interact_pointer_pos()
            {
                moved = Some((i, true, from_screen(m)));
            }
        }
        painter.circle_filled(p, if is_sel { 6.0 } else { 4.5 }, if is_sel { dc::CINE_KEY_SELECTED } else { Color32::WHITE });
        painter.text(p + vec2(7.0, -7.0), Align2::LEFT_BOTTOM, format!("{i}"), FontId::proportional(11.0), Color32::from_gray(200));
        let r = ui.interact(Rect::from_center_size(p, vec2(12.0, 12.0)), ui.scope_id().with(("cine_key", i)), Sense::click_and_drag());
        if r.clicked() {
            clicked = Some(i);
        }
        if r.drag_started() {
            new_drag = Some((i, false));
        }
        if r.dragged()
            && let Some(m) = r.interact_pointer_pos()
        {
            moved = Some((i, false, from_screen(m)));
        }
    }
    if let Some(i) = clicked {
        let rt = &mut state.runtime.cine;
        rt.selected_keys = vec![i];
        rt.selected_key = Some(i);
        if let Some(t) = shot.keyframes.get(i).map(|k| k.time) {
            rt.playhead = t;
        }
    }
    WS.with(|w| {
        let mut w = w.borrow_mut();
        if let Some((i, tangent)) = new_drag {
            w.path_drag = Some((i, tangent, shot.clone()));
        }
        if !ui.ctx().input(|i| i.pointer.any_down()) {
            w.path_drag = None;
        }
    });
    if let Some((i, tangent, (x, y))) = moved {
        let rt = &mut state.runtime.cine;
        if let Some(s) = rt.shot_mut()
            && let Some(k) = s.keyframes.get_mut(i)
        {
            if tangent {
                let (kx, ky) = axes(k.position);
                let mut h = k.out_handle.unwrap_or(DVec3::ZERO);
                if side {
                    h.x = x - kx;
                    h.z = y - ky;
                } else {
                    h.x = x - kx;
                    h.y = y - ky;
                }
                k.out_handle = Some(h);
                k.in_handle = Some(-h);
            } else if side {
                k.position.x = x.round();
                k.position.z = y.round();
            } else {
                k.position.x = x.round();
                k.position.y = y.round();
            }
        }
        edit(state, if tangent { "move tangent" } else { "move keyframe" });
    }
    painter.text(rect.left_bottom() + vec2(6.0, -4.0), Align2::LEFT_BOTTOM, t!("cine.path_hint"), FontId::proportional(11.0), Color32::from_gray(140));
}

// ---- inspector ----

fn inspector(ui: &mut egui::Ui, state: &mut AppState) {
    let cam_key = super::key_from_camera(state, state.runtime.cine.playhead);
    let cam = state.cameras.cam3d.pos;
    let rt = &mut state.runtime.cine;
    let playhead = rt.playhead;
    let sel_key = rt.selected_keys.first().copied().or(rt.selected_key);
    let Some(shot) = rt.shot_mut() else {
        ui.label(t!("cine.ws_no_shot"));
        return;
    };
    let before = shot.clone();
    ui.heading(t!("cine.inspector"));
    egui::CollapsingHeader::new(t!("cine.motion")).default_open(true).show(ui, |ui| {
        egui::Grid::new("cine_motion").num_columns(2).show(ui, |ui| {
            ui.label(t!("cine.interpolation"));
            egui::ComboBox::from_id_salt("cine_ws_interp").selected_text(shot.interpolation.id()).show_ui(ui, |ui| {
                for i in Interp::ALL {
                    ui.selectable_value(&mut shot.interpolation, i, i.id());
                }
            });
            ui.end_row();
            ui.label(t!("cine.timing"));
            egui::ComboBox::from_id_salt("cine_ws_timing").selected_text(format!("{:?}", shot.timing)).show_ui(ui, |ui| {
                ui.selectable_value(&mut shot.timing, hp_cine::Timing::ConstantSpeed, "constant_speed");
                ui.selectable_value(&mut shot.timing, hp_cine::Timing::Keyframes, "keyframes");
            });
            ui.end_row();
            ui.label(t!("cine.rotation_interp"));
            egui::ComboBox::from_id_salt("cine_ws_rot").selected_text(format!("{:?}", shot.rotation_interp)).show_ui(ui, |ui| {
                ui.selectable_value(&mut shot.rotation_interp, hp_cine::RotInterp::Squad, "squad");
                ui.selectable_value(&mut shot.rotation_interp, hp_cine::RotInterp::Slerp, "slerp");
            });
            ui.end_row();
            ui.label(t!("cine.ease"));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut shot.ease.ease_in).range(0.0..=0.5).speed(0.01));
                ui.add(egui::DragValue::new(&mut shot.ease.ease_out).range(0.0..=0.5).speed(0.01));
            });
            ui.end_row();
        });
        let mut hh = shot.handheld.is_some();
        if ui.checkbox(&mut hh, t!("cine.handheld")).changed() {
            shot.handheld = hh.then(hp_cine::Handheld::default);
        }
        if let Some(h) = shot.handheld.as_mut() {
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut h.amplitude).range(0.0..=64.0).speed(0.1).prefix("amp "));
                ui.add(egui::DragValue::new(&mut h.angle).range(0.0..=10.0).speed(0.05).prefix("ang "));
                ui.add(egui::DragValue::new(&mut h.frequency).range(0.05..=10.0).speed(0.05).prefix("Hz "));
                ui.add(egui::DragValue::new(&mut h.seed).prefix("seed "));
            });
        }
    });
    egui::CollapsingHeader::new(t!("cine.lens")).default_open(true).show(ui, |ui| {
        egui::Grid::new("cine_lens").num_columns(2).show(ui, |ui| {
            ui.label(t!("cine.fov"));
            ui.add(egui::Slider::new(&mut shot.lens.fov, 5.0..=150.0).suffix("°"));
            ui.end_row();
            ui.label(t!("cine.focal"));
            let sensor = shot.dof.as_ref().map_or(24.0, |d| d.sensor_height_mm);
            ui.monospace(format!("{:.1} mm", hp_cine::dof::focal_length_mm(shot.lens.fov, sensor)));
            ui.end_row();
            ui.label(t!("cine.aspect"));
            egui::ComboBox::from_id_salt("cine_ws_aspect").selected_text(shot.lens.aspect.id()).show_ui(ui, |ui| {
                for id in hp_cine::Aspect::IDS {
                    if let Some(a) = hp_cine::Aspect::from_id(id) {
                        ui.selectable_value(&mut shot.lens.aspect, a, id);
                    }
                }
            });
            ui.end_row();
            ui.label(t!("cine.near"));
            ui.add(egui::DragValue::new(&mut shot.lens.near).range(0.1..=256.0).speed(0.1));
            ui.end_row();
        });
    });
    let mut add_focus = None;
    egui::CollapsingHeader::new(t!("cine.dof")).default_open(true).show(ui, |ui| {
        let mut on = shot.dof.as_ref().is_some_and(|d| d.enabled);
        if ui.checkbox(&mut on, t!("cine.dof_on")).changed() {
            let d = shot.dof.get_or_insert_with(Default::default);
            d.enabled = on;
        }
        if let Some(d) = shot.dof.as_mut().filter(|d| d.enabled) {
            egui::Grid::new("cine_dof").num_columns(2).show(ui, |ui| {
                ui.label(t!("cine.aperture"));
                ui.add(egui::Slider::new(&mut d.f_stop, 0.7..=22.0).logarithmic(true).prefix("f/"));
                ui.end_row();
                ui.label(t!("cine.focus"));
                ui.add(egui::DragValue::new(&mut d.focus_distance).range(1.0..=65536.0).speed(2.0).suffix(" u"));
                ui.end_row();
                ui.label(t!("cine.autofocus"));
                ui.checkbox(&mut d.autofocus, "");
                ui.end_row();
                ui.label(t!("cine.dof_quality"));
                egui::ComboBox::from_id_salt("cine_ws_dofq").selected_text(d.quality.id()).show_ui(ui, |ui| {
                    for q in hp_cine::dof::DofQuality::ALL {
                        ui.selectable_value(&mut d.quality, q, q.id());
                    }
                });
                ui.end_row();
                ui.label(t!("cine.max_blur"));
                ui.add(egui::DragValue::new(&mut d.max_blur_px).range(1.0..=96.0).suffix(" px"));
                ui.end_row();
            });
            if ui.button(t!("cine.focus_key")).on_hover_text(t!("cine.focus_key_tip")).clicked() {
                add_focus = Some(d.focus_distance);
            }
        }
    });
    if let Some(f) = add_focus {
        // Keep an existing keyframe at the playhead (only its focus changes), else key the camera there.
        match shot.keyframes.iter_mut().find(|k| (k.time - playhead).abs() < 1e-6) {
            Some(k) => k.focus = Some(f),
            None => {
                let k = Keyframe { focus: Some(f), ..shot.sample_key(playhead) };
                hp_cine::timeline::add_key(shot, k);
            }
        }
    }
    egui::CollapsingHeader::new(t!("cine.motion_blur")).default_open(false).show(ui, |ui| {
        let mut on = shot.motion_blur.as_ref().is_some_and(|m| m.enabled);
        if ui.checkbox(&mut on, t!("cine.motion_blur_on")).changed() {
            shot.motion_blur.get_or_insert_with(Default::default).enabled = on;
        }
        if let Some(m) = shot.motion_blur.as_mut().filter(|m| m.enabled) {
            ui.add(egui::Slider::new(&mut m.shutter_angle, 1.0..=360.0).suffix("°").text(t!("cine.shutter")));
            ui.add(egui::Slider::new(&mut m.samples, 2..=32).text(t!("cine.samples")));
        }
    });
    egui::CollapsingHeader::new(t!("cine.keyframe")).default_open(true).show(ui, |ui| {
        let Some(i) = sel_key.filter(|i| *i < shot.keyframes.len()) else {
            ui.small(t!("cine.select_a_key"));
            return;
        };
        ui.horizontal(|ui| {
            if ui.button(t!("cine.key_to_camera")).clicked() {
                let t = shot.keyframes[i].time;
                let old = shot.keyframes[i].clone();
                shot.keyframes[i] = Keyframe { time: t, fov: old.fov, focus: old.focus, roll: old.roll, ..cam_key.clone() };
            }
            if ui.button(t!("cine.look_here")).on_hover_text(t!("cine.look_here_tip")).clicked() {
                shot.keyframes[i].look_at = Some(cam);
                shot.keyframes[i].rotation = None;
            }
        });
        let k = &mut shot.keyframes[i];
        egui::Grid::new("cine_key").num_columns(2).show(ui, |ui| {
            ui.label(t!("cine.time"));
            ui.add(egui::DragValue::new(&mut k.time).range(0.0..=3600.0).speed(0.02).suffix(" s"));
            ui.end_row();
            ui.label(t!("cine.position"));
            ui.horizontal(|ui| {
                for v in [&mut k.position.x, &mut k.position.y, &mut k.position.z] {
                    ui.add(egui::DragValue::new(v).speed(1.0));
                }
            });
            ui.end_row();
            let mut rot = k.rotation.unwrap_or([0.0, 0.0]);
            ui.label(t!("cine.pitch_yaw"));
            ui.horizontal(|ui| {
                let a = ui.add(egui::DragValue::new(&mut rot[0]).range(-89.0..=89.0).speed(0.2)).changed();
                let b = ui.add(egui::DragValue::new(&mut rot[1]).speed(0.5)).changed();
                if a || b {
                    k.rotation = Some(rot);
                }
            });
            ui.end_row();
            opt_value(ui, t!("cine.roll"), &mut k.roll, 0.0, -180.0..=180.0);
            opt_value(ui, t!("cine.fov"), &mut k.fov, 60.0, 5.0..=150.0);
            opt_value(ui, t!("cine.focus"), &mut k.focus, 256.0, 1.0..=65536.0);
        });
    });
    egui::CollapsingHeader::new(t!("cine.look_targets")).default_open(false).show(ui, |ui| {
        let mut remove = None;
        for (i, l) in shot.look.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut l.time).range(0.0..=3600.0).speed(0.02).suffix(" s"));
                for v in [&mut l.point.x, &mut l.point.y, &mut l.point.z] {
                    ui.add(egui::DragValue::new(v).speed(1.0));
                }
                ui.add(egui::DragValue::new(&mut l.blend).range(0.0..=30.0).speed(0.02).prefix("blend "));
                if ui.small_button("✕").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            shot.look.remove(i);
        }
        if ui.button(t!("cine.add_look")).on_hover_text(t!("cine.add_look_tip")).clicked() {
            shot.look.push(hp_cine::LookKey { time: playhead, point: cam, blend: 1.0 });
        }
    });
    egui::CollapsingHeader::new(t!("cine.environment")).default_open(false).show(ui, |ui| {
        ui.small(t!("cine.env_intro"));
        let mut remove = None;
        for (i, e) in shot.env.keys.iter_mut().enumerate() {
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut e.time).range(0.0..=3600.0).speed(0.02).suffix(" s"));
                if ui.small_button("✕").clicked() {
                    remove = Some(i);
                }
            });
            egui::Grid::new(("cine_env", i)).num_columns(2).show(ui, |ui| {
                opt_value(ui, t!("cine.wind_strength"), &mut e.wind_strength, 1.0, 0.0..=16.0);
                opt_value(ui, t!("cine.wind_speed"), &mut e.wind_speed, 1.0, 0.0..=16.0);
                opt_value(ui, t!("cine.wind_dir"), &mut e.wind_dir, 0.0, -360.0..=360.0);
                opt_value(ui, t!("cine.water_speed"), &mut e.water_speed, 1.0, 0.0..=16.0);
                opt_value(ui, t!("cine.fog_density"), &mut e.fog_density, 1.0, 0.0..=16.0);
                ui.label(t!("cine.fog_color"));
                let mut on = e.fog_color.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut on, "").changed() {
                        e.fog_color = on.then_some([150.0, 155.0, 165.0]);
                    }
                    if let Some(c) = e.fog_color.as_mut() {
                        let mut rgb = [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0];
                        if ui.color_edit_button_rgb(&mut rgb).changed() {
                            *c = rgb.map(|v| f64::from(v) * 255.0);
                        }
                    }
                });
                ui.end_row();
            });
        }
        if let Some(i) = remove {
            shot.env.keys.remove(i);
        }
        if ui.button(t!("cine.add_env")).clicked() {
            shot.env.keys.push(hp_cine::env::EnvKey { time: playhead, wind_strength: Some(1.0), ..Default::default() });
            shot.env.sort();
        }
    });
    let changed = *shot != before;
    if changed {
        shot.sort();
        shot.env.sort();
        edit(state, "inspector");
    }
    egui::CollapsingHeader::new(t!("cine.collisions")).default_open(false).show(ui, |ui| {
        ui.small(t!("cine.collisions_intro"));
        ui.horizontal(|ui| {
            if ui.button(t!("cine.check_path")).clicked()
                && let Some(s) = state.runtime.cine.shot().cloned()
            {
                let fps = 24.0;
                let n = (s.duration() * fps).ceil().max(2.0) as usize;
                let samples: Vec<(f64, DVec3)> = (0..=n).map(|i| {
                    let t = s.duration() * i as f64 / n as f64;
                    (t, s.sample(t).pos)
                }).collect();
                let r = scout::check_path(state, &samples, 16.0, true, true);
                WS.with(|w| w.borrow_mut().last_check = Some(r));
            }
            if ui.button(t!("cine.nudge")).on_hover_text(t!("cine.nudge_tip")).clicked()
                && let Some(mut s) = state.runtime.cine.shot().cloned()
            {
                let rep = scout::nudge_shot(state, &mut s, 16.0, true, true, 128.0);
                if let Some(dst) = state.runtime.cine.shot_mut() {
                    *dst = s;
                }
                state.runtime.cine.status = tf!("cine.nudged", rep.moved.len(), rep.still_close.len());
                edit(state, "nudge path");
            }
        });
        WS.with(|w| {
            if let Some(r) = &w.borrow().last_check {
                ui.small(tf!("cine.check_result", r["collisions"], r["too_close"]));
            }
        });
    });
}

impl ShotKeyExt for Shot {
    fn sample_key(&self, t: f64) -> Keyframe {
        let p = self.sample(t);
        let [pitch, yaw, roll] = p.angles();
        // Only key the channels the shot already keys, so the new key does not change how the shot turns.
        let rotated = self.keyframes.iter().any(|k| k.rotation.is_some());
        let rolled = self.keyframes.iter().any(|k| k.roll.is_some());
        Keyframe {
            time: t,
            position: p.pos,
            rotation: rotated.then_some([pitch, yaw]),
            roll: rolled.then_some(roll),
            ..Keyframe::default()
        }
    }
}

/// A keyframe at time `t` holding the shot's camera there (used for channel keys like focus).
pub(crate) trait ShotKeyExt {
    fn sample_key(&self, t: f64) -> Keyframe;
}

fn opt_value(ui: &mut egui::Ui, label: &str, v: &mut Option<f64>, default: f64, range: std::ops::RangeInclusive<f64>) {
    ui.label(label);
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui.checkbox(&mut on, "").changed() {
            *v = on.then_some(default);
        }
        if let Some(x) = v.as_mut() {
            ui.add(egui::DragValue::new(x).range(range).speed(0.1));
        }
    });
    ui.end_row();
}

// ---- timeline ----

fn x_of(t: f64, r: Rect, tv: &hp_cine::timeline::TimelineView) -> f32 {
    let w = f64::from(r.width() - LABEL_W).max(1.0);
    r.left() + LABEL_W + ((t - tv.start) / (tv.end - tv.start).max(1e-6) * w) as f32
}

fn t_of(x: f32, r: Rect, tv: &hp_cine::timeline::TimelineView) -> f64 {
    let w = f64::from(r.width() - LABEL_W).max(1.0);
    tv.start + f64::from(x - r.left() - LABEL_W) / w * (tv.end - tv.start)
}

fn timeline(ui: &mut egui::Ui, state: &mut AppState) {
    let now = state.frame.time;
    ui.horizontal(|ui| {
        ui.strong(t!("cine.timeline"));
        if ui.small_button(t!("cine.fit")).clicked() {
            fit_timeline(state);
        }
        if ui.small_button(t!("cine.add_key_here")).on_hover_text(t!("cine.add_key_here_tip")).clicked() {
            let t = state.runtime.cine.snap(state.runtime.cine.playhead);
            // A key on the path at the playhead (edit it after), or at the editor camera for an empty shot.
            let k = match state.runtime.cine.shot().filter(|s| !s.keyframes.is_empty()) {
                Some(s) => s.sample_key(t),
                None => super::key_from_camera(state, t),
            };
            if let Some(s) = state.runtime.cine.shot_mut() {
                let i = hp_cine::timeline::add_key(s, k);
                state.runtime.cine.selected_keys = vec![i];
            }
            edit(state, "add keyframe");
        }
        let n = state.runtime.cine.selected_keys.len();
        if ui.add_enabled(n > 0, egui::Button::new(t!("cine.delete_keys")).small()).clicked() {
            delete_selected(state);
        }
        if ui.small_button(t!("cine.add_marker")).clicked() {
            let t = state.runtime.cine.shot_start() + state.runtime.cine.playhead;
            if let Some(m) = state.runtime.cine.project.as_mut().and_then(|p| p.music.as_mut()) {
                m.markers.push(hp_cine::music::Marker { time: t + m.offset, label: String::new(), kind: "cue".into() });
                m.sort();
            }
            edit(state, "add marker");
        }
        if ui.small_button(t!("cine.fit_cuts")).on_hover_text(t!("cine.fit_cuts_tip")).clicked() {
            let rt = &mut state.runtime.cine;
            let tol = rt.timeline.snap_tolerance.max(0.25);
            if let Some(p) = rt.project.as_mut() {
                let marks = p.music.as_ref().map(|m| m.marker_times()).unwrap_or_default();
                let moved = hp_cine::timeline::fit_cuts_to_markers(p, &marks, tol);
                rt.status = tf!("cine.cuts_fitted", moved.len());
            }
            edit(state, "fit cuts to markers");
        }
    });
    let avail = ui.available_rect_before_wrap();
    let (resp, painter) = ui.allocate_painter(avail.size(), Sense::click_and_drag());
    let r = resp.rect;
    painter.rect_filled(r, 0.0, Color32::from_gray(20));
    let Some(shot) = state.runtime.cine.shot().cloned() else { return };
    // Zoom (Ctrl + wheel) and pan (wheel).
    if resp.hovered() {
        let (scroll, zoom, mods) = ui.ctx().input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
        let tv = &mut state.runtime.cine.timeline;
        let span = tv.end - tv.start;
        if (zoom - 1.0).abs() > 1e-3 || (mods.ctrl && scroll.y.abs() > 0.0) {
            let f = if (zoom - 1.0).abs() > 1e-3 { 1.0 / f64::from(zoom) } else { (1.0 - f64::from(scroll.y) * 0.002).clamp(0.5, 2.0) };
            let at = resp.hover_pos().map_or(tv.start + span * 0.5, |p| t_of(p.x, r, tv));
            tv.start = at - (at - tv.start) * f;
            tv.end = at + (tv.end - at) * f;
        } else if scroll.x.abs() + scroll.y.abs() > 0.0 {
            let d = -f64::from(scroll.x + scroll.y) / f64::from(r.width()) * span;
            tv.start += d;
            tv.end += d;
        }
    }
    let tv = state.runtime.cine.timeline.clone();
    let fps = state.runtime.cine.project.as_ref().map_or(24, |p| p.render.fps);
    // Sequence strip and ruler.
    let strip = Rect::from_min_size(r.min, vec2(r.width(), 16.0));
    let starts = state.runtime.cine.project.as_ref().map(hp_cine::timeline::sequence_starts).unwrap_or_default();
    let total = starts.last().and_then(|(id, s)| state.runtime.cine.project.as_ref().and_then(|p| p.shot(id)).map(|x| s + x.duration())).unwrap_or(1.0).max(1e-3);
    let sw = strip.width() - LABEL_W;
    painter.text(strip.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, t!("cine.sequence"), FontId::proportional(11.0), Color32::GRAY);
    for (i, (id, s)) in starts.iter().enumerate() {
        let d = state.runtime.cine.project.as_ref().and_then(|p| p.shot(id)).map_or(0.0, Shot::duration);
        let x0 = strip.left() + LABEL_W + (s / total) as f32 * sw;
        let x1 = strip.left() + LABEL_W + ((s + d) / total) as f32 * sw;
        let b = Rect::from_min_max(pos2(x0, strip.top() + 1.0), pos2(x1 - 1.0, strip.bottom() - 1.0));
        let sel = Some(id.as_str()) == state.runtime.cine.selected.as_deref();
        painter.rect_filled(b, 2.0, if sel { dc::CINE_SHOT_SELECTED } else if i % 2 == 0 { Color32::from_gray(60) } else { Color32::from_gray(75) });
        painter.text(b.center(), Align2::CENTER_CENTER, id, FontId::proportional(10.0), Color32::WHITE);
        if ui.interact(b, ui.scope_id().with(("cine_strip", i)), Sense::click()).clicked() {
            select_shot(state, id);
        }
    }
    let ruler = Rect::from_min_size(r.min + vec2(0.0, 17.0), vec2(r.width(), 18.0));
    painter.rect_filled(ruler, 0.0, Color32::from_gray(32));
    let span = tv.end - tv.start;
    let step = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0].into_iter().find(|s| span / s < 14.0).unwrap_or(60.0);
    let mut tk = (tv.start / step).ceil() * step;
    while tk <= tv.end {
        let x = x_of(tk, r, &tv);
        painter.line_segment([pos2(x, ruler.bottom() - 6.0), pos2(x, ruler.bottom())], Stroke::new(1.0, Color32::GRAY));
        painter.text(pos2(x + 2.0, ruler.top() + 1.0), Align2::LEFT_TOP, format!("{tk:.2}"), FontId::monospace(10.0), Color32::GRAY);
        tk += step;
    }
    // Shot end.
    let xe = x_of(shot.duration(), r, &tv);
    painter.line_segment([pos2(xe, ruler.bottom()), pos2(xe, r.bottom())], Stroke::new(1.0, dc::CINE_SHOT_END));
    // Tracks.
    let tracks = Track::ALL;
    let mut drag_started: Option<(Vec<usize>, f64, bool)> = None;
    let mut clicked_key: Option<(usize, bool, bool)> = None;
    let sel = state.runtime.cine.selected_keys.clone();
    let start = state.runtime.cine.shot_start();
    for (row, track) in tracks.iter().enumerate() {
        let y0 = ruler.bottom() + 2.0 + row as f32 * ROW_H;
        let h = if *track == Track::Music { (r.bottom() - y0).max(ROW_H) } else { ROW_H };
        let tr = Rect::from_min_size(pos2(r.left(), y0), vec2(r.width(), h - 2.0));
        painter.rect_filled(tr, 0.0, if row % 2 == 0 { Color32::from_gray(26) } else { Color32::from_gray(30) });
        painter.text(tr.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, t!(track_label(*track)), FontId::proportional(12.0), Color32::from_gray(200));
        let cy = tr.center().y;
        match track {
            Track::Music => music_track(ui, &painter, state, tr, &tv, start),
            Track::Environment => {
                for (i, e) in shot.env.keys.iter().enumerate() {
                    let p = pos2(x_of(e.time, r, &tv), cy);
                    diamond(&painter, p, dc::CINE_ENV, false);
                    let ir = ui.interact(Rect::from_center_size(p, vec2(12.0, 12.0)), ui.scope_id().with(("cine_env_key", i)), Sense::click_and_drag());
                    if ir.drag_started() {
                        drag_started = Some((vec![i], t_of(ir.interact_pointer_pos().map_or(p.x, |q| q.x), r, &tv), true));
                    }
                }
            }
            _ => {
                for (i, k) in shot.keyframes.iter().enumerate() {
                    if !track.keyed(k) {
                        continue;
                    }
                    let p = pos2(x_of(k.time, r, &tv), cy);
                    let is_sel = sel.contains(&i);
                    diamond(&painter, p, track_color(*track), is_sel);
                    let ir = ui.interact(Rect::from_center_size(p, vec2(12.0, 12.0)), ui.scope_id().with(("cine_tl_key", row, i)), Sense::click_and_drag());
                    if ir.clicked() {
                        clicked_key = Some((i, ui.ctx().input(|x| x.modifiers.shift || x.modifiers.ctrl), false));
                    }
                    if ir.drag_started() {
                        let keys = if is_sel { sel.clone() } else { vec![i] };
                        drag_started = Some((keys, t_of(ir.interact_pointer_pos().map_or(p.x, |q| q.x), r, &tv), false));
                    }
                }
            }
        }
    }
    if let Some((i, add, _)) = clicked_key {
        let rt = &mut state.runtime.cine;
        if add {
            if let Some(pos) = rt.selected_keys.iter().position(|x| *x == i) {
                rt.selected_keys.remove(pos);
            } else {
                rt.selected_keys.push(i);
            }
        } else {
            rt.selected_keys = vec![i];
        }
        rt.selected_key = Some(i);
    }
    // Key drags (time only, snapped).
    if let Some((keys, t0, env)) = drag_started {
        if !env {
            state.runtime.cine.selected_keys = keys.clone();
        }
        WS.with(|w| w.borrow_mut().drag = Some(Drag { shot: shot.clone(), keys, t0, env }));
    }
    let pointer = ui.ctx().input(|i| (i.pointer.interact_pos(), i.pointer.any_down()));
    let drag = WS.with(|w| w.borrow().drag.as_ref().map(|d| (d.shot.clone(), d.keys.clone(), d.t0, d.env)));
    if let Some((orig, keys, t0, env)) = drag {
        if let (Some(p), true) = pointer {
            let dt = t_of(p.x, r, &tv) - t0;
            let mut s = orig.clone();
            let rt = &state.runtime.cine;
            let snap = |t: f64| rt.snap(t);
            if env {
                for i in &keys {
                    if let Some(e) = s.env.keys.get_mut(*i) {
                        e.time = snap((e.time + dt).max(0.0));
                    }
                }
                s.env.sort();
                if let Some(dst) = state.runtime.cine.shot_mut() {
                    *dst = s;
                }
            } else {
                let new = hp_cine::timeline::move_keys(&mut s, &keys, dt, &snap, 1.0 / f64::from(fps.max(1)));
                let rt = &mut state.runtime.cine;
                if let Some(dst) = rt.shot_mut() {
                    *dst = s;
                }
                rt.selected_keys = new;
            }
            edit(state, "move keys");
        } else {
            WS.with(|w| w.borrow_mut().drag = None);
        }
    }
    // Scrub: click or drag on the ruler / empty timeline.
    let on_keys = WS.with(|w| w.borrow().drag.is_some() || w.borrow().marker_drag.is_some());
    if !on_keys
        && (resp.dragged() || resp.clicked())
        && let Some(p) = resp.interact_pointer_pos()
        && p.x > r.left() + LABEL_W
    {
        let t = t_of(p.x, r, &tv).clamp(0.0, shot.duration());
        let rt = &mut state.runtime.cine;
        rt.playhead = rt.snap(t).min(shot.duration());
        if rt.playing.is_some() {
            rt.playing = Some(hp_app::cinematic::Playback { started: now, from: rt.playhead, looping: rt.timeline.looping });
            let seq = rt.shot_start() + rt.playhead;
            produce::music_sync(state, Some(seq));
        }
        if resp.clicked() && !ui.ctx().input(|i| i.modifiers.shift) {
            state.runtime.cine.selected_keys.clear();
        }
    }
    // Playhead.
    let xp = x_of(state.runtime.cine.playhead, r, &tv);
    painter.line_segment([pos2(xp, ruler.top()), pos2(xp, r.bottom())], Stroke::new(2.0, dc::CINE_CAMERA));
    // Keys: Delete removes the selected keys, Space plays, K adds a key at the playhead.
    let typing = ui.ctx().memory(|m| m.focused().is_some());
    if resp.hovered() && !typing {
        let (del, space) = ui.ctx().input(|i| (i.key_pressed(egui::Key::Delete), i.key_pressed(egui::Key::Space)));
        if del {
            delete_selected(state);
        }
        if space {
            toggle_play(state, now);
        }
    }
}

fn track_label(t: Track) -> &'static str {
    match t {
        Track::Position => "cine.track_position",
        Track::Rotation => "cine.track_rotation",
        Track::Fov => "cine.track_fov",
        Track::Focus => "cine.track_focus",
        Track::Environment => "cine.track_environment",
        Track::Music => "cine.track_music",
    }
}

fn track_color(t: Track) -> Color32 {
    match t {
        Track::Position => dc::CINE_POSITION,
        Track::Rotation => dc::CINE_ROTATION,
        Track::Fov => dc::CINE_FOV,
        Track::Focus => dc::CINE_FOCUS,
        _ => Color32::WHITE,
    }
}

fn diamond(p: &egui::Painter, c: Pos2, color: Color32, selected: bool) {
    let d = DIAMOND;
    let pts = vec![c + vec2(0.0, -d), c + vec2(d, 0.0), c + vec2(0.0, d), c + vec2(-d, 0.0)];
    p.add(egui::Shape::convex_polygon(pts, color, Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { Color32::WHITE } else { Color32::BLACK })));
}

fn music_track(ui: &mut egui::Ui, painter: &egui::Painter, state: &mut AppState, tr: Rect, tv: &hp_cine::timeline::TimelineView, start: f64) {
    let Some(m) = state.runtime.cine.project.as_ref().and_then(|p| p.music.clone()) else {
        painter.text(tr.center(), Align2::CENTER_CENTER, t!("cine.no_music"), FontId::proportional(11.0), Color32::GRAY);
        return;
    };
    let x0 = tr.left() + LABEL_W;
    let cols = (tr.width() - LABEL_W).max(1.0) as usize;
    if let Some(peaks) = produce::peaks(state) {
        let a = m.offset + start + tv.start;
        let b = m.offset + start + tv.end;
        let mid = tr.center().y;
        let half = tr.height() * 0.45;
        for (i, (lo, hi)) in peaks.range(a, b, cols).into_iter().enumerate() {
            let x = x0 + i as f32;
            painter.line_segment([pos2(x, mid - hi * half), pos2(x, mid - lo * half)], Stroke::new(1.0, dc::CINE_WAVE));
        }
    }
    let now_drag = WS.with(|w| w.borrow().marker_drag);
    for (i, mk) in m.markers.iter().enumerate() {
        let local = mk.time - m.offset - start;
        let x = x_of(local, tr, tv);
        if x < x0 || x > tr.right() {
            continue;
        }
        let col = if mk.kind == "onset" || mk.kind == "beat" { Color32::WHITE } else { dc::CINE_CUE };
        painter.line_segment([pos2(x, tr.top()), pos2(x, tr.bottom())], Stroke::new(1.0, col.gamma_multiply(0.7)));
        if !mk.label.is_empty() {
            painter.text(pos2(x + 2.0, tr.top() + 2.0), Align2::LEFT_TOP, &mk.label, FontId::proportional(10.0), col);
        }
        let ir = ui.interact(Rect::from_min_max(pos2(x - 3.0, tr.top()), pos2(x + 3.0, tr.bottom())), ui.scope_id().with(("cine_marker", i)), Sense::click_and_drag());
        if ir.drag_started() {
            WS.with(|w| w.borrow_mut().marker_drag = Some((i, mk.time, t_of(ir.interact_pointer_pos().map_or(x, |p| p.x), tr, tv))));
        }
        if ir.secondary_clicked() {
            if let Some(mm) = state.runtime.cine.project.as_mut().and_then(|p| p.music.as_mut()) {
                if i < mm.markers.len() {
                    mm.markers.remove(i);
                }
            }
            edit(state, "delete marker");
        }
    }
    if let Some((i, orig, t0)) = now_drag {
        let (pos, down) = ui.ctx().input(|x| (x.pointer.interact_pos(), x.pointer.any_down()));
        match (pos, down) {
            (Some(p), true) => {
                let dt = t_of(p.x, tr, tv) - t0;
                let fps = f64::from(state.runtime.cine.project.as_ref().map_or(24, |p| p.render.fps));
                if let Some(mm) = state.runtime.cine.project.as_mut().and_then(|p| p.music.as_mut())
                    && let Some(mk) = mm.markers.get_mut(i)
                {
                    mk.time = (((orig + dt) * fps).round() / fps).max(0.0);
                }
                edit(state, "move marker");
            }
            _ => {
                if let Some(mm) = state.runtime.cine.project.as_mut().and_then(|p| p.music.as_mut()) {
                    mm.sort();
                }
                WS.with(|w| w.borrow_mut().marker_drag = None);
            }
        }
    }
}

/// Deletes the selected keyframes of the selected shot.
pub(crate) fn delete_selected(state: &mut AppState) {
    let keys = std::mem::take(&mut state.runtime.cine.selected_keys);
    if let Some(s) = state.runtime.cine.shot_mut() {
        hp_cine::timeline::delete_keys(s, &keys);
    }
    state.runtime.cine.fix_selection();
    edit(state, "delete keys");
}

// ---- render queue ----

fn render_queue(ui: &mut egui::Ui, state: &mut AppState) {
    ui.strong(t!("cine.render_queue"));
    ui.horizontal_wrapped(|ui| {
        let sel = state.runtime.cine.selected.clone();
        if ui.add_enabled(sel.is_some(), egui::Button::new(t!("cine.render_shot"))).clicked()
            && let Some(id) = sel
            && let Err(e) = jobs::submit(state, std::slice::from_ref(&id), &id, None, None, true, None)
        {
            state.runtime.cine.status = e;
        }
        if ui.button(t!("cine.render_each")).on_hover_text(t!("cine.render_each_tip")).clicked() {
            let ids: Vec<String> = state.runtime.cine.project.as_ref().map(|p| p.ordered().iter().map(|s| s.id.clone()).collect()).unwrap_or_default();
            for id in ids {
                if let Err(e) = jobs::submit(state, std::slice::from_ref(&id), &id, None, None, true, None) {
                    state.runtime.cine.status = e;
                    break;
                }
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui.button(t!("cine.export_sequence")).on_hover_text(t!("cine.export_sequence_tip")).clicked() {
            state.runtime.cine.status = match produce::export_sequence(state, true) {
                Ok(p) => tf!("cine.written", p.display()),
                Err(e) => e,
            };
        }
        if ui.button(t!("cine.storyboard")).clicked() {
            state.runtime.cine.status = match produce::export_storyboard(state, 480, None) {
                Ok(p) => tf!("cine.written", p.display()),
                Err(e) => e,
            };
        }
        if ui.button(t!("cine.manifest")).clicked() {
            state.runtime.cine.status = match produce::export_manifest(state, None) {
                Ok((p, _)) => tf!("cine.written", p.display()),
                Err(e) => e,
            };
        }
        if ui.button(t!("cine.export_ingame")).on_hover_text(t!("cine.export_ingame_tip")).clicked() {
            state.runtime.cine.status = match export_ingame_default(state) {
                Ok(p) => tf!("cine.written", p),
                Err(e) => e,
            };
        }
        if ui.button(t!("cine.import_ingame")).on_hover_text(t!("cine.import_ingame_tip")).clicked() {
            state.runtime.cine.status = match jobs::project_dir(state).map(|d| d.join("ingame").join("export.json")) {
                Some(p) => match super::ingame::import(state, &p, None, None, true) {
                    Ok(v) => tf!("cine.imported_ingame", v["takes"].as_array().map_or(0, Vec::len)),
                    Err(e) => e,
                },
                None => t!("cine.save_first").to_string(),
            };
        }
    });
    ui.separator();
    let mut cancel = None;
    let mut resume = None;
    let mut open_dir = None;
    for j in state.runtime.cine.queue.jobs.iter().rev().take(16) {
        ui.horizontal(|ui| {
            ui.add(egui::ProgressBar::new(j.progress() as f32).desired_width(90.0).text(format!("{}/{}", j.next_frame, j.total_frames)));
            ui.label(format!("{} {} ({})", j.id, j.take, j.status.id()));
            if j.status.active() && ui.small_button(t!("cine.cancel")).clicked() {
                cancel = Some(j.id.clone());
            }
            if matches!(j.status, hp_cine::queue::JobStatus::Cancelled | hp_cine::queue::JobStatus::Failed(_)) && ui.small_button(t!("cine.resume")).clicked() {
                resume = Some(j.id.clone());
            }
            if ui.small_button("📂").on_hover_text(t!("cine.open_output")).clicked() {
                open_dir = Some(j.out_dir.clone());
            }
        });
    }
    if let Some(id) = cancel {
        let _ = state.runtime.cine.queue.cancel(&id);
    }
    if let Some(id) = resume {
        match state.runtime.cine.queue.resume(&id) {
            Ok(_) => render::begin(state),
            Err(e) => state.runtime.cine.status = e,
        }
    }
    if let Some(d) = open_dir {
        let _ = std::process::Command::new(if cfg!(windows) { "explorer" } else { "xdg-open" }).arg(d).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_shots() -> AppState {
        let mut s = hp_app::testing::test_state();
        let mut p = hp_cine::CineProject::default();
        for id in ["a", "b", "c"] {
            let mut sh = Shot::new(id, id);
            sh.keyframes = vec![Keyframe::default(), Keyframe { time: 2.0, position: DVec3::X * 100.0, ..Default::default() }];
            p.shots.push(sh);
        }
        s.runtime.cine.project = Some(p);
        s.runtime.cine.selected = Some("a".into());
        s.runtime.cine.reset_history();
        s
    }

    #[test]
    fn reorder_duplicate_and_undo() {
        let mut s = state_with_shots();
        reorder(&mut s, "c", 0);
        s.runtime.cine.commit_history(false);
        let order = |s: &AppState| s.runtime.cine.project.as_ref().unwrap().ordered().iter().map(|x| x.id.clone()).collect::<Vec<_>>();
        assert_eq!(order(&s), ["c", "a", "b"]);
        let new = duplicate(&mut s, "a").unwrap();
        s.runtime.cine.commit_history(false);
        assert_eq!(order(&s), ["c", "a", new.as_str(), "b"]);
        assert_eq!(s.runtime.cine.undo().as_deref(), Some("duplicate shot"));
        assert_eq!(order(&s), ["c", "a", "b"]);
        assert_eq!(s.runtime.cine.undo().as_deref(), Some("reorder shots"));
        assert_eq!(order(&s), ["a", "b", "c"]);
        assert!(s.runtime.cine.redo().is_some());
        assert_eq!(order(&s), ["c", "a", "b"]);
        // The map's undo is untouched.
        assert!(!s.doc.can_undo());
    }

    #[test]
    fn delete_keys_and_workspace_toggle() {
        let mut s = state_with_shots();
        s.runtime.cine.selected_keys = vec![1];
        delete_selected(&mut s);
        assert_eq!(s.runtime.cine.shot().unwrap().keyframes.len(), 1);
        s.runtime.cine.commit_history(false);
        s.runtime.cine.undo();
        assert_eq!(s.runtime.cine.shot().unwrap().keyframes.len(), 2);
        assert!(open(&mut s, Some(true)));
        assert!(s.runtime.cine.workspace && s.runtime.cine.preview_size > 0);
        assert!(!open(&mut s, None));
        let k = s.runtime.cine.shot().unwrap().sample_key(1.0);
        assert!((k.position.x - 50.0).abs() < 1e-6);
    }
}

/// "Export to game" with the project's render settings: the selected shot, else the whole sequence.
fn export_ingame_default(state: &AppState) -> Result<String, String> {
    let p = state.runtime.cine.project.as_ref().ok_or("no cinematic project is open")?;
    let name: String = p.name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).take(40).collect();
    let o = hp_cine::ingame::ExportOptions {
        fps: p.render.fps.min(66),
        width: p.render.width,
        height: p.render.height,
        name: if name.is_empty() { "cine".into() } else { name },
        ..Default::default()
    };
    let v = super::ingame::export(state, &[], o, None)?;
    Ok(v["run_plan"].as_str().unwrap_or_default().to_owned())
}
