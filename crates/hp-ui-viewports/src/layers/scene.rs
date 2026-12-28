//! CSEET Sequence Preview: view cones, distances and routes of the running scene, in the player view.

use egui::{Align2, Color32};
use glam::DVec3;
use hp_app::{AppState, t, tf};
use hp_app::i18n::TrTable;
use hp_app::runtime::{RangeHandle, SceneNpc, SceneReport, TestPlayer};
use hp_app::view::ViewInfo;
use hp_render::{Overlay, OverlayLine, OverlayPoint, OverlayTri};

use super::OverlayLayer;
use crate::design;
use crate::paint::{self, Pill};

pub(crate) const TR: TrTable = &[
    ("viewport.scene.seen", "seen at {0}", "vu à {0}"),
    ("viewport.scene.too_far", "too far: {0} of {1}", "trop loin : {0} sur {1}"),
    ("viewport.scene.too_high", "too high or low: {0}", "trop haut ou trop bas : {0}"),
    ("viewport.scene.outside", "behind: {0} degrees to the side, the cone ends at {1}", "derrière : {0} degrés sur le côté, le cône s'arrête à {1}"),
    ("viewport.scene.blocked", "blocked by {0}", "caché par {0}"),
    ("viewport.scene.a_wall", "a wall (brush {0})", "un mur (brush {0})"),
    ("viewport.scene.a_door", "a door", "une porte"),
    ("viewport.scene.not_looking", "does not look yet (asleep, or waits until you look at it)", "ne regarde pas encore (endormi, ou attend que vous le regardiez)"),
    ("viewport.scene.script_first", "ignores you until its script ends", "vous ignore jusqu'à la fin de son script"),
    ("viewport.scene.friend", "not an enemy", "pas un ennemi"),
    ("viewport.scene.dead", "dead", "mort"),
    ("viewport.scene.attacks", "attacks (AI not simulated)", "attaque (IA non simulée)"),
    ("viewport.scene.free", "no script (AI not simulated)", "aucun script (IA non simulée)"),
    ("viewport.scene.walks", "walks to {0}", "marche vers {0}"),
    ("viewport.scene.runs", "runs to {0}", "court vers {0}"),
    ("viewport.scene.turns", "turns for {0}", "se tourne pour {0}"),
    ("viewport.scene.waits", "waits for BeginSequence of {0}", "attend BeginSequence de {0}"),
    ("viewport.scene.waits_group", "waits for the other scripts named {0}", "attend les autres scripts nommés {0}"),
    ("viewport.scene.plays", "plays {0}", "joue {0}"),
    ("viewport.scene.cond_distance", "{0}, tests {1}", "{0}, teste {1}"),
    ("viewport.scene.cond_unseen", "the NPC does not see you", "le PNJ ne vous voit pas"),
    ("viewport.scene.cond_clear", "nothing in the way", "rien ne gêne la vue"),
    ("viewport.scene.cond_state", "wrong NPC state", "mauvais état du PNJ"),
    ("viewport.scene.cond_met", "all conditions met", "toutes les conditions remplies"),
    ("viewport.scene.old_graph", "The node graph is older than the map: start the game once to renew it", "Le graphe de nœuds est plus ancien que la carte : lancez le jeu une fois pour le refaire"),
    ("viewport.scene.no_parent", "{0} has no parent to attach to", "{0} n'a pas de parent où s'attacher"),
    ("viewport.scene.no_attachment", "{0} has no attachment {1}", "{0} n'a pas de point d'attache {1}"),
    ("viewport.scene.renamed", "{0}: without Preserve entity names the game renames {1}, other entities do not find it", "{0} : sans Preserve entity names le jeu renomme {1}, les autres entités ne le trouvent pas"),
    ("viewport.scene.no_sequence", "{0}: the model has no sequence {1}", "{0} : le modèle n'a pas de séquence {1}"),
    ("viewport.scene.no_actor", "{0}: no NPC named {1} (tries again every second)", "{0} : aucun PNJ nommé {1} (réessaie chaque seconde)"),
    ("viewport.scene.busy", "{0}: {1} is busy and the script lacks Override AI (tries again every second)", "{0} : {1} est occupé et le script n'a pas Override AI (réessaie chaque seconde)"),
    ("viewport.scene.starts_attack", "{0} attacks", "{0} attaque"),
    ("viewport.scene.measure_missing", "{0}: nothing is named {1} yet, so it does not move its target", "{0} : rien ne s'appelle encore {1}, sa cible ne bouge pas"),
    ("viewport.scene.sees", "{0}: {1}", "{0} : {1}"),
    ("viewport.scene.light", "light turns {0} deg/s (fastest {1}), {2} deg to the {3}", "la lumière tourne à {0} deg/s (max {1}), {2} deg vers la {3}"),
    ("viewport.scene.left", "left", "gauche"),
    ("viewport.scene.right", "right", "droite"),
    ("viewport.scene.second_copy", "{0} spawned again: the game has two copies now, only the new one is shown", "{0} est apparu de nouveau : le jeu a deux copies, seule la nouvelle est montrée"),
    ("viewport.scene.camera", "Scene camera: {0} - Esc goes back to your eyes", "Caméra de scène : {0} - Esc revient à vos yeux"),
    ("viewport.scene.keys", "O scene overlay - R restart the map logic - PgUp/PgDn distance of the nearest condition (Shift: all alike) - G keep it", "O affichage de la scène - R relance la logique de la carte - PgUp/PgDn distance de la condition la plus proche (Maj : toutes les mêmes) - G la garder"),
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
    ("viewport.design.kept", "goes into the map when you leave (G: no)", "ira dans la carte quand vous partez (G : non)"),
    ("viewport.design.not_kept", "G keeps it in the map", "G la garde dans la carte"),
    ("viewport.design.written", "{0} distances written into the map (Ctrl+Z takes them back): {1}", "{0} distances écrites dans la carte (Ctrl+Z les annule) : {1}"),
    ("viewport.design.dropped", "Distances tried and not kept: {0}", "Distances essayées et non gardées : {0}"),
];

