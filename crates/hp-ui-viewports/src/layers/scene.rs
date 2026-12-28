//! CSEET Sequence Preview: view cones, distances and routes of the running scene, in the player view.

use egui::{Align2, Color32};
use glam::DVec3;
use hp_app::{AppState, tf};
use hp_app::i18n::TrTable;
use hp_app::runtime::SceneNpc;
use hp_app::view::ViewInfo;
use hp_render::{Overlay, OverlayLine, OverlayPoint, OverlayTri};

use super::OverlayLayer;
use crate::paint;

pub(crate) const TR: TrTable = &[
    ("viewport.scene.seen", "seen at {0}", "vu à {0}"),
    ("viewport.scene.too_far", "too far: {0} of {1}", "trop loin : {0} sur {1}"),
    ("viewport.scene.too_high", "too high or low: {0}", "trop haut ou trop bas : {0}"),
    ("viewport.scene.outside", "behind: {0} degrees to the side, the cone ends at {1}", "derrière : {0} degrés sur le côté, le cône s'arrête à {1}"),
    ("viewport.scene.blocked", "blocked by {0}", "caché par {0}"),
    ("viewport.scene.a_wall", "a wall (brush {0})", "un mur (brush {0})"),
    ("viewport.scene.a_solid", "something solid", "quelque chose de solide"),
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
    ("viewport.scene.nothing_selected", "G starts what is selected in the editor (a relay, a template, a script...): leave with F6, select it, and come back", "G lance ce qui est sélectionné dans l'éditeur (un relais, un modèle, un script...) : quittez avec F6, sélectionnez-le et revenez"),
    ("viewport.scene.keys", "G start the selected entity - Click hits, Shift+Click kills - J to the editor camera - O scene overlay - R restart the map logic", "G lance l'entité sélectionnée - Clic touche, Maj+Clic tue - J vers la caméra de l'éditeur - O affichage de la scène - R relance la logique de la carte"),
];

pub(super) const SEEN: [f32; 3] = [0.2, 0.95, 0.35];
pub(super) const UNSEEN: [f32; 3] = [0.95, 0.25, 0.2];
pub(super) const ROUTE: [f32; 4] = [0.35, 0.8, 1.0, 1.0];
pub(super) const GUESS: [f32; 4] = [1.0, 0.65, 0.15, 1.0];
pub(super) const RING: [f32; 3] = [0.75, 0.55, 1.0];
/// Above the floor, so the lines do not flicker against it.
pub(super) const LIFT: f64 = 2.0;

pub fn layers() -> Vec<Box<dyn OverlayLayer>> {
    vec![Box::new(Scene)]
}

struct Scene;

fn shown(state: &AppState, view: &ViewInfo) -> bool {
    let p = &state.runtime.lab.player;
    p.active && !p.hide_scene && !view.is_2d()
}

pub(super) fn f(p: DVec3) -> [f32; 3] {
    p.as_vec3().to_array()
}

pub(super) fn on_circle(center: DVec3, radius: f64, degrees: f64) -> DVec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    center + DVec3::new(c * radius, s * radius, LIFT)
}

pub(super) fn arc(out: &mut Overlay, center: DVec3, radius: f64, from: f64, to: f64, color: [f32; 4]) {
    let steps = ((to - from) / 5.0).ceil().max(1.0) as usize;
    let at = |i: usize| f(on_circle(center, radius, from + (to - from) * i as f64 / steps as f64));
    for i in 0..steps {
        out.lines.push(OverlayLine { a: at(i), b: at(i + 1), color });
    }
}

