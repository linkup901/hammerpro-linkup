//! CSEET Sequence Preview: tuning in the editor views who notices the player and from where. Rings with a handle for
//! the distances of an `ai_script_conditions`, view cones, and a test player that tells what would fire where he is.

use std::collections::HashSet;
use std::sync::Arc;

use egui::{CursorIcon, Pos2, Rect};
use glam::{DVec2, DVec3};
use hp_app::runtime::{RangeHandle, RangeTune, SceneNpc, SceneReport, SceneRing, TestPlayer, Verdict};
use hp_app::view::{ViewInfo, ViewKind};
use hp_app::{AppState, Severity, t, tf};
use hp_seq::actor::SceneWorld;
use hp_seq::script::is_npc;
use hp_seq::sight::{
    ActorNow, Attention, Condition, NpcState, ScriptConditions, SightRules, Situation, TargetNow, look_from, player_eye,
};
use hp_vmf::{Entity, Id};

use crate::input::{FrameInput, PRIMARY};
use crate::io::scene::report::{ACTOR_TARGET, PLAYER_ACTOR, PLAYER_TARGET, distance, missing_text, set_distance, sight_text};
use crate::io::surroundings::{MapWorld, Surroundings};
use crate::player::{self, Doors};
use crate::trains::Trains;

/// Points around a handle that take hold of it.
const REACH: f32 = 11.0;
/// A press that moves less than this is a click.
const CLICK: f32 = 4.0;
pub const NEAREST: f64 = 10.0;
pub const FARTHEST: f64 = 16384.0;
/// Units from the feet of the test player to the handle that turns him.
pub const TURN_ARM: f64 = 56.0;
/// Conditions tested for the test player at most.
const MOST: usize = 64;
pub const KEYS: [&str; 3] = [PLAYER_ACTOR, PLAYER_TARGET, ACTOR_TARGET];

#[derive(Clone, Debug)]
struct Grab {
    handle: RangeHandle,
    view: usize,
    press: Pos2,
    moved: bool,
    /// A ring: where it is, its value in the map and now, and the conditions that change with it.
    center: DVec3,
    value: f64,
    group: Vec<Id>,
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    revision: u64,
    selected: Vec<Id>,
    player: Option<TestPlayer>,
    dragged: Option<f64>,
    poses: u64,
    assets: u64,
    /// With a test player: again four times a second, as props load late.
    tick: u64,
}

#[derive(Default)]
pub struct Design {
    around: Surroundings,
    doors: Doors,
    hidden: HashSet<Id>,
    grab: Option<Grab>,
    key: Option<Key>,
}

fn named(e: &Entity, name: &str) -> bool {
    let name = name.trim();
    let is = |v: &str| match name.strip_suffix('*') {
        Some(start) => v.get(..start.len()).is_some_and(|v| v.eq_ignore_ascii_case(start)),
        None => v.eq_ignore_ascii_case(name),
    };
    !name.is_empty() && e.get("targetname").is_some_and(|n| is(n.trim()))
}

fn is_conditions(e: &Entity) -> bool {
    e.classname.eq_ignore_ascii_case("ai_script_conditions")
}

fn conditions(e: &Entity) -> ScriptConditions {
    ScriptConditions::from_keyvalues(&|k| e.get(k).map(str::to_owned))
}

/// Where an entity is: in the simulated moment when one is shown, else in the map.
fn place(state: &AppState, e: &Entity) -> (DVec3, f64) {
    if let Some(p) = state.scene_play.pose(e.id).filter(|p| p.visible) {
        return (p.origin, p.angles.y);
    }
    let finite = |v: Option<DVec3>| v.filter(|v| v.is_finite()).unwrap_or_default();
    (finite(e.origin()), finite(e.angles()).y)
}

fn direction(yaw: f64) -> DVec3 {
    let (s, c) = yaw.to_radians().sin_cos();
    DVec3::new(c, s, 0.0)
}

