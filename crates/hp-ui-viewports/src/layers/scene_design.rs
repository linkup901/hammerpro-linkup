//! CSEET Sequence Preview: what the editor views draw while a scene is designed: distance rings with handles, view
//! cones, the test player, and the moment of the Scene timeline.

use egui::{Align2, Color32};
use glam::DVec3;
use hp_app::i18n::TrTable;
use hp_app::runtime::{RangeHandle, SceneNpc, SceneReport, TestPlayer};
use hp_app::view::ViewInfo;
use hp_app::{AppState, t, tf};
use hp_render::{Overlay, OverlayLine, OverlayPoint};

use super::OverlayLayer;
use super::scene::{GUESS, LIFT, RING, ROUTE, SEEN, UNSEEN, arc, cone, dotted, f, focus};
use crate::design;
use crate::paint::{self, Pill};

pub(crate) const TR: TrTable = &[
    ("viewport.design.keys", "PgUp/PgDn distance of the nearest condition (Shift: all alike) - P keep it in the map", "PgUp/PgDn distance de la condition la plus proche (Maj : toutes les mêmes) - P la garder dans la carte"),
    ("viewport.design.ghost_first", "{0}: {1}, first frame", "{0} : {1}, première image"),
    ("viewport.design.ghost_last", "{0}: {1}, last frame", "{0} : {1}, dernière image"),
    ("viewport.design.ghost_stands", "{0}: stands here", "{0} : se tient ici"),
    ("viewport.design.ghost_unknown", "{0}: the model has no sequence {1}", "{0} : le modèle n'a pas de séquence {1}"),
    ("viewport.design.sees", "sees {0} units far, {1} degrees to each side", "voit à {0} unités, {1} degrés de chaque côté"),
    ("viewport.design.beyond", "{0}: farther than {1}", "{0} : plus loin que {1}"),
    ("viewport.design.was", "{0}: {1} (map: {2})", "{0} : {1} (carte : {2})"),
    ("viewport.design.no_actor", "{0}: the map has no NPC named {1}", "{0} : la carte n'a pas de PNJ nommé {1}"),
    ("viewport.design.player", "Test player (click: crouch)", "Joueur de test (clic : accroupi)"),
    ("viewport.design.player_crouched", "Test player, crouched (click: stand)", "Joueur de test accroupi (clic : debout)"),
    ("viewport.design.no_conditions", "no ai_script_conditions to test", "aucun ai_script_conditions à tester"),
    ("viewport.design.more", "{0} more", "{0} de plus"),
    ("viewport.design.here", "Test player here", "Joueur de test ici"),
    ("viewport.design.remove", "Remove the test player", "Retirer le joueur de test"),
    ("viewport.design.kept", "goes into the map when you leave (P: no)", "ira dans la carte quand vous partez (P : non)"),
    ("viewport.design.not_kept", "P keeps it in the map", "P la garde dans la carte"),
    ("viewport.design.written", "{0} distances written into the map (Ctrl+Z takes them back): {1}", "{0} distances écrites dans la carte (Ctrl+Z les annule) : {1}"),
    ("viewport.design.dropped", "Distances tried and not kept: {0}", "Distances essayées et non gardées : {0}"),
];

/// An NPC while there is no player to see.
const NEUTRAL: [f32; 3] = [0.85, 0.85, 0.85];
const HOT: [f32; 3] = [1.0, 0.85, 0.25];
const PLAYER: [f32; 4] = [0.35, 0.75, 1.0, 1.0];
/// Conditions the test player tells about.
const VERDICTS: usize = 8;

pub fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(Design)]
}

/// What the views show, unless the player view runs a scene.
fn shown(state: &AppState) -> Option<&SceneReport> {
    let d = &state.runtime.scene_design;
    if state.runtime.lab.player.active || !state.settings.overlays.npc_ranges {
        return None;
    }
    let own = !d.report.npcs.is_empty() || !d.report.rings.is_empty() || !d.report.notes.is_empty();
    let frame = d.frame.as_ref().filter(|_| !own).map(|f| &*f.report);
    Some(frame.unwrap_or(&d.report))
}