fn cone(out: &mut Overlay, npc: &SceneNpc) {
    let [r, g, b] = if npc.seen { SEEN } else { UNSEEN };
    let (from, to) = (npc.yaw - npc.half_angle, npc.yaw + npc.half_angle);
    let center = f(npc.origin + DVec3::Z * LIFT);
    let steps = ((to - from) / 10.0).ceil().max(1.0) as usize;
    let at = |i: usize| f(on_circle(npc.origin, npc.distance, from + (to - from) * i as f64 / steps as f64));
    for i in 0..steps {
        out.triangles.push(OverlayTri { p: [center, at(i), at(i + 1)], color: [r, g, b, 0.10] });
    }
    arc(out, npc.origin, npc.distance, from, to, [r, g, b, 0.9]);
    if npc.half_angle < 179.0 {
        for i in [0, steps] {
            out.lines.push(OverlayLine { a: center, b: at(i), color: [r, g, b, 0.9] });
        }
    }
}

pub(super) fn dotted(out: &mut Overlay, a: DVec3, b: DVec3, color: [f32; 4]) {
    let n = (a.distance(b) / 8.0).clamp(1.0, 400.0) as usize;
    let at = |i: usize| f(a.lerp(b, i as f64 / n as f64) + DVec3::Z * (LIFT + 1.0));
    for i in (0..n).step_by(2) {
        out.lines_on_top.push(OverlayLine { a: at(i), b: at(i + 1), color });
    }
}

impl OverlayLayer for Scene {
    fn name(&self) -> &'static str {
        "scene"
    }

    fn add(&self, state: &AppState, view: &ViewInfo, out: &mut Overlay) {
        if !shown(state, view) {
            return;
        }
        let scene = &state.runtime.lab.player.scene;
        for npc in &scene.npcs {
            cone(out, npc);
            let [r, g, b] = if npc.seen { SEEN } else { UNSEEN };
            out.points.push(OverlayPoint { pos: f(npc.eye + DVec3::Z * 14.0), color: [r, g, b, 1.0], size_px: 12.0 });
            if let Some(at) = npc.blocked {
                out.lines_on_top.push(OverlayLine { a: f(npc.eye), b: f(at), color: [r, g, b, 0.8] });
                out.points.push(OverlayPoint { pos: f(at), color: [r, g, b, 1.0], size_px: 8.0 });
            }
            for pair in npc.ahead.windows(2) {
                dotted(out, pair[0], pair[1], if npc.guess { GUESS } else { ROUTE });
            }
        }
        for ring in &scene.rings {
            let [r, g, b] = if ring.passed { SEEN } else { RING };
            arc(out, ring.center, ring.radius, 0.0, 360.0, [r, g, b, 1.0]);
        }
    }

    fn paint(&self, state: &AppState, view: &ViewInfo, painter: &egui::Painter) {
        if !shown(state, view) {
            return;
        }
        let scene = &state.runtime.lab.player.scene;
        let bottom = view.rect.center_bottom() - egui::vec2(0.0, 12.0);
        let mut lines = scene.notes.clone();
        lines.extend(scene.camera.as_ref().map(|c| tf!("viewport.scene.camera", c)));
        if !lines.is_empty() {
            let color = Color32::from_rgb(255, 225, 150);
            paint::text_pill(painter, bottom, Align2::CENTER_BOTTOM, lines.join("\n"), color);
        }
        let pill = |at: DVec3, text: String, color| {
            if let Some(pos) = view.world_to_screen(at) {
                paint::text_pill(painter, pos, Align2::CENTER_BOTTOM, text, color);
            }
        };
        for npc in &scene.npcs {
            let color = if npc.seen { Color32::from_rgb(120, 245, 140) } else { Color32::from_rgb(250, 130, 115) };
            let mut text = format!("{}: {}\n{}", npc.name, npc.doing, npc.sight);
            let mut color = color;
            if !npc.light.is_empty() {
                text = format!("{text}\n{}{}", if npc.light_wrong { "! " } else { "" }, npc.light);
                if npc.light_wrong {
                    color = Color32::from_rgb(255, 200, 90);
                }
            }
            pill(npc.eye + DVec3::Z * 20.0, text, color);
        }
        for ring in &scene.rings {
            let to = view.cam3d.pos - ring.center;
            let yaw = to.y.atan2(to.x).to_degrees();
            pill(on_circle(ring.center, ring.radius, yaw), ring.text.clone(), Color32::from_rgb(200, 175, 255));
        }
    }
}