fn rules(e: &Entity) -> SightRules {
    let flags = e.get("spawnflags").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0) as u32;
    SightRules::for_class(&e.classname, flags, &|k| e.get(k).map(str::to_owned))
}

fn whole(v: f64) -> String {
    format!("{v:.0}")
}

impl Design {
    /// Brings the rings, cones and answers up to date, once per frame before the views are drawn.
    pub fn update(&mut self, state: &mut AppState) {
        let off = state.runtime.lab.player.active || !state.settings.overlays.npc_ranges;
        if off {
            if self.key.take().is_some() {
                let d = &mut state.runtime.scene_design;
                d.report = Arc::default();
                d.verdicts.clear();
                d.hot = None;
                self.grab = None;
            }
            return;
        }
        let player = state.runtime.scene_design.player;
        let scene = state.doc.scene();
        let mut selected = state.doc.selected_entity_ids();
        selected.retain(|id| scene.entity(*id).is_some_and(|n| is_conditions(&n.entity) || is_npc(&n.entity.classname)));
        selected.truncate(MOST);
        let key = Key {
            revision: state.doc.revision(),
            selected,
            player,
            dragged: self.grab.as_ref().filter(|g| !g.group.is_empty()).map(|g| g.value),
            poses: state.scene_play.revision,
            assets: state.assets.generation(),
            tick: if player.is_some() { (state.frame.time * 4.0) as u64 } else { 0 },
        };
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let selected = key.selected.clone();
        self.key = Some(key);
        if selected.is_empty() && player.is_none() {
            let d = &mut state.runtime.scene_design;
            d.report = Arc::default();
            d.verdicts.clear();
            return;
        }
        if let Some(p) = player {
            let trains = Trains::new(state);
            let mut centers = vec![p.feet];
            let scene = state.doc.scene();
            let npcs = scene.entities().values().filter(|n| is_npc(&n.entity.classname));
            centers.extend(npcs.map(|n| place(state, &n.entity).0).filter(|o| o.distance(p.feet) < 8192.0).take(MOST));
            self.around.refresh(state, &self.doors, &trains, &self.hidden, &centers, 1.0);
        }
        let (report, verdicts) = self.report(state, &selected, player);
        let d = &mut state.runtime.scene_design;
        d.report = Arc::new(report);
        d.verdicts = verdicts;
    }