/// The NPC whose view cone is drawn in full, by the rule of the player view.
fn full(scene: &SceneReport, view: &ViewInfo) -> Option<usize> {
    let shown: Vec<SceneNpc> = scene.npcs.iter().filter(|n| !n.quiet).cloned().collect();
    let id = shown.get(focus(&shown, view)?)?.id;
    scene.npcs.iter().position(|n| n.id == id)
}

fn test_player(out: &mut Overlay, p: &TestPlayer) {
    let [r, g, b, a] = PLAYER;
    let (w, h) = (crate::player::HALF_WIDTH, design::player_height(p));
    crate::overlay::box_lines_on_top(out, p.feet - DVec3::new(w, w, 0.0), p.feet + DVec3::new(w, w, h), [r, g, b, a]);
    let (s, c) = p.yaw.to_radians().sin_cos();
    let tip = p.feet + DVec3::new(c, s, 0.0) * design::TURN_ARM + DVec3::Z * LIFT;
    out.lines_on_top.push(OverlayLine { a: f(p.feet + DVec3::Z * LIFT), b: f(tip), color: PLAYER });
}

struct Design;

impl OverlayLayer for Design {
    fn name(&self) -> &'static str {
        "scene_design"
    }

    fn add(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        let Some(scene) = shown(state) else { return };
        let player = state.runtime.scene_design.player;
        let full = full(scene, view);
        for (i, npc) in scene.npcs.iter().enumerate() {
            if !npc.quiet && npc.distance > 0.0 {
                cone(out, npc, full == Some(i));
            }
            let color = if npc.seen { SEEN } else { UNSEEN };
            let [r, g, b] = if npc.sight.is_empty() { NEUTRAL } else { color };
            out.points.push(OverlayPoint { pos: f(npc.eye + DVec3::Z * 14.0), color: [r, g, b, 1.0], size_px: if full == Some(i) { 12.0 } else { 7.0 } });
            if let Some(at) = npc.blocked.filter(|_| player.is_some() || full == Some(i)) {
                out.lines_on_top.push(OverlayLine { a: f(npc.eye), b: f(at), color: [r, g, b, 0.8] });
                out.points.push(OverlayPoint { pos: f(at), color: [r, g, b, 1.0], size_px: 8.0 });
            } else if let Some(p) = player.filter(|_| npc.seen) {
                out.lines_on_top.push(OverlayLine { a: f(npc.eye), b: f(design::player_eyes(&p)), color: [r, g, b, 0.6] });
            }
            for pair in npc.ahead.windows(2) {
                dotted(out, pair[0], pair[1], if npc.guess { GUESS } else { ROUTE });
            }
        }
        for ring in &scene.rings {
            let hot = state.runtime.scene_design.hot == Some(RangeHandle::of(ring));
            let [r, g, b] = if hot { HOT } else if ring.passed { SEEN } else { RING };
            arc(out, ring.center, ring.radius, 0.0, 360.0, [r, g, b, 1.0]);
        }
        if let Some(p) = player {
            test_player(out, &p);
        }
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let bottom = view.rect.center_bottom() - egui::vec2(0.0, 12.0);
        let color = Color32::from_rgb(255, 225, 150);
        if state.runtime.lab.player.active {
            // Above the notes of the running scene.
            if let Some(text) = design::tuned_note(state).filter(|_| !view.is_2d()) {
                paint::text_pill(painter, bottom - egui::vec2(0.0, 44.0), Align2::CENTER_BOTTOM, text, color);
            }
            return;
        }
        let Some(scene) = shown(state) else { return };
        let lines = scene.notes.clone();
        if !lines.is_empty() {
            paint::text_pill(painter, bottom, Align2::CENTER_BOTTOM, lines.join("\n"), color);
        }
        let mut pills: Vec<Pill> = Vec::new();
        let mut pill = |at: DVec3, text: String, color| {
            if let Some(at) = view.world_to_screen(at) {
                pills.push(Pill { at, text, color });
            }
        };
        // Far out, a squad is a dot and its labels would only cover the map.
        let far = view.is_2d() && view.cam2d.zoom < 0.12;
        let full = full(scene, view);
        for (i, npc) in scene.npcs.iter().enumerate().filter(|_| !far) {
            let mut color = if npc.seen { Color32::from_rgb(120, 245, 140) } else { Color32::from_rgb(250, 130, 115) };
            if npc.sight.is_empty() {
                color = Color32::from_rgb(225, 225, 225);
            }
            if npc.light_wrong {
                color = Color32::from_rgb(255, 200, 90);
            }
            let text = if full == Some(i) {
                let mut text = format!("{}: {}\n{}", npc.name, npc.doing, npc.sight).trim_end().to_owned();
                if !npc.light.is_empty() {
                    text = format!("{text}\n{}{}", if npc.light_wrong { "! " } else { "" }, npc.light);
                }
                text
            } else if npc.quiet && !npc.sight.is_empty() {
                format!("{}: {}", npc.name, npc.sight)
            } else {
                npc.name.clone()
            };
            pill(npc.eye + DVec3::Z * 20.0, text, color);
        }
        let ring_color = Color32::from_rgb(200, 175, 255);
        for (i, ring) in scene.rings.iter().enumerate().filter(|_| !far) {
            if let Some((at, _)) = design::ring_handle(view, ring, i, scene.rings.len()) {
                let color = if ring.passed { Color32::from_rgb(120, 245, 140) } else { ring_color };
                pill(at, ring.text.clone(), color);
            }
        }
        if let Some((at, text)) = state.runtime.scene_design.ghost.as_ref().filter(|_| !far) {
            pill(*at + DVec3::Z * 80.0, text.clone(), Color32::from_rgb(225, 225, 225));
        }
        if let Some(p) = state.runtime.scene_design.player.filter(|_| !far) {
            let d = &state.runtime.scene_design;
            let title = if p.crouched { t!("viewport.design.player_crouched") } else { t!("viewport.design.player") };
            let mut lines = vec![title.to_owned()];
            let said = d.verdicts.iter().take(VERDICTS).map(|v| format!("{} {}", if v.passed { '+' } else { '-' }, v.text));
            lines.extend(said);
            if d.verdicts.len() > VERDICTS {
                lines.push(tf!("viewport.design.more", d.verdicts.len() - VERDICTS));
            }
            if d.verdicts.is_empty() {
                lines.push(t!("viewport.design.no_conditions").to_owned());
            }
            let fires = d.verdicts.iter().any(|v| v.passed);
            let color = if fires { Color32::from_rgb(120, 245, 140) } else { Color32::from_rgb(170, 225, 255) };
            pill(p.feet + DVec3::Z * (design::player_height(&p) + 8.0), lines.join("\n"), color);
        }
        for p in &mut pills {
            p.at.y -= 10.0;
        }
        paint::pills(painter, design::label_area(view), pills);
    }

    fn paint_top(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let Some(scene) = shown(state) else { return };
        let d = &state.runtime.scene_design;
        // The rings of a simulated moment are only shown.
        if std::ptr::eq(scene, &*d.report) {
            for (i, ring) in scene.rings.iter().enumerate() {
                if let Some((_, at)) = design::ring_handle(view, ring, i, scene.rings.len()) {
                    paint::handle(painter, at, Color32::from_rgb(170, 130, 255), d.hot == Some(RangeHandle::of(ring)));
                }
            }
        }
        if let Some(p) = d.player {
            let (s, c) = p.yaw.to_radians().sin_cos();
            let turn = p.feet + DVec3::new(c, s, 0.0) * design::TURN_ARM;
            let color = Color32::from_rgb(60, 170, 235);
            for (at, handle) in [(turn, RangeHandle::PlayerTurn), (p.feet, RangeHandle::Player)] {
                if let Some(at) = view.world_to_screen(at) {
                    paint::handle(painter, at, color, d.hot == Some(handle));
                }
            }
        }
    }
}