const SEEN: [f32; 3] = [0.2, 0.95, 0.35];
const UNSEEN: [f32; 3] = [0.95, 0.25, 0.2];
const ROUTE: [f32; 4] = [0.35, 0.8, 1.0, 1.0];
const GUESS: [f32; 4] = [1.0, 0.65, 0.15, 1.0];
const RING: [f32; 3] = [0.75, 0.55, 1.0];
const HOT: [f32; 3] = [1.0, 0.85, 0.25];
const PLAYER: [f32; 4] = [0.35, 0.75, 1.0, 1.0];
/// NPCs that say all they know when there are many.
const FULL_LABELS: usize = 3;
/// Conditions the test player tells about.
const VERDICTS: usize = 8;
/// Above the floor, so the lines do not flicker against it.
const LIFT: f64 = 2.0;

pub fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(Scene)]
}

struct Scene;

/// What a view shows of a scene, and whether it is the one that runs in the player view.
fn shown<'a>(state: &'a AppState, view: &ViewInfo) -> Option<(&'a SceneReport, bool)> {
    let p = &state.runtime.lab.player;
    if p.active {
        return (!p.hide_scene && !view.is_2d()).then_some((&*p.scene, true));
    }
    let d = &state.runtime.scene_design;
    if !state.settings.overlays.npc_ranges {
        return None;
    }
    let own = !d.report.npcs.is_empty() || !d.report.rings.is_empty() || !d.report.notes.is_empty();
    let frame = d.frame.as_ref().filter(|_| !own).map(|f| &*f.report);
    Some((frame.unwrap_or(&d.report), false))
}

fn f(p: DVec3) -> [f32; 3] {
    p.as_vec3().to_array()
}

fn on_circle(center: DVec3, radius: f64, degrees: f64) -> DVec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    center + DVec3::new(c * radius, s * radius, LIFT)
}

fn arc(out: &mut Overlay, center: DVec3, radius: f64, from: f64, to: f64, color: [f32; 4]) {
    let steps = ((to - from) / 5.0).ceil().max(1.0) as usize;
    let at = |i: usize| f(on_circle(center, radius, from + (to - from) * i as f64 / steps as f64));
    for i in 0..steps {
        out.lines.push(OverlayLine { a: at(i), b: at(i + 1), color });
    }
}

/// `share`: how many cones there are, so that the floor is not painted over by a whole squad.
fn cone(out: &mut Overlay, npc: &SceneNpc, share: usize) {
    let [r, g, b] = if npc.seen { SEEN } else { UNSEEN };
    let (from, to) = (npc.yaw - npc.half_angle, npc.yaw + npc.half_angle);
    let center = f(npc.origin + DVec3::Z * LIFT);
    let steps = ((to - from) / 10.0).ceil().max(1.0) as usize;
    let at = |i: usize| f(on_circle(npc.origin, npc.distance, from + (to - from) * i as f64 / steps as f64));
    for i in 0..steps {
        out.triangles.push(OverlayTri { p: [center, at(i), at(i + 1)], color: [r, g, b, 0.10 / share.max(1) as f32] });
    }
    arc(out, npc.origin, npc.distance, from, to, [r, g, b, 0.9]);
    if npc.half_angle < 179.0 {
        for i in [0, steps] {
            out.lines.push(OverlayLine { a: center, b: at(i), color: [r, g, b, 0.9] });
        }
    }
}