    fn report(&self, state: &AppState, selected: &[Id], player: Option<TestPlayer>) -> (SceneReport, Vec<Verdict>) {
        let scene = state.doc.scene();
        let world = MapWorld { state, around: &self.around, doors: &self.doors, hidden: &self.hidden };
        let mut out = SceneReport::default();
        let mut verdicts = Vec::new();
        let entity = |id: Id| scene.entity(id).map(|n| &n.entity);
        let chosen: Vec<&Entity> = selected.iter().filter_map(|id| entity(*id)).collect();
        let mut list: Vec<&Entity> =
            scene.entities().values().map(|n| &n.entity).filter(|e| is_conditions(e)).collect();
        list.retain(|e| {
            let actor = e.get("Actor").unwrap_or_default();
            chosen.is_empty() || selected.contains(&e.id) || chosen.iter().any(|c| !is_conditions(c) && named(c, actor))
        });
        list.sort_by_key(|e| e.id);
        list.truncate(MOST);
        let mut npcs: Vec<(Id, bool)> = chosen.iter().filter(|e| !is_conditions(e)).map(|e| (e.id, false)).collect();
        for e in list {
            let mut c = conditions(e);
            for key in KEYS {
                if let Some(v) = self.dragged(e.id, key) {
                    set_distance(&mut c, key, v);
                }
            }
            let mut actors: Vec<&Entity> = Vec::new();
            if !c.actor.trim().is_empty() {
                actors.extend(scene.entities().values().map(|n| &n.entity).filter(|n| named(n, &c.actor)));
                actors.sort_by_key(|a| a.id);
            }
            let target = scene.entities().values().map(|n| &n.entity).filter(|n| named(n, &c.target)).min_by_key(|e| e.id);
            let target = target.map(|t| {
                let (origin, _) = place(state, t);
                let eye = if is_npc(&t.classname) { origin + rules(t).eye_offset } else { origin };
                TargetNow { origin, eye, center: origin.midpoint(eye) }
            });
            let mut runs: Vec<Option<&Entity>> = actors.iter().map(|a| Some(*a)).collect();
            if runs.is_empty() && c.actor.trim().is_empty() {
                runs.push(None);
            }
            let name = super::io::scene_label(e);
            if runs.is_empty() {
                out.notes.push(tf!("viewport.design.no_actor", name, c.actor));
            }
            for actor in runs {
                let now = actor.map(|a| actor_now(state, a));
                let result = player.map(|p| {
                    let situation = Situation {
                        player_feet: p.feet,
                        player_crouching: p.crouched,
                        player_forward: direction(p.yaw),
                        player_in_vehicle: false,
                        actor: now.clone(),
                        target,
                    };
                    c.evaluate(&situation, &world)
                });
                let why = missing_text(state, result.as_ref());
                if let Some(r) = &result {
                    verdicts.push(Verdict { entity: e.id, passed: r.all_pass(), text: format!("{name}: {why}") });
                }
                if let Some(a) = actor
                    && !npcs.iter().any(|n| n.0 == a.id)
                {
                    npcs.push((a.id, chosen.is_empty()));
                }
                if chosen.is_empty() {
                    continue;
                }
                let at = now.as_ref().map(|a| a.origin);
                for (key, center, test) in [
                    (PLAYER_ACTOR, at, Condition::PlayerActorProximity),
                    (PLAYER_TARGET, target.map(|t| t.origin), Condition::PlayerTargetProximity),
                    (ACTOR_TARGET, target.map(|t| t.origin), Condition::ActorTargetProximity),
                ] {
                    let value = distance(&c, key);
                    let Some(center) = center.filter(|_| value != 0.0) else { continue };
                    let passed =
                        result.as_ref().is_some_and(|r| r.checks.iter().any(|c| c.condition == test && c.passed));
                    let mut text = match self.dragged(e.id, key) {
                        Some(_) => tf!("viewport.design.was", name, whole(value), whole(distance(&conditions(e), key))),
                        None if value < 0.0 => tf!("viewport.design.beyond", name, whole(-value)),
                        None => format!("{name}: {}", whole(value)),
                    };
                    if !why.is_empty() {
                        text = format!("{text}\n{why}");
                    }
                    out.rings.push(SceneRing { center, radius: value.abs(), passed, text, entity: e.id, key, value });
                }
            }
        }
        for (id, quiet) in npcs {
            let Some(e) = entity(id) else { continue };
            let a = actor_now(state, e);
            let look = player.map(|p| {
                look_from(&a.rules, a.origin, a.eye, a.forward, p.feet, p.crouched, &world)
            });
            let blind = !matches!(a.rules.attention, Attention::Awake);
            let half = a.rules.cone_half_angle();
            out.npcs.push(SceneNpc {
                id,
                name: super::io::scene_label(e),
                doing: tf!("viewport.design.sees", whole(a.rules.distance), whole(half)),
                sight: match &look {
                    Some(l) => sight_text(state, l, &a.rules),
                    None if blind => t!("viewport.scene.not_looking").to_owned(),
                    None => String::new(),
                },
                seen: look.as_ref().is_some_and(|l| l.seen),
                origin: a.origin,
                eye: a.eye,
                yaw: a.forward.y.atan2(a.forward.x).to_degrees(),
                half_angle: half,
                distance: a.rules.distance,
                blocked: look.and_then(|l| match l.reason {
                    hp_seq::sight::LookReason::Blocked(b) => Some(b.point),
                    _ => None,
                }),
                quiet,
                ..Default::default()
            });
        }
        verdicts.sort_by_key(|v| !v.passed);
        (out, verdicts)
    }

    /// The value in the hand of the user.
    fn dragged(&self, id: Id, key: &str) -> Option<f64> {
        let g = self.grab.as_ref()?;
        match g.handle {
            RangeHandle::Ring { key: k, .. } if k == key && g.moved && g.group.contains(&id) => Some(g.value),
            _ => None,
        }
    }

    pub fn dragging(&self) -> bool {
        self.grab.is_some()
    }

    /// The pointer in a view. True when it belongs to a handle, and the tool must not have it.
    pub fn input(
        &mut self,
        ctx: &egui::Context,
        state: &mut AppState,
        view: &ViewInfo,
        input: &FrameInput,
        pointer: Option<Pos2>,
    ) -> bool {
        if state.runtime.lab.player.active || !state.settings.overlays.npc_ranges {
            return false;
        }
        if let Some(mut g) = self.grab.take() {
            if g.view != view.index {
                self.grab = Some(g);
                return true;
            }
            if let Some(p) = pointer {
                g.moved |= p.distance(g.press) >= CLICK;
                if g.moved {
                    self.drag(state, view, p, input.modifiers.shift, &mut g);
                }
            }
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            ctx.request_repaint();
            if input.down[PRIMARY] {
                self.grab = Some(g);
            } else {
                self.release(state, &g);
            }
            return true;
        }
        let hot = pointer.and_then(|p| handle_at(state, view, p));
        if hot.is_some() || state.ui.hovered_view == Some(view.index) {
            state.runtime.scene_design.hot = hot.map(|h| h.0);
        }
        let (Some((handle, center, value)), Some(press)) = (hot, pointer) else { return false };
        ctx.set_cursor_icon(CursorIcon::Grab);
        if !input.pressed[PRIMARY] {
            return false;
        }
        let mut group = Vec::new();
        if let RangeHandle::Ring { entity, key } = handle {
            group.push(entity);
            // The others that are selected change with it, when they test the same distance the same way around.
            let selected = state.doc.selected_entity_ids();
            if selected.contains(&entity) {
                let scene = state.doc.scene();
                group.extend(selected.into_iter().filter(|id| {
                    let other = scene.entity(*id).filter(|n| *id != entity && is_conditions(&n.entity));
                    other.is_some_and(|n| distance(&conditions(&n.entity), key) * value > 0.0)
                }));
            }
        }
        self.grab = Some(Grab { handle, view: view.index, press, moved: false, center, value, group });
        true
    }

    fn drag(&self, state: &mut AppState, view: &ViewInfo, p: Pos2, fine: bool, g: &mut Grab) {
        match g.handle {
            RangeHandle::Ring { .. } => {
                if let Some(radius) = radius_at(view, g.center, p) {
                    let step = if fine { 1.0 } else { 10.0 };
                    let radius = ((radius / step).round() * step).clamp(NEAREST, FARTHEST);
                    g.value = radius * g.value.signum();
                }
            }
            RangeHandle::Player => {
                let Some(old) = state.runtime.scene_design.player else { return };
                if let Some(feet) = self.floor_at(state, view, p, old.feet) {
                    state.runtime.scene_design.player = Some(TestPlayer { feet, ..old });
                }
            }
            RangeHandle::PlayerTurn => {
                let Some(old) = state.runtime.scene_design.player else { return };
                if let Some(to) = on_plane(view, old.feet, p).map(|to| to - old.feet).filter(|d| d.truncate().length() > 1.0) {
                    let yaw = to.y.atan2(to.x).to_degrees().round();
                    state.runtime.scene_design.player = Some(TestPlayer { yaw, ..old });
                }
            }
        }
    }