fn dotted(out: &mut Overlay, a: DVec3, b: DVec3, color: [f32; 4]) {
    let n = (a.distance(b) / 8.0).clamp(1.0, 400.0) as usize;
    let at = |i: usize| f(a.lerp(b, i as f64 / n as f64) + DVec3::Z * (LIFT + 1.0));
    for i in (0..n).step_by(2) {
        out.lines_on_top.push(OverlayLine { a: at(i), b: at(i + 1), color });
    }
}

fn test_player(out: &mut Overlay, p: &TestPlayer) {
    let [r, g, b, a] = PLAYER;
    let (w, h) = (crate::player::HALF_WIDTH, design::player_height(p));
    crate::overlay::box_lines_on_top(out, p.feet - DVec3::new(w, w, 0.0), p.feet + DVec3::new(w, w, h), [r, g, b, a]);
    let (s, c) = p.yaw.to_radians().sin_cos();
    let tip = p.feet + DVec3::new(c, s, 0.0) * design::TURN_ARM + DVec3::Z * LIFT;
    out.lines_on_top.push(OverlayLine { a: f(p.feet + DVec3::Z * LIFT), b: f(tip), color: PLAYER });
}

impl OverlayLayer for Scene {
    fn name(&self) -> &'static str {
        "scene"
    }

    fn add(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        let Some((scene, running)) = shown(state, view) else { return };
        let player = state.runtime.scene_design.player.filter(|_| !running);
        let share = scene.npcs.iter().filter(|n| !n.quiet).count();
        for npc in &scene.npcs {
            if !npc.quiet {
                cone(out, npc, share);
            }
            let [r, g, b] = if npc.seen { SEEN } else { UNSEEN };
            out.points.push(OverlayPoint { pos: f(npc.eye + DVec3::Z * 14.0), color: [r, g, b, 1.0], size_px: 12.0 });
            if let Some(at) = npc.blocked {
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
            let hot = !running && state.runtime.scene_design.hot == Some(RangeHandle::of(ring));
            let [r, g, b] = if hot { HOT } else if ring.passed { SEEN } else { RING };
            arc(out, ring.center, ring.radius, 0.0, 360.0, [r, g, b, 1.0]);
        }
        if let Some(p) = player {
            test_player(out, &p);
        }
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        let Some((scene, running)) = shown(state, view) else { return };
        let bottom = view.rect.center_bottom() - egui::vec2(0.0, 12.0);
        let mut lines = scene.notes.clone();
        lines.extend(scene.camera.as_ref().map(|c| tf!("viewport.scene.camera", c)));
        if running {
            lines.extend(design::tuned_note(state));
        }
        if !lines.is_empty() {
            let color = Color32::from_rgb(255, 225, 150);
            paint::text_pill(painter, bottom, Align2::CENTER_BOTTOM, lines.join("\n"), color);
        }
        let mut pills: Vec<Pill> = Vec::new();
        let mut pill = |at: DVec3, text: String, color| {
            if let Some(at) = view.world_to_screen(at) {
                pills.push(Pill { at, text, color });
            }
        };
        // Close together, only the nearest say all they know.
        let mut near: Vec<f64> = scene.npcs.iter().map(|n| n.eye.distance(view.cam3d.pos)).collect();
        near.sort_by(f64::total_cmp);
        let full = near.get(FULL_LABELS - 1).copied().unwrap_or(f64::MAX);
        for npc in &scene.npcs {
            let color = if npc.seen { Color32::from_rgb(120, 245, 140) } else { Color32::from_rgb(250, 130, 115) };
            let mut color = color;
            let mut text = format!("{}: {}", npc.name, npc.doing);
            if npc.quiet {
                text = format!("{}: {}", npc.name, npc.sight);
            } else if npc.eye.distance(view.cam3d.pos) <= full || npc.seen {
                text = format!("{text}\n{}", npc.sight).trim_end().to_owned();
            }
            if !npc.light.is_empty() {
                text = format!("{text}\n{}{}", if npc.light_wrong { "! " } else { "" }, npc.light);
                if npc.light_wrong {
                    color = Color32::from_rgb(255, 200, 90);
                }
            }
            pill(npc.eye + DVec3::Z * 20.0, text, color);
        }
        let ring_color = Color32::from_rgb(200, 175, 255);
        for (i, ring) in scene.rings.iter().enumerate() {
            if running {
                let to = view.cam3d.pos - ring.center;
                let yaw = to.y.atan2(to.x).to_degrees();
                pill(on_circle(ring.center, ring.radius, yaw), ring.text.clone(), ring_color);
            } else if let Some((at, _)) = design::ring_handle(view, ring, i, scene.rings.len()) {
                let color = if ring.passed { Color32::from_rgb(120, 245, 140) } else { ring_color };
                pill(at, ring.text.clone(), color);
            }
        }
        if let Some(p) = state.runtime.scene_design.player.filter(|_| !running) {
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
        let Some((scene, false)) = shown(state, view) else { return };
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