    fn release(&mut self, state: &mut AppState, g: &Grab) {
        self.key = None;
        match g.handle {
            RangeHandle::Ring { key, .. } if g.moved => {
                let list: Vec<(Id, &'static str, f64)> = g.group.iter().map(|id| (*id, key, g.value)).collect();
                write_distances(state, &list);
            }
            RangeHandle::Player if !g.moved => {
                if let Some(p) = &mut state.runtime.scene_design.player {
                    p.crouched = !p.crouched;
                }
            }
            _ => {}
        }
    }

    /// The floor under the pointer. `near`: what is moved, for its height in the 2D views.
    pub fn floor_at(&self, state: &AppState, view: &ViewInfo, p: Pos2, near: DVec3) -> Option<DVec3> {
        let world = MapWorld { state, around: &self.around, doors: &self.doors, hidden: &self.hidden };
        let at = if view.is_2d() {
            let p = view.screen_to_2d(p);
            match view.kind {
                ViewKind::Front => DVec3::new(near.x, p.x, near.z),
                ViewKind::Side => DVec3::new(p.x, near.y, near.z),
                _ => DVec3::new(p.x, p.y, near.z),
            }
        } else {
            let hit = crate::placement::pick_surface(state, view, p)?;
            // In front of a wall, not in it.
            let out = if hit.normal.z < 0.7 { hit.normal.with_z(0.0).normalize_or_zero() * 17.0 } else { DVec3::ZERO };
            hit.point + out
        };
        Some(on_floor(&world, at))
    }
}

fn on_floor(world: &MapWorld<'_>, at: DVec3) -> DVec3 {
    at.with_z(world.ground(at + DVec3::Z * 40.0, 4096.0).unwrap_or(at.z))
}

fn actor_now(state: &AppState, e: &Entity) -> ActorNow {
    let (origin, yaw) = place(state, e);
    let rules = rules(e);
    ActorNow {
        origin,
        eye: origin + rules.eye_offset,
        forward: direction(yaw),
        rules,
        state: NpcState::Idle,
        in_player_pvs: true,
        in_vehicle: false,
    }
}

/// Where the pointer is on the level plane through `center`.
fn on_plane(view: &ViewInfo, center: DVec3, p: Pos2) -> Option<DVec3> {
    if view.kind == ViewKind::Top {
        return Some(view.screen_to_world_2d(p, center.z));
    }
    if view.is_2d() {
        let at = view.screen_to_2d(p);
        return Some(if view.kind == ViewKind::Front { center.with_y(at.x) } else { center.with_x(at.x) });
    }
    let (from, dir) = view.ray(p);
    let t = (center.z - from.z) / dir.z;
    (dir.z.abs() > 1e-4 && t > 0.0).then(|| from + dir * t)
}

/// The distance the ring has when its handle is at the pointer.
pub fn radius_at(view: &ViewInfo, center: DVec3, p: Pos2) -> Option<f64> {
    let to = on_plane(view, center, p)? - center;
    Some(to.truncate().length()).filter(|r| r.is_finite())
}

/// Where the handle of a ring is in a view: on the part that is in sight, and beside those of the other rings.
pub fn ring_handle(view: &ViewInfo, ring: &SceneRing, index: usize, count: usize) -> Option<(DVec3, Pos2)> {
    let rect = view.rect.shrink(28.0_f32.min(view.rect.width().min(view.rect.height()) / 4.0));
    let gap = (rect.width() / (count as f32 + 1.0)).min(90.0);
    let shift = (index as f32 - (count as f32 - 1.0) / 2.0) * gap;
    let wanted = rect.center() + egui::vec2(shift, rect.height() * 0.2);
    let mut best: Option<(f32, DVec3, Pos2)> = None;
    for i in 0..90 {
        let (s, c) = (f64::from(i) * 4.0).to_radians().sin_cos();
        let at = ring.center + DVec3::new(c, s, 0.0) * ring.radius;
        let Some(pos) = view.world_to_screen(at).filter(|p| rect.contains(*p)) else { continue };
        let d = pos.distance(wanted);
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, at, pos));
        }
    }
    best.map(|b| (b.1, b.2))
}

/// The handle under a point of the screen, with the centre and the value of its ring.
fn handle_at(state: &AppState, view: &ViewInfo, p: Pos2) -> Option<(RangeHandle, DVec3, f64)> {
    let d = &state.runtime.scene_design;
    let mut best: Option<(f32, (RangeHandle, DVec3, f64))> = None;
    let mut offer = |at: Option<Pos2>, handle, center, value| {
        let Some(distance) = at.map(|a| a.distance(p)).filter(|d| *d <= REACH) else { return };
        if best.as_ref().is_none_or(|b| distance < b.0) {
            best = Some((distance, (handle, center, value)));
        }
    };
    if let Some(player) = d.player {
        let turn = player.feet + direction(player.yaw) * TURN_ARM;
        offer(view.world_to_screen(player.feet), RangeHandle::Player, player.feet, 0.0);
        offer(view.world_to_screen(turn), RangeHandle::PlayerTurn, player.feet, 0.0);
    }
    for (i, ring) in d.report.rings.iter().enumerate() {
        let at = ring_handle(view, ring, i, d.report.rings.len()).map(|h| h.1);
        offer(at, RangeHandle::of(ring), ring.center, ring.value);
    }
    best.map(|b| b.1)
}

/// Writes distances into the map as one undo step. Returns how many changed.
pub fn write_distances(state: &mut AppState, list: &[(Id, &'static str, f64)]) -> usize {
    let mut changed = 0;
    let done = state.doc.transaction("Change condition distance", |doc| {
        for (id, key, value) in list {
            changed += doc.set_entity_key(&[*id], key, &whole(*value))?;
        }
        Ok::<_, hp_editor::EditError>(())
    });
    if let Err(e) = done {
        state.notify(Severity::Warning, tf!("viewport.edit_failed", e));
        return 0;
    }
    changed
}

/// The test player goes where the menu was opened.
pub fn put_player(state: &mut AppState, point: DVec3, two_d: Option<ViewKind>) {
    let design = Design::default();
    let old = state.runtime.scene_design.player;
    let mut at = point;
    // A 2D view does not know the depth: that of the test player, else of the NPCs, is a better guess than 0.
    if let Some(kind) = two_d {
        let depth = old.map(|p| p.feet).or_else(|| nearest_npc(state, point, Some(kind)));
        if let Some(d) = depth {
            match kind {
                ViewKind::Front => at.x = d.x,
                ViewKind::Side => at.y = d.y,
                _ => at.z = d.z,
            }
        }
    }
    let world = MapWorld { state, around: &design.around, doors: &design.doors, hidden: &design.hidden };
    let feet = on_floor(&world, at);
    let yaw = nearest_npc(state, feet, None).map_or(0.0, |n| (n.y - feet.y).atan2(n.x - feet.x).to_degrees().round());
    state.runtime.scene_design.player = Some(TestPlayer { feet, yaw, crouched: old.is_some_and(|p| p.crouched) });
    if !state.settings.overlays.npc_ranges {
        state.settings.overlays.npc_ranges = true;
        state.settings_dirty = true;
    }
}

fn nearest_npc(state: &AppState, point: DVec3, seen_in: Option<ViewKind>) -> Option<DVec3> {
    let flat = |p: DVec3| seen_in.map_or(DVec2::new(p.x, p.y), |k| k.to_2d(p));
    let npcs = state.doc.scene().entities().values().map(|n| &n.entity).filter(|e| is_npc(&e.classname));
    npcs.map(|e| place(state, e).0).min_by(|a, b| flat(*a).distance(flat(point)).total_cmp(&flat(*b).distance(flat(point))))
}

/// The action: puts the test player on the floor in front of the 3D camera, or takes him away.
pub fn toggle_player(state: &mut AppState) {
    if state.runtime.scene_design.player.take().is_some() {
        return;
    }
    let cam = state.cameras.cam3d;
    let ray = hp_geom::Ray::new(cam.pos, cam.forward());
    let hit = state.view_pick(&ray, &hp_editor::PickOptions::default());
    let at = hit.map_or(cam.pos + cam.forward() * 256.0, |h| h.point - cam.forward() * 17.0);
    put_player(state, at, None);
}

/// The eyes of the test player, for the lines to him.
pub fn player_eyes(p: &TestPlayer) -> DVec3 {
    player_eye(p.feet, p.crouched)
}

pub fn player_height(p: &TestPlayer) -> f64 {
    if p.crouched { player::CROUCH_HEIGHT } else { player::HEIGHT }
}

/// The distance of the running condition whose ring is nearest to the player (all with the same distance when `all`)
/// goes up or down. Returns what the simulation has to change.
pub fn tune(state: &mut AppState, by: f64, all: bool) -> Vec<RangeTune> {
    let p = &state.runtime.lab.player;
    // The ring that the player view draws (layers/scene.rs).
    let gap = |r: &SceneRing| (r.center.truncate().distance(p.feet.truncate()) - r.radius).max(0.0);
    let Some(first) = p.scene.rings.iter().min_by(|a, b| gap(a).total_cmp(&gap(b))).cloned() else { return Vec::new() };
    let mut out: Vec<RangeTune> = Vec::new();
    for r in &p.scene.rings {
        let same = r.entity == first.entity || (all && r.value == first.value);
        if !same || r.key != first.key || out.iter().any(|t| t.entity == r.entity) {
            continue;
        }
        let known = state.runtime.scene_design.tuned.iter().find(|t| t.entity == r.entity && t.key == r.key);
        let before = known.map_or(r.value, |t| t.before);
        let value = (r.radius + by).clamp(NEAREST, FARTHEST) * r.value.signum();
        out.push(RangeTune { entity: r.entity, key: r.key, value, before });
    }
    for new in &out {
        let tuned = &mut state.runtime.scene_design.tuned;
        match tuned.iter_mut().find(|t| t.entity == new.entity && t.key == new.key) {
            Some(t) => t.value = new.value,
            None => tuned.push(*new),
        }
    }
    out
}

/// What the player view says about the changed distances.
pub fn tuned_note(state: &AppState) -> Option<String> {
    let d = &state.runtime.scene_design;
    let last = d.tuned.iter().rfind(|t| t.value != t.before)?;
    let name = |id: Id| state.doc.scene().entity(id).map_or_else(|| format!("#{id}"), |n| super::io::scene_label(&n.entity));
    let count = d.tuned.iter().filter(|t| t.value != t.before).count();
    let what = tf!("viewport.design.was", name(last.entity), whole(last.value), whole(last.before));
    let what = if count > 1 { format!("{what} (+{})", count - 1) } else { what };
    let end = if d.keep { t!("viewport.design.kept") } else { t!("viewport.design.not_kept") };
    Some(format!("{what} - {end}"))
}

/// The player view is left: the changed distances go into the map, or are only told.
pub fn finish_tuning(state: &mut AppState) {
    let d = &mut state.runtime.scene_design;
    let keep = std::mem::take(&mut d.keep);
    let tuned = std::mem::take(&mut d.tuned);
    let list: Vec<(Id, &'static str, f64)> =
        tuned.iter().filter(|t| t.value != t.before).map(|t| (t.entity, t.key, t.value)).collect();
    if list.is_empty() {
        return;
    }
    let name = |state: &AppState, id: Id| {
        state.doc.scene().entity(id).map_or_else(|| format!("#{id}"), |n| super::io::scene_label(&n.entity))
    };
    let mut lines = Vec::new();
    for t in tuned.iter().filter(|t| t.value != t.before) {
        lines.push(format!("{}.{} {} -> {}", name(state, t.entity), t.key, whole(t.before), whole(t.value)));
    }
    let lines = lines.join(", ");
    if keep {
        let n = write_distances(state, &list);
        state.notify(Severity::Info, tf!("viewport.design.written", n, lines));
    } else {
        state.notify(Severity::Info, tf!("viewport.design.dropped", lines));
    }
}

/// The part of a view labels may cover.
pub fn label_area(view: &ViewInfo) -> Rect {
    view.rect.shrink(4.0)
}

#[cfg(test)]
mod tests;
