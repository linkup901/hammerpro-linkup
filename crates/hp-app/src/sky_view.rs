//! CSEET: the 3D skybox alignment check, the part every view shares: "Sky in place" (the 3D skybox drawn scaled up
//! where the player sees it, instead of as a background) and picking the sky objects drawn that way.
//!
//! A world point P is seen at `camera + P / scale` in the sky room, so a sky point S stands at `(S - camera) * scale`.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use glam::DVec3;
use hp_editor::sky::SkyRoom;
use hp_editor::sky_align::{
    EdgeSample, EdgeStatus, Finding, FindingKind, FindingNote, SkyAlignError, SkyAlignOptions, SkyAlignReport, SkyFixKind,
    SkyFixRequest,
};
use hp_editor::{Hit, Id, ObjRef, PickOptions};
use hp_geom::Ray;

use crate::i18n::TrTable;
use crate::runtime::{CheckKey, FixPreview};
use crate::sky_align::{SkyAlignJob, SkyAlignRun};
use crate::{AppState, t, tf};

/// The tint of the sky drawn in place (blue: no usual terrain or tree colour, and safe for colour-blind eyes).
pub const TINT: [f32; 3] = [0.30, 0.62, 1.0];

/// How far the 3D view draws while the sky is in place: a sky room of 2048 units is 32768 units wide in place.
pub const IN_PLACE_FAR: f64 = 262_144.0;

/// The previewed (else the game's) sky camera and its room.
#[derive(Clone, Debug)]
pub struct ShownSky {
    pub camera: Id,
    pub origin: DVec3,
    pub scale: f64,
    pub room: SkyRoom,
}

impl ShownSky {
    /// Where a point of the sky room stands around the map.
    pub fn to_world(&self, sky: DVec3) -> DVec3 {
        (sky - self.origin) * self.scale
    }

    /// Where the sky room shows a point of the world.
    pub fn to_sky(&self, world: DVec3) -> DVec3 {
        self.origin + world / self.scale
    }
}

type RoomKey = (u64, usize, usize, Option<Id>);

/// The room of the shown sky camera, looked up once per change of the map.
#[derive(Debug, Default)]
pub struct RoomCache(parking_lot::Mutex<Option<(RoomKey, Option<Arc<ShownSky>>)>>);

pub fn in_place_tint(state: &AppState) -> [f32; 4] {
    [TINT[0], TINT[1], TINT[2], state.settings.sky_align.tint()]
}

fn find_shown_sky(state: &AppState) -> Option<ShownSky> {
    let doc = &state.doc;
    let id = crate::runtime::render::previewed_sky_camera(state).or_else(|| hp_editor::sky::game_sky_camera(doc))?;
    let cam = hp_editor::sky::sky_camera_of(&doc.scene().entity(id)?.entity)?;
    let room = hp_editor::sky::find_sky_room(doc, cam.origin)?;
    Some(ShownSky { camera: id, origin: cam.origin, scale: f64::from(cam.scale), room })
}

impl AppState {
    /// "Sky in place" is on in the editor's 3D views. The player view keeps the game's own look.
    pub fn sky_in_place(&self) -> bool {
        self.settings.sky_align.in_place && !self.runtime.lab.player.active && !self.runtime.render.game_look
    }

    pub fn shown_sky(&self) -> Option<Arc<ShownSky>> {
        let scene = self.doc.scene();
        let key = (self.doc.revision(), scene.solids().len(), scene.entities().len(), self.runtime.render.sky_camera);
        let mut cache = self.runtime.sky_align.room.0.lock();
        if let Some((k, room)) = cache.as_ref()
            && *k == key
        {
            return room.clone();
        }
        let room = find_shown_sky(self).map(Arc::new);
        *cache = Some((key, room.clone()));
        room
    }

    /// The first of [`AppState::select_pick_all`] (the hover: one pick only while the sky is not in place).
    pub fn select_pick(&self, ray: &Ray) -> Option<Hit> {
        if self.sky_in_place() {
            self.select_pick_all(ray).into_iter().next()
        } else {
            self.view_pick(ray, &PickOptions::default())
        }
    }

    /// What a click of the Select tool can take: the picks of the 3D view and, while the sky is in place, the real
    /// objects of the sky room behind what is drawn. Nearest first; at the same spot the world comes first.
    /// `t` and `point` are where the hit is seen, in world units.
    pub fn select_pick_all(&self, ray: &Ray) -> Vec<Hit> {
        let mut hits = self.view_pick_all(ray, &PickOptions::default());
        if !self.sky_in_place() {
            return hits;
        }
        let Some(sky) = self.shown_sky() else { return hits };
        let in_sky = Ray::new(sky.to_sky(ray.origin), ray.dir);
        let scene = self.doc.scene();
        let drawn = |o: ObjRef| match o {
            ObjRef::Solid(id) => sky.room.solids.contains(&id),
            ObjRef::Entity(id) => {
                sky.room.entities.contains(&id)
                    && scene.entity(id).is_some_and(|n| n.entity.classname.to_ascii_lowercase().starts_with("prop_"))
            }
        };
        let found = self.view_pick_all(&in_sky, &PickOptions { filter: Some(&drawn), ..PickOptions::default() });
        hits.extend(found.into_iter().map(|h| Hit { t: h.t * sky.scale, point: sky.to_world(h.point), ..h }));
        hits.sort_by(|a, b| a.t.total_cmp(&b.t));
        hits
    }
}

/// Eye height of a standing player.
pub const EYE: f64 = 64.0;
/// Distance between two stops of "Walk the edge".
pub const STOP_SPACING: f64 = 512.0;
/// How long the map must rest before it is checked again by itself.
const SETTLE: Duration = Duration::from_millis(500);
/// Where new geometry of a fix goes.
pub const VISGROUP: &str = "Sky alignment";

/// The overlay is on: its own switch, or the window is open. Never in the player view or a clean view.
pub fn overlay_on(state: &AppState) -> bool {
    let clean = !state.settings.view.show_helpers && !state.settings.helpers.show_editor_objects;
    (state.settings.sky_align.overlay || state.ui.show_sky_align) && !state.runtime.lab.player.active && !clean
}

pub fn options(state: &AppState) -> SkyAlignOptions {
    SkyAlignOptions {
        camera: crate::runtime::render::previewed_sky_camera(state),
        height_tolerance: state.settings.sky_align.tolerance(),
        sink_tolerance: state.settings.sky_align.tolerance() * 2.0,
        eye_height: EYE,
        ..SkyAlignOptions::default()
    }
}

fn key_of(state: &AppState) -> CheckKey {
    CheckKey {
        map: state.sidecar.serial(),
        revision: state.doc.scene_revision(),
        camera: crate::runtime::render::previewed_sky_camera(state),
        tolerance: state.settings.sky_align.tolerance(),
    }
}

/// The report shown is not the one of the map as it is now.
pub fn out_of_date(state: &AppState) -> bool {
    state.runtime.sky_align.key != Some(key_of(state))
}

/// Puts a finished check on screen. The chosen finding stays chosen when it is still there.
pub fn set_result(
    state: &mut AppState,
    job: Option<Arc<SkyAlignJob>>,
    key: CheckKey,
    result: Result<SkyAlignReport, SkyAlignError>,
) {
    let rt = &mut state.runtime.sky_align;
    let same_map = rt.key.is_some_and(|k| k.map == key.map);
    let chosen = rt.selected.and_then(|i| rt.report.as_ref()?.findings.get(i).cloned()).filter(|_| same_map);
    let stood = rt.stop.and_then(|i| rt.report.as_ref()?.samples.get(*rt.stops.get(i)?).map(|s| s.world_pos));
    rt.key = Some(key);
    rt.job = job;
    rt.preview = None;
    rt.refresh = false;
    rt.version += 1;
    (rt.report, rt.error) = match result {
        Ok(r) => (Some(Arc::new(r)), None),
        Err(e) => (None, Some(e)),
    };
    let samples = rt.report.as_ref().map(|r| r.samples.as_slice()).unwrap_or_default();
    rt.stops = walk_stops(samples, STOP_SPACING);
    rt.stop = stood.filter(|_| same_map).and_then(|p| {
        let near = |i: &usize| samples[*i].world_pos.distance_squared(p);
        (0..rt.stops.len()).min_by(|a, b| near(&rt.stops[*a]).total_cmp(&near(&rt.stops[*b])))
    });
    rt.playing &= rt.stop.is_some();
    rt.selected = chosen.zip(rt.report.as_ref()).and_then(|(f, r)| {
        r.findings
            .iter()
            .position(|g| g.kind == f.kind && g.world_pos.distance(f.world_pos) < 128.0 && g.objects == f.objects)
            .or_else(|| r.findings.iter().position(|g| g.kind == f.kind && g.world_pos.distance(f.world_pos) < 512.0))
    });
}

/// Called every frame: starts, collects and repeats the check while the window or the overlay is on.
pub fn tick(state: &mut AppState, ctx: &egui::Context) {
    if !(state.ui.show_sky_align || state.settings.sky_align.overlay) {
        cancel_fix(state);
        let rt = &mut state.runtime.sky_align;
        if rt.run.is_some() || rt.playing {
            rt.run = None;
            rt.playing = false;
            rt.version += 1;
        }
        return;
    }
    play(state, ctx);
    if fix_shown(state) {
        // The report is about the map without the fix; it is checked again once the fix is kept or taken out.
        state.runtime.sky_align.run = None;
        return;
    }
    let key = key_of(state);
    let rt = &mut state.runtime.sky_align;
    if let Some((k, run)) = rt.run.as_ref()
        && let Some(result) = run.poll()
    {
        let (k, job) = (*k, Arc::clone(&run.job));
        rt.run = None;
        if k.map == key.map {
            set_result(state, Some(job), k, result);
        }
    }
    let live = state.settings.sky_align.live;
    let rt = &mut state.runtime.sky_align;
    if let Some(p) = rt.preview.as_ref().filter(|p| p.revision != key.revision || p.map != key.map) {
        let kept = p.shown.is_some() && p.map == key.map;
        rt.preview = None;
        rt.version += 1;
        if kept {
            state.notify(crate::Severity::Info, t!("skyalign.fix_kept"));
        }
    }
    let rt = &mut state.runtime.sky_align;
    let since = match rt.seen {
        Some((k, at)) if k == key => at,
        _ => {
            rt.seen = Some((key, Instant::now()));
            Instant::now()
        }
    };
    // Another map, camera or tolerance is a new question; a changed map only counts with "keep checking".
    let asked = rt.refresh || rt.key.is_none_or(|k| (k.map, k.camera, k.tolerance) != (key.map, key.camera, key.tolerance));
    let want = rt.key != Some(key) && (asked || live) || rt.refresh;
    let busy = rt.run.as_ref().is_some_and(|(k, _)| *k == key);
    if want && !busy {
        if asked && rt.key.is_none_or(|k| k.map != key.map) || rt.refresh || since.elapsed() >= SETTLE {
            rt.refresh = false;
            rt.run = None;
            match SkyAlignJob::new(state, &options(state)) {
                Ok(job) => {
                    let ctx = ctx.clone();
                    state.runtime.sky_align.run = Some((key, SkyAlignRun::start(job, move || ctx.request_repaint())));
                }
                Err(e) => set_result(state, None, key, Err(e)),
            }
        } else {
            ctx.request_repaint_after(SETTLE);
        }
    }
}

fn play(state: &mut AppState, ctx: &egui::Context) {
    if state.runtime.sky_align.playing {
        let now = state.frame.time;
        if now >= state.runtime.sky_align.next_at {
            step_walk(state, 1);
        }
        let left = (state.runtime.sky_align.next_at - now).clamp(0.02, 30.0);
        ctx.request_repaint_after(Duration::from_secs_f64(left));
    }
}

/// The report of the map as it is now, checked here and now when it is out of date (MCP, scripts).
pub fn ensure(state: &mut AppState) -> Result<Arc<SkyAlignReport>, SkyAlignError> {
    if fix_shown(state)
        && let Some(r) = state.runtime.sky_align.report.clone()
    {
        return Ok(r);
    }
    let key = key_of(state);
    if state.runtime.sky_align.key != Some(key) {
        state.runtime.sky_align.run = None;
        match SkyAlignJob::new(state, &options(state)) {
            Ok(job) => {
                let result = job.run(&AtomicBool::new(false));
                set_result(state, Some(Arc::new(job)), key, result);
            }
            Err(e) => set_result(state, None, key, Err(e)),
        }
    }
    let rt = &state.runtime.sky_align;
    rt.report.clone().ok_or(rt.error.unwrap_or(SkyAlignError::Cancelled))
}

/// Stops about `spacing` units apart along the open edge, walked from the nearest to the nearest: the edge of a map
/// with rivers and cliffs comes as many short pieces.
pub fn walk_stops(samples: &[EdgeSample], spacing: f64) -> Vec<usize> {
    let far = |a: usize, b: usize| samples[a].world_pos.truncate().distance(samples[b].world_pos.truncate());
    let mut kept: Vec<usize> = Vec::new();
    for (i, s) in samples.iter().enumerate() {
        let twice = |k: &usize| far(*k, i) < spacing * 0.9 && samples[*k].outward.dot(s.outward) > 0.0;
        if s.status != EdgeStatus::Closed && !kept.iter().any(twice) {
            kept.push(i);
        }
    }
    let mut out = Vec::with_capacity(kept.len());
    while let Some(k) = out.last().map_or((!kept.is_empty()).then_some(0), |l| {
        (0..kept.len()).min_by(|a, b| far(kept[*a], *l).total_cmp(&far(kept[*b], *l)))
    }) {
        out.push(kept.remove(k));
    }
    out
}

/// The height of the map's ground under `p`, looking down from a little above it.
fn ground_under(state: &AppState, p: DVec3) -> Option<f64> {
    let sky = state.shown_sky();
    let filter = |o: ObjRef| match o {
        ObjRef::Solid(id) => sky.as_ref().is_none_or(|s| !s.room.solids.contains(&id)),
        ObjRef::Entity(_) => false,
    };
    let hidden = |m: &str| m.trim().to_ascii_lowercase().starts_with("tools/");
    let opts = PickOptions {
        include_entities: false,
        filter: Some(&filter),
        face_hidden: Some(&hidden),
        max_distance: 4096.0,
        ..PickOptions::default()
    };
    let ray = Ray::new(p + DVec3::Z * 512.0, -DVec3::Z);
    state.doc.pick_ray(&ray, &opts, &|_| None).filter(|h| h.normal.z > 0.3).map(|h| h.point.z)
}

/// The edge sample nearest to `p`, one with an open view when there is one.
fn nearest_sample(report: &SkyAlignReport, p: DVec3) -> Option<&EdgeSample> {
    let d = |s: &&EdgeSample| s.world_pos.truncate().distance_squared(p.truncate());
    let open = report.samples.iter().filter(|s| s.status != EdgeStatus::Closed);
    open.min_by(|a, b| d(a).total_cmp(&d(b))).or_else(|| report.samples.iter().min_by(|a, b| d(a).total_cmp(&d(b))))
}

/// Eye and target of a player who stands a little inside the edge and looks out at it.
pub fn edge_viewpoint(state: &AppState, s: &EdgeSample, target: Option<DVec3>) -> (DVec3, DVec3) {
    let out = DVec3::new(s.outward.x, s.outward.y, 0.0).normalize_or(DVec3::X);
    let step = s.delta.unwrap_or(0.0).abs();
    let back = (step * 1.5).clamp(256.0, 768.0);
    let foot = s.world_pos - out * back;
    let z = ground_under(state, foot).unwrap_or(s.world_pos.z);
    let eye = foot.truncate().extend(z + EYE);
    let mid = s.world_pos + out * 64.0 + DVec3::Z * (s.delta.unwrap_or(0.0) * 0.5).clamp(-512.0, 512.0);
    (eye, target.unwrap_or(mid))
}

fn look(state: &mut AppState, eye: DVec3, target: DVec3) -> bool {
    if !eye.is_finite() || !target.is_finite() {
        return false;
    }
    state.cameras.cam3d.pos = eye;
    state.cameras.cam3d.look_at(target);
    state.cameras.center_2d(target);
    true
}

/// Where the camera goes for a finding: (eye, target). `close`: near it, for work with the sky in place;
/// else from player height at the edge of the map.
pub fn finding_viewpoint(state: &AppState, report: &SkyAlignReport, f: &Finding, close: bool) -> (DVec3, DVec3) {
    let sample = nearest_sample(report, f.world_pos);
    if close {
        let radius = (f.extent.size().length() * 0.5).clamp(96.0, 1536.0);
        let out = sample.map_or(DVec3::X, |s| DVec3::new(s.outward.x, s.outward.y, 0.0).normalize_or(DVec3::X));
        return (f.world_pos - out * radius * 2.2 + DVec3::Z * radius * 0.8, f.world_pos);
    }
    let Some(s) = sample else { return (f.world_pos + DVec3::new(-512.0, 0.0, 256.0), f.world_pos) };
    let far = s.world_pos.truncate().distance(f.world_pos.truncate());
    let target = (f.kind.at_edge() && far < 256.0).then_some(None).unwrap_or(Some(f.world_pos));
    if f.kind == FindingKind::SkyPropInsideMap && far > 768.0 {
        let to_edge = (f.world_pos - s.world_pos).truncate().normalize_or(glam::DVec2::X).extend(0.0);
        let foot = f.world_pos + to_edge * 512.0;
        let z = ground_under(state, foot).unwrap_or(f.world_pos.z);
        return (foot.truncate().extend(z + EYE), f.world_pos);
    }
    edge_viewpoint(state, s, target)
}

/// Chooses finding `index` and flies to it.
pub fn go_to_finding(state: &mut AppState, index: usize, close: bool) -> bool {
    let Some(report) = state.runtime.sky_align.report.clone() else { return false };
    let Some(f) = report.findings.get(index) else { return false };
    let (eye, target) = finding_viewpoint(state, &report, f, close);
    if close && !state.settings.sky_align.in_place {
        state.settings.sky_align.in_place = true;
        state.settings_dirty = true;
    }
    let rt = &mut state.runtime.sky_align;
    rt.selected = Some(index);
    rt.playing = false;
    rt.version += 1;
    look(state, eye, target)
}

/// Goes to stop `stop` of the walk around the edge.
pub fn go_to_stop(state: &mut AppState, stop: usize) -> bool {
    let rt = &state.runtime.sky_align;
    let Some(report) = rt.report.clone() else { return false };
    let Some(s) = rt.stops.get(stop).and_then(|i| report.samples.get(*i)) else { return false };
    let (eye, target) = edge_viewpoint(state, s, None);
    let wait = state.settings.sky_align.walk_seconds();
    let now = state.frame.time;
    let rt = &mut state.runtime.sky_align;
    rt.stop = Some(stop);
    rt.next_at = now + wait;
    look(state, eye, target)
}

/// Next (or previous) stop, round and round.
pub fn step_walk(state: &mut AppState, by: isize) -> bool {
    let rt = &state.runtime.sky_align;
    let n = rt.stops.len();
    if n == 0 {
        return false;
    }
    let next = match rt.stop {
        Some(i) => (i as isize + by).rem_euclid(n as isize) as usize,
        None => 0,
    };
    go_to_stop(state, next)
}

/// Next (or previous) finding in the list.
pub fn step_finding(state: &mut AppState, by: isize) -> bool {
    let rt = &state.runtime.sky_align;
    let n = rt.report.as_ref().map_or(0, |r| r.findings.len());
    if n == 0 {
        return false;
    }
    let next = match rt.selected {
        Some(i) => (i as isize + by).rem_euclid(n as isize) as usize,
        None => 0,
    };
    go_to_finding(state, next, false)
}

/// The fixes offered for a kind of finding, best first.
pub fn fixes_for(kind: FindingKind) -> &'static [SkyFixKind] {
    match kind {
        FindingKind::WrongScaleOrCamera => &[SkyFixKind::OffsetGround, SkyFixKind::OffsetCamera],
        FindingKind::StepUp | FindingKind::StepDown => &[SkyFixKind::MatchEdge],
        FindingKind::Gap | FindingKind::HoleInSky => &[SkyFixKind::FillHoles],
        FindingKind::FloatingSkyProp | FindingKind::SunkSkyProp | FindingKind::MisplacedSkyProp => &[SkyFixKind::DropProps],
        FindingKind::SkyBelowHorizon => &[SkyFixKind::FillHoles],
        FindingKind::SkyInFrontOfMap => &[SkyFixKind::MatchEdge],
        FindingKind::SkyPropInsideMap => &[SkyFixKind::RemoveInsideProps],
        FindingKind::WaterBreak => &[SkyFixKind::MatchWater],
        FindingKind::SkyCliff => &[SkyFixKind::MatchEdge],
        _ => &[],
    }
}

/// Plans a fix and draws what it would do. None: the report is out of date.
pub fn preview_fix(state: &mut AppState, request: SkyFixRequest) -> Option<usize> {
    cancel_fix(state);
    if out_of_date(state) {
        state.runtime.sky_align.refresh = true;
        return None;
    }
    let (job, report) = (state.runtime.sky_align.job.clone()?, state.runtime.sky_align.report.clone()?);
    let plan = job.plan(state, &report, &request);
    let n = plan.len();
    let (revision, map) = (state.doc.scene_revision(), state.sidecar.serial());
    let rt = &mut state.runtime.sky_align;
    rt.preview = Some(FixPreview { request, plan, revision, map, shown: None, tried: false, all: None });
    rt.version += 1;
    Some(n)
}

const FIX_LABEL: &str = "Fix sky alignment";

/// The previewed fix is in the map for a look.
pub fn fix_shown(state: &AppState) -> bool {
    let (revision, map) = (state.doc.scene_revision(), state.sidecar.serial());
    state.runtime.sky_align.preview.as_ref().is_some_and(|p| p.map == map && p.shown == Some(revision))
}

/// Before / with the fix, from the same camera: puts the previewed fix in the map, or takes it out again and
/// leaves the map exactly as it was. Nothing is kept until [`apply_preview`].
pub fn show_fix(state: &mut AppState, on: bool) -> Result<bool, String> {
    if fix_shown(state) == on {
        return Ok(on);
    }
    let revision = state.doc.scene_revision();
    let map = state.sidecar.serial();
    let Some(p) = state.runtime.sky_align.preview.clone().filter(|p| p.map == map) else { return Ok(false) };
    if on {
        if p.revision != revision {
            state.runtime.sky_align.refresh = true;
            return Err(t!("skyalign.changed_meanwhile").to_owned());
        }
        if state.doc.redo_label() == Some(FIX_LABEL) && p.tried {
            state.doc.redo();
        } else if p.all.is_some() {
            let opts = options(state);
            repair_all(state, &opts)?;
        } else {
            state.doc.apply_sky_fix(&p.plan, FIX_LABEL, Some(VISGROUP)).map_err(|e| e.to_string())?;
        }
    } else {
        // Selection steps made meanwhile lie on top of the fix (the scene itself has not changed since).
        for _ in 0..256 {
            let fix = state.doc.undo_label() == Some(FIX_LABEL);
            if !state.doc.undo() || fix {
                break;
            }
        }
    }
    let now = state.doc.scene_revision();
    let rt = &mut state.runtime.sky_align;
    rt.version += 1;
    if let Some(q) = rt.preview.as_mut() {
        q.shown = on.then_some(now);
        q.tried = true;
        if !on {
            // The map is the one the plan and the report were made for, only its revision went on.
            q.revision = now;
            if let Some(k) = rt.key.as_mut().filter(|k| k.revision == p.revision) {
                k.revision = now;
            }
        }
    }
    Ok(on)
}

fn repair_all(state: &mut AppState, opts: &SkyAlignOptions) -> Result<crate::sky_align::RepairAll, String> {
    let choice = crate::sky_align::RepairOptions { cliffs: true, plant: state.settings.sky_align.plant };
    crate::sky_align::repair_all_with(state, opts, Some(VISGROUP), FIX_LABEL, choice, true)
}

/// Runs every repair and shows the map with all of them, to be compared, kept or dropped like one fix.
/// Returns the number of changed objects.
pub fn preview_all(state: &mut AppState) -> Result<usize, String> {
    cancel_fix(state);
    if state.runtime.sky_align.report.is_none() || out_of_date(state) {
        ensure(state).map_err(|e| error_text(e).to_owned())?;
    }
    let opts = options(state);
    let revision = state.doc.scene_revision();
    let done = repair_all(state, &opts)?;
    let n = done.steps.iter().map(|(_, n)| n).sum();
    let now = state.doc.scene_revision();
    let mut plan = hp_editor::sky_align::SkyFixPlan { skipped: done.skipped.clone(), ..Default::default() };
    plan.preview.clear();
    let map = state.sidecar.serial();
    let rt = &mut state.runtime.sky_align;
    rt.preview = Some(FixPreview {
        request: SkyFixRequest::new(SkyFixKind::MatchEdge),
        plan,
        revision,
        map,
        shown: (n > 0).then_some(now),
        tried: true,
        all: Some(Arc::new(done)),
    });
    if n == 0
        && let Some(p) = rt.preview.as_mut()
    {
        p.revision = now;
    }
    rt.version += 1;
    Ok(n)
}

/// Findings a player can probably see.
pub fn visible_count(r: &SkyAlignReport) -> usize {
    r.findings.iter().filter(|f| f.severity > hp_editor::sky_align::FindingSeverity::Low).count()
}

/// Drops the previewed fix and takes it out of the map when it was shown.
pub fn cancel_fix(state: &mut AppState) {
    if fix_shown(state) {
        let _ = show_fix(state, false);
    }
    let rt = &mut state.runtime.sky_align;
    if rt.preview.take().is_some() {
        rt.version += 1;
    }
}

/// Keeps the previewed fix: one undo step. Returns the number of changed objects.
pub fn apply_preview(state: &mut AppState) -> Result<usize, String> {
    let staged = crate::review::staging_on(state);
    if fix_shown(state) && !staged {
        state.runtime.sky_align.version += 1;
        state.runtime.sky_align.refresh = true;
        state.runtime.health.recheck = true;
        return Ok(state.runtime.sky_align.preview.take().map_or(0, |p| p.changes()));
    }
    show_fix(state, false)?;
    let Some(p) = state.runtime.sky_align.preview.take() else { return Ok(0) };
    state.runtime.sky_align.version += 1;
    if p.revision != state.doc.scene_revision() {
        state.runtime.sky_align.refresh = true;
        return Err(t!("skyalign.changed_meanwhile").to_owned());
    }
    let (r, _) = crate::review::run_fix(
        state,
        crate::review::Source::SmartSeamless,
        "sky_alignment_fix",
        t!("skyalign.title"),
        |s| {
            if p.all.is_none() {
                return s.doc.apply_sky_fix(&p.plan, FIX_LABEL, Some(VISGROUP)).map_err(|e| e.to_string());
            }
            let opts = options(s);
            repair_all(s, &opts)
                .map(|a| a.steps.iter().map(|(_, n)| n).sum())
        },
    );
    state.runtime.health.recheck = true;
    state.runtime.sky_align.refresh = true;
    r
}

/// `210`, `4,200` stays short: heights are shown as whole units.
pub fn units(v: f64) -> String {
    format!("{:.0}", v.abs())
}

fn side_key(outward: DVec3) -> usize {
    match (outward.x.abs() > outward.y.abs(), outward.x > 0.0, outward.y > 0.0) {
        (true, true, _) => 0,
        (true, false, _) => 1,
        (false, _, true) => 2,
        (false, _, false) => 3,
    }
}

const SIDES: [&str; 4] = ["skyalign.side.east", "skyalign.side.west", "skyalign.side.north", "skyalign.side.south"];

pub fn side_name(outward: DVec3) -> &'static str {
    t!(SIDES[side_key(outward)])
}

/// "200 units too high along the north edge": the side of the map where `status` is most common.
fn step_sentence(report: &SkyAlignReport, status: EdgeStatus) -> Option<String> {
    let mut hit: [Vec<f64>; 4] = Default::default();
    let mut open = [0usize; 4];
    for s in report.samples.iter().filter(|s| s.status != EdgeStatus::Closed) {
        let i = side_key(s.outward);
        open[i] += 1;
        if s.status == status {
            hit[i].push(s.delta.unwrap_or(0.0).abs());
        }
    }
    let i = (0..4).max_by_key(|i| hit[*i].len()).filter(|i| !hit[*i].is_empty())?;
    let list = &mut hit[i];
    list.sort_by(f64::total_cmp);
    let median = units(list[list.len() / 2]);
    let share = list.len() * 100 / open[i].max(1);
    let side = t!(SIDES[i]);
    let up = status == EdgeStatus::StepUp;
    Some(if share >= 80 {
        tf!(if up { "skyalign.sum.up_all" } else { "skyalign.sum.down_all" }, median, side)
    } else {
        tf!(if up { "skyalign.sum.up_part" } else { "skyalign.sum.down_part" }, median, share.max(1), side)
    })
}

/// The one sentence at the top of the window.
pub fn summary(report: &SkyAlignReport) -> String {
    let mut parts: Vec<String> = Vec::new();
    let whole = report.worst(FindingKind::WrongScaleOrCamera);
    if let Some(f) = whole {
        parts.push(tf!(if f.value >= 0.0 { "skyalign.sum.whole_up" } else { "skyalign.sum.whole_down" }, units(f.value)));
    } else {
        parts.extend(step_sentence(report, EdgeStatus::StepUp));
        parts.extend(step_sentence(report, EdgeStatus::StepDown));
    }
    let steps = parts.len();
    let open = report.samples.iter().filter(|s| s.status != EdgeStatus::Closed).count();
    let bare = report.samples.iter().filter(|s| matches!(s.status, EdgeStatus::NoSky | EdgeStatus::Gap)).count();
    if bare > 0 {
        parts.push(tf!("skyalign.sum.bare", (bare * 100 / open.max(1)).max(1)));
    }
    for (kind, key) in [
        (FindingKind::HoleInSky, "skyalign.sum.holes"),
        (FindingKind::WaterBreak, "skyalign.sum.water"),
        (FindingKind::SkyCliff, "skyalign.sum.cliffs"),
        (FindingKind::SkyAboveWorld, "skyalign.sum.above"),
        (FindingKind::UnsewnSkySeam, "skyalign.sum.unsewn"),
        (FindingKind::FloatingSkyProp, "skyalign.sum.floating"),
        (FindingKind::SunkSkyProp, "skyalign.sum.sunk"),
        (FindingKind::SkyPropInsideMap, "skyalign.sum.inside"),
        (FindingKind::MisplacedSkyProp, "skyalign.sum.misplaced"),
        (FindingKind::SkyBelowHorizon, "skyalign.sum.slot"),
        (FindingKind::SkyInFrontOfMap, "skyalign.sum.in_front"),
    ] {
        let n = report.count(kind);
        if n > 0 {
            parts.push(tf!(key, n));
        }
    }
    if report.count(FindingKind::OutsideRoom) > 0 {
        parts.push(t!("skyalign.sum.room").to_owned());
    }
    let rest = parts.split_off(steps);
    let mut counts = rest.join("; ");
    if let Some(first) = counts.chars().next() {
        counts.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        parts.push(counts);
    }
    if parts.is_empty() { t!("skyalign.sum.good").to_owned() } else { format!("{}.", parts.join(". ")) }
}

fn model_name(state: &AppState, f: &Finding) -> String {
    f.objects
        .iter()
        .find_map(|o| match o {
            ObjRef::Entity(id) => state.doc.scene().entity(*id)?.entity.get("model").map(|m| {
                let name = m.rsplit(['/', '\\']).next().unwrap_or(m);
                name.trim_end_matches(".mdl").to_owned()
            }),
            ObjRef::Solid(_) => None,
        })
        .unwrap_or_else(|| "?".to_owned())
}

/// One finding in plain words.
pub fn describe(state: &AppState, f: &Finding) -> String {
    let v = units(f.value);
    let size = f.extent.size();
    match f.kind {
        FindingKind::WrongScaleOrCamera if f.value < 0.0 => tf!("skyalign.sum.whole_down", v),
        FindingKind::WrongScaleOrCamera => tf!("skyalign.sum.whole_up", v),
        FindingKind::Gap => tf!("skyalign.say.gap", v, units(size.x.max(size.y))),
        FindingKind::HoleInSky => tf!("skyalign.say.hole", units(size.x), units(size.y)),
        FindingKind::StepUp => tf!("skyalign.say.step_up", v, units(size.x.max(size.y))),
        FindingKind::StepDown => tf!("skyalign.say.step_down", v, units(size.x.max(size.y))),
        FindingKind::SkyCliff => tf!("skyalign.say.cliff", v),
        FindingKind::SkyAboveWorld => tf!("skyalign.say.above", v),
        FindingKind::UnsewnSkySeam => tf!("skyalign.say.unsewn", v),
        FindingKind::FloatingSkyProp => tf!("skyalign.say.floating", model_name(state, f), v),
        FindingKind::SunkSkyProp => tf!("skyalign.say.sunk", model_name(state, f), v),
        FindingKind::SkyPropInsideMap => tf!("skyalign.say.inside", model_name(state, f)),
        FindingKind::WaterBreak if f.notes.contains(&FindingNote::GroundOverWater) => tf!("skyalign.say.lip", v),
        FindingKind::WaterBreak if f.notes.contains(&FindingNote::MapWaterEnds) => tf!("skyalign.say.map_water", v),
        FindingKind::WaterBreak => tf!("skyalign.say.water", v),
        FindingKind::MisplacedSkyProp if f.notes.contains(&FindingNote::InWater) => {
            tf!("skyalign.say.in_water", model_name(state, f))
        }
        FindingKind::MisplacedSkyProp if f.notes.contains(&FindingNote::AtTheEdge) => {
            tf!("skyalign.say.on_rim", model_name(state, f))
        }
        FindingKind::MisplacedSkyProp => tf!("skyalign.say.on_slope", model_name(state, f), v),
        FindingKind::SkyBelowHorizon => t!("skyalign.say.slot").to_owned(),
        FindingKind::SkyInFrontOfMap => tf!("skyalign.say.in_front", v),
        FindingKind::OutsideRoom => t!("skyalign.say.room").to_owned(),
    }
}

pub fn title() -> &'static str {
    t!("skyalign.title")
}

/// What the window says when the map changed since the check or the preview.
pub fn changed_text() -> &'static str {
    t!("skyalign.changed_meanwhile")
}

pub fn kind_name(kind: FindingKind) -> &'static str {
    t!(&format!("skyalign.kind.{}", kind.name()))
}

pub fn error_text(e: SkyAlignError) -> &'static str {
    match e {
        SkyAlignError::NoSkyCamera => t!("skyalign.err.no_camera"),
        SkyAlignError::NotASkyCamera => t!("skyalign.err.not_camera"),
        SkyAlignError::NoWorldGround => t!("skyalign.err.no_ground"),
        SkyAlignError::Cancelled => t!("skyalign.err.cancelled"),
    }
}

fn sample_block(min: [f64; 3], max: [f64; 3], material: &str) -> String {
    let (a, b) = (min, max);
    let planes = [
        ([a[0], b[1], b[2]], [b[0], b[1], b[2]], [b[0], a[1], b[2]]),
        ([a[0], a[1], a[2]], [b[0], a[1], a[2]], [b[0], b[1], a[2]]),
        ([a[0], b[1], b[2]], [a[0], a[1], b[2]], [a[0], a[1], a[2]]),
        ([b[0], b[1], a[2]], [b[0], a[1], a[2]], [b[0], a[1], b[2]]),
        ([b[0], b[1], b[2]], [a[0], b[1], b[2]], [a[0], b[1], a[2]]),
        ([b[0], a[1], a[2]], [a[0], a[1], a[2]], [a[0], a[1], b[2]]),
    ];
    let p = |v: [f64; 3]| format!("({} {} {})", v[0], v[1], v[2]);
    let sides: String = planes
        .iter()
        .map(|(x, y, z)| {
            format!(
                "side {{ \"plane\" \"{} {} {}\" \"material\" \"{material}\" \"uaxis\" \"[1 0 0 0] 0.25\" \"vaxis\" \"[0 -1 0 0] 0.25\" }}\n",
                p(*x), p(*y), p(*z)
            )
        })
        .collect();
    format!("solid {{\n{sides}}}\n")
}

/// A floor 1024 units wide with its top at z 0, and a sky room whose ground stands `high` world units above it
/// and reaches 2048 units out. For tests.
pub fn sample_vmf(high: f64) -> String {
    let sky = "TOOLS/TOOLSSKYBOX";
    let mut world = sample_block([-512.0, -512.0, -16.0], [512.0, 512.0, 0.0], "DEV/FLOOR");
    let (r, z) = (136.0, -8000.0);
    world += &sample_block([-128.0, -128.0, z - 4.0 + high / 16.0], [128.0, 128.0, z + high / 16.0], "DEV/SKYGROUND");
    for (a, b) in [
        ([-r, -r, z - 72.0], [r, r, z - 64.0]),
        ([-r, -r, z + 64.0], [r, r, z + 72.0]),
        ([-r, -r, z - 64.0], [-r + 8.0, r, z + 64.0]),
        ([r - 8.0, -r, z - 64.0], [r, r, z + 64.0]),
        ([-r + 8.0, -r, z - 64.0], [r - 8.0, -r + 8.0, z + 64.0]),
        ([-r + 8.0, r - 8.0, z - 64.0], [r - 8.0, r, z + 64.0]),
    ] {
        world += &sample_block(a, b, sky);
    }
    format!(
        "world {{ \"classname\" \"worldspawn\"\n{world}}}\nentity {{ \"id\" \"900\" \"classname\" \"sky_camera\" \"scale\" \"16\" \"origin\" \"0 0 {z}\" }}\n"
    )
}

/// Findings that belong to a point of the edge.
trait AtEdge {
    fn at_edge(self) -> bool;
}

impl AtEdge for FindingKind {
    fn at_edge(self) -> bool {
        matches!(self, FindingKind::StepUp | FindingKind::StepDown | FindingKind::Gap)
    }
}

pub const TR: TrTable = &[
    ("skyalign.title", "Sky alignment", "Alignement du ciel"),
    ("shell.undo.fix_sky_alignment", "Fix sky alignment", "Correction de l'alignement du ciel"),
    ("skyalign.changed_meanwhile", "The map changed since the preview: checking again", "La map a changé depuis l'aperçu : nouvelle vérification"),
    ("skyalign.fix_kept", "The map was edited with the sky fix shown: the fix stays, as an undo step of its own", "La map a été modifiée pendant l'affichage de la correction du ciel : la correction reste, comme étape d'annulation à part"),
    ("skyalign.side.east", "east", "est"),
    ("skyalign.side.west", "west", "ouest"),
    ("skyalign.side.north", "north", "nord"),
    ("skyalign.side.south", "south", "sud"),
    ("skyalign.sum.good", "The 3D skybox continues the map: no visible step, gap or floating prop found.", "La skybox 3D prolonge la map : aucune marche, aucun trou ni prop flottant trouvé."),
    ("skyalign.sum.whole_up", "The whole sky ground is {0} units too high", "Tout le sol du ciel est {0} unités trop haut"),
    ("skyalign.sum.whole_down", "The whole sky ground is {0} units too low", "Tout le sol du ciel est {0} unités trop bas"),
    ("skyalign.sum.up_all", "The sky ground is {0} units too high all along the {1} edge", "Le sol du ciel est {0} unités trop haut tout le long du bord {1}"),
    ("skyalign.sum.down_all", "The sky ground is {0} units too low all along the {1} edge", "Le sol du ciel est {0} unités trop bas tout le long du bord {1}"),
    ("skyalign.sum.up_part", "The sky ground is {0} units too high along {1}% of the {2} edge", "Le sol du ciel est {0} unités trop haut sur {1} % du bord {2}"),
    ("skyalign.sum.down_part", "The sky ground is {0} units too low along {1}% of the {2} edge", "Le sol du ciel est {0} unités trop bas sur {1} % du bord {2}"),
    ("skyalign.sum.bare", "no sky ground beyond {0}% of the edge", "pas de sol du ciel au-delà de {0} % du bord"),
    ("skyalign.sum.holes", "missing tiles: {0}", "tuiles manquantes : {0}"),
    ("skyalign.sum.water", "rivers that break off or change height: {0}", "rivières interrompues ou à une autre hauteur : {0}"),
    ("skyalign.say.water", "Water that leaves the map does not go on in the sky: {0} units", "L'eau qui quitte la map ne continue pas dans le ciel : {0} unités"),
    ("skyalign.kind.water_break", "Water breaks off at the edge", "Eau interrompue au bord"),
    ("skyalign.sum.misplaced", "sky trees and props in water, on the rim or on cliffs: {0}", "arbres et props du ciel dans l'eau, sur le bord ou sur des falaises : {0}"),
    ("skyalign.sum.slot", "slots that show sky below the horizon: {0}", "fentes laissant voir le ciel sous l'horizon : {0}"),
    ("skyalign.say.lip", "Sky ground {0} units above the river it crosses", "Sol du ciel {0} unités au-dessus de la rivière qu'il traverse"),
    ("skyalign.say.in_water", "{0}: stands in the river", "{0} : se trouve dans la rivière"),
    ("skyalign.say.on_rim", "{0}: stands across the rim of the map", "{0} : se trouve à cheval sur le bord de la map"),
    ("skyalign.say.on_slope", "{0}: stands on ground {1} degrees steep", "{0} : se trouve sur un sol incliné à {1} degrés"),
    ("skyalign.say.slot", "Sky below the horizon, seen through a slot in the ground", "Du ciel sous l'horizon, vu par une fente dans le sol"),
    ("skyalign.kind.misplaced_sky_prop", "Sky trees where none would stand", "Arbres du ciel mal placés"),
    ("skyalign.sum.in_front", "sky hills in front of parts of the map: {0}", "collines du ciel devant des parties de la map : {0}"),
    ("skyalign.say.in_front", "Sky ground {0} units too high: parts of the map behind it show through", "Sol du ciel {0} unités trop haut : des parties de la map situées derrière se voient au travers"),
    ("skyalign.say.map_water", "The map's own river stops {0} units short of the edge", "La rivière de la map s'arrête {0} unités avant le bord"),
    ("skyalign.kind.sky_in_front_of_map", "Sky ground in front of the map", "Sol du ciel devant la map"),
    ("skyalign.kind.sky_below_horizon", "Sky below the horizon", "Ciel sous l'horizon"),
    ("skyalign.sum.cliffs", "steep sky cliffs: {0}", "falaises abruptes du ciel : {0}"),
    ("skyalign.sum.above", "places where the sky ground covers the map: {0}", "endroits où le sol du ciel couvre la map : {0}"),
    ("skyalign.sum.unsewn", "open joins between sky tiles: {0}", "jonctions ouvertes entre tuiles du ciel : {0}"),
    ("skyalign.sum.floating", "floating trees and props: {0}", "arbres et props flottants : {0}"),
    ("skyalign.sum.sunk", "sunk trees and props: {0}", "arbres et props enfoncés : {0}"),
    ("skyalign.sum.inside", "sky props inside the map: {0}", "props du ciel dans la map : {0}"),
    ("skyalign.sum.room", "the sky room is not closed", "la salle du ciel n'est pas fermée"),
    ("skyalign.say.gap", "No sky ground, {1} units long and {0} wide", "Pas de sol du ciel, {1} unités de long et {0} de large"),
    ("skyalign.say.hole", "Missing sky ground, {0} x {1} units", "Sol du ciel manquant, {0} x {1} unités"),
    ("skyalign.say.step_up", "{0} units too high, {1} units long", "{0} unités trop haut, sur {1} unités de long"),
    ("skyalign.say.step_down", "{0} units too low, {1} units long", "{0} unités trop bas, sur {1} unités de long"),
    ("skyalign.say.cliff", "Steep sky ground, {0} units high", "Sol du ciel abrupt, {0} unités de haut"),
    ("skyalign.say.above", "Sky ground {0} units above the map's ground: the map is baked black there", "Sol du ciel {0} unités au-dessus du sol de la map : la map y est calculée en noir"),
    ("skyalign.say.unsewn", "Two sky tiles do not meet: {0} units open", "Deux tuiles du ciel ne se touchent pas : {0} unités d'écart"),
    ("skyalign.say.floating", "{0}: {1} units above the sky ground", "{0} : {1} unités au-dessus du sol du ciel"),
    ("skyalign.say.sunk", "{0}: {1} units under the sky ground", "{0} : {1} unités sous le sol du ciel"),
    ("skyalign.say.inside", "{0}: stands inside the map", "{0} : se trouve dans la map"),
    ("skyalign.say.room", "The sky room is not closed, or something of it lies outside", "La salle du ciel n'est pas fermée, ou un de ses éléments est dehors"),
    ("skyalign.kind.wrong_scale_or_camera", "Whole sky too high or too low", "Ciel entier trop haut ou trop bas"),
    ("skyalign.kind.gap", "No sky ground at the edge", "Pas de sol du ciel au bord"),
    ("skyalign.kind.hole_in_sky", "Missing sky tiles", "Tuiles du ciel manquantes"),
    ("skyalign.kind.step_up", "Sky ground too high", "Sol du ciel trop haut"),
    ("skyalign.kind.step_down", "Sky ground too low", "Sol du ciel trop bas"),
    ("skyalign.kind.sky_cliff", "Steep sky cliffs", "Falaises abruptes du ciel"),
    ("skyalign.kind.sky_above_world", "Sky ground covers the map", "Le sol du ciel couvre la map"),
    ("skyalign.kind.unsewn_sky_seam", "Open joins between sky tiles", "Jonctions ouvertes entre tuiles du ciel"),
    ("skyalign.kind.floating_sky_prop", "Floating trees and props", "Arbres et props flottants"),
    ("skyalign.kind.sunk_sky_prop", "Sunk trees and props", "Arbres et props enfoncés"),
    ("skyalign.kind.sky_prop_inside_map", "Sky props inside the map", "Props du ciel dans la map"),
    ("skyalign.kind.outside_room", "Sky room not closed", "Salle du ciel non fermée"),
    ("skyalign.err.no_camera", "This map has no 3D skybox (no sky_camera).", "Cette map n'a pas de skybox 3D (pas de sky_camera)."),
    ("skyalign.err.not_camera", "The previewed sky camera is gone.", "La sky_camera affichée n'existe plus."),
    ("skyalign.err.no_ground", "This map has no ground outside the sky room.", "Cette map n'a pas de sol en dehors de la salle du ciel."),
    ("skyalign.err.cancelled", "The check was stopped.", "La vérification a été arrêtée."),
    ("skyalign.legend.ok", "fits", "raccord"),
    ("skyalign.legend.small", "small step", "petite marche"),
    ("skyalign.legend.step", "big step (bar, units)", "grande marche (barre, unités)"),
    ("skyalign.legend.none", "no sky ground (dashes, hatching)", "pas de sol du ciel (tirets, hachures)"),
    ("skyalign.legend.floating", "floating prop (triangle up)", "prop flottant (triangle haut)"),
    ("skyalign.legend.sunk", "sunk prop (triangle down)", "prop enfoncé (triangle bas)"),
    ("skyalign.legend.no_ground", "no ground", "pas de sol"),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The state with the small map of `sample_vmf`.
    pub(crate) fn sky_map(high: f64) -> AppState {
        let mut state = crate::testing::test_state();
        state.doc = hp_editor::Document::from_map(hp_vmf::parse(&sample_vmf(high)).expect("vmf"));
        state
    }

    #[test]
    fn a_click_on_the_sky_in_place_takes_the_real_sky_brush() {
        let mut state = sky_map(64.0);
        let sky = state.shown_sky().expect("sky room");
        assert_eq!(sky.scale, 16.0);
        assert!((sky.to_world(sky.to_sky(DVec3::new(10.0, 20.0, 30.0))) - DVec3::new(10.0, 20.0, 30.0)).length() < 1e-6);
        let out = Ray::new(DVec3::new(1500.0, 0.0, 500.0), -DVec3::Z);
        assert!(!state.select_pick_all(&out).iter().any(|h| matches!(h.obj, ObjRef::Solid(id) if sky.room.solids.contains(&id)) && h.t < 1000.0));
        state.settings.sky_align.in_place = true;
        let hit = state.select_pick_all(&out).into_iter().next().expect("the sky ground is there");
        assert!((hit.point - DVec3::new(1500.0, 0.0, 64.0)).length() < 0.01, "{hit:?}");
        assert!(matches!(hit.obj, ObjRef::Solid(id) if sky.room.solids.contains(&id)));
        state.runtime.lab.player.active = true;
        assert!(!state.sky_in_place(), "the player view shows the game's own look");
    }

    #[test]
    fn the_world_wins_when_it_is_nearer() {
        let mut state = sky_map(-64.0);
        state.settings.sky_align.in_place = true;
        let sky = state.shown_sky().expect("sky room");
        let hits = state.select_pick_all(&Ray::new(DVec3::new(0.0, 0.0, 500.0), -DVec3::Z));
        assert!(matches!(hits[0].obj, ObjRef::Solid(id) if !sky.room.solids.contains(&id)), "{hits:?}");
    }

    fn sample(x: f64, y: f64, out: DVec3, delta: Option<f64>, status: EdgeStatus) -> EdgeSample {
        EdgeSample {
            world_pos: DVec3::new(x, y, 0.0),
            outward: out,
            world_z: Some(0.0),
            sky_z: delta,
            delta,
            status,
            visible: true,
        }
    }

    pub(crate) fn finding(kind: FindingKind, pos: DVec3, value: f64) -> Finding {
        Finding {
            kind,
            severity: hp_editor::sky_align::FindingSeverity::High,
            world_pos: pos,
            sky_pos: pos / 16.0,
            extent: hp_geom::Aabb::new(pos - DVec3::splat(64.0), pos + DVec3::splat(64.0)),
            value,
            objects: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// 1024 x 1024 map: the north edge 210 units too high, the east edge without sky ground, the rest fits.
    pub(crate) fn hand_made() -> SkyAlignReport {
        let mut samples = Vec::new();
        for i in 0..8 {
            let t = -448.0 + f64::from(i) * 128.0;
            samples.push(sample(t, 512.0, DVec3::Y, Some(210.0), EdgeStatus::StepUp));
        }
        for i in 0..8 {
            let t = 448.0 - f64::from(i) * 128.0;
            samples.push(sample(512.0, t, DVec3::X, None, EdgeStatus::NoSky));
        }
        for i in 0..8 {
            let t = 448.0 - f64::from(i) * 128.0;
            samples.push(sample(t, -512.0, -DVec3::Y, Some(2.0), EdgeStatus::Ok));
        }
        for i in 0..8 {
            let t = -448.0 + f64::from(i) * 128.0;
            samples.push(sample(-512.0, t, -DVec3::X, Some(0.0), EdgeStatus::Closed));
        }
        SkyAlignReport {
            camera: 900,
            space: hp_editor::sky_align::SkySpace { camera: DVec3::new(0.0, 0.0, -8000.0), scale: 16.0 },
            room: None,
            footprint: Vec::new(),
            samples,
            findings: vec![
                finding(FindingKind::StepUp, DVec3::new(0.0, 512.0, 100.0), 210.0),
                finding(FindingKind::HoleInSky, DVec3::new(0.0, 1500.0, 0.0), 16384.0),
                finding(FindingKind::FloatingSkyProp, DVec3::new(300.0, 1400.0, 300.0), 90.0),
            ],
            stats: Default::default(),
        }
    }

    #[test]
    fn the_summary_names_the_worst_side() {
        crate::register_translations();
        crate::i18n::with_lang(crate::i18n::Lang::En, || {
            let r = hand_made();
            let text = summary(&r);
            assert!(text.starts_with("The sky ground is 210 units too high all along the north edge"), "{text}");
            assert!(text.contains("No sky ground beyond 33% of the edge") && text.contains("missing tiles: 1"), "{text}");
            let good = SkyAlignReport { samples: r.samples[16..].to_vec(), findings: Vec::new(), ..r };
            assert_eq!(summary(&good), t!("skyalign.sum.good"));
        });
    }

    #[test]
    fn every_text_exists_in_three_languages() {
        crate::register_translations();
        assert!(crate::i18n::lint_table(TR).is_empty());
        for (k, _, _) in TR {
            assert!(crate::i18n::has_translation(k, crate::i18n::Lang::Ru), "missing ru {k}");
        }
        for k in FindingKind::ALL {
            assert!(crate::i18n::has_key(&format!("skyalign.kind.{}", k.name())), "{k:?}");
        }
    }

    #[test]
    fn findings_and_the_walk_are_seen_from_player_height_looking_out() {
        let mut state = sky_map(210.0);
        let key = key_of(&state);
        set_result(&mut state, None, key, Ok(hand_made()));
        assert!(!out_of_date(&state));
        assert!(go_to_finding(&mut state, 0, false));
        let cam = state.cameras.cam3d;
        assert_eq!(cam.pos.z, EYE, "64 units above the floor");
        assert!(cam.pos.y < 512.0 && cam.pos.y > 0.0 && cam.forward().y > 0.7, "inside, looking north: {cam:?}");
        assert!(!state.settings.sky_align.in_place);
        assert!(go_to_finding(&mut state, 2, true));
        assert!(state.settings.sky_align.in_place, "close up is only useful with the sky in place");
        assert!(!go_to_finding(&mut state, 9, false));
        // Stops skip the closed west side and are 512 units apart.
        let stops = state.runtime.sky_align.stops.clone();
        assert!(stops.len() >= 5 && stops.iter().all(|i| *i < 24), "{stops:?}");
        assert!(step_walk(&mut state, 1));
        assert_eq!(state.runtime.sky_align.stop, Some(0));
        assert!(step_walk(&mut state, -1));
        assert_eq!(state.runtime.sky_align.stop, Some(stops.len() - 1), "round and round");
        // The chosen finding is found again in the next report.
        let mut next = hand_made();
        next.findings.remove(1);
        set_result(&mut state, None, key, Ok(next));
        assert_eq!(state.runtime.sky_align.selected, Some(1));
    }

    /// A plan that raises the sky ground by two sky units.
    fn with_plan(state: &mut AppState) -> hp_editor::Id {
        let sky = state.shown_sky().expect("sky");
        let ground = *sky
            .room
            .solids
            .iter()
            .find(|id| state.doc.scene().solid(**id).is_some_and(|n| n.solid.sides[0].material == "DEV/SKYGROUND"))
            .expect("sky ground");
        let plan = hp_editor::sky_align::SkyFixPlan {
            moves: vec![(ObjRef::Solid(ground), DVec3::Z * 2.0)],
            ..Default::default()
        };
        state.runtime.sky_align.preview = Some(FixPreview {
            request: SkyFixRequest::new(SkyFixKind::OffsetGround),
            plan,
            revision: state.doc.scene_revision(),
            map: state.sidecar.serial(),
            shown: None,
            tried: false,
            all: None,
        });
        ground
    }

    #[test]
    fn before_and_with_the_fix_leave_the_map_as_it_was() {
        crate::register_translations();
        let mut state = sky_map(-32.0);
        let key = key_of(&state);
        set_result(&mut state, None, key, Ok(hand_made()));
        let ground = with_plan(&mut state);
        let z = |s: &AppState| s.doc.scene().solid(ground).unwrap().bounds.max.z;
        let (start, text, dirty) = (z(&state), state.doc.to_vmf_string(), state.doc.is_dirty());
        for _ in 0..3 {
            assert_eq!(show_fix(&mut state, true), Ok(true));
            assert!(fix_shown(&state) && (z(&state) - start - 2.0).abs() < 1e-9);
            assert_eq!(show_fix(&mut state, false), Ok(false));
            assert!(!fix_shown(&state));
            assert_eq!(state.doc.to_vmf_string(), text, "byte for byte the map from before");
            assert_eq!(state.doc.is_dirty(), dirty, "nothing to save because of it");
            assert!(!out_of_date(&state), "the report still counts: {:?} {:?}", state.runtime.sky_align.key, key_of(&state));
        }
        show_fix(&mut state, true).unwrap();
        cancel_fix(&mut state);
        assert_eq!((state.doc.to_vmf_string(), state.runtime.sky_align.preview.is_none()), (text, true));
        // Kept from the shown state: exactly one undo step.
        with_plan(&mut state);
        let steps = state.doc.history_len().0;
        show_fix(&mut state, true).unwrap();
        assert_eq!(apply_preview(&mut state), Ok(1));
        assert_eq!(state.doc.history_len().0, steps + 1);
        assert!((z(&state) - start - 2.0).abs() < 1e-9 && state.runtime.sky_align.refresh);
    }

    #[test]
    fn an_edit_made_while_the_fix_is_shown_is_never_undone() {
        crate::register_translations();
        let mut state = sky_map(-32.0);
        state.ui.show_sky_align = true;
        let key = key_of(&state);
        set_result(&mut state, None, key, Ok(hand_made()));
        with_plan(&mut state);
        show_fix(&mut state, true).unwrap();
        state.doc.create_point_entity("info_target", DVec3::ZERO, &[]).unwrap();
        let text = state.doc.to_vmf_string();
        assert!(!fix_shown(&state));
        cancel_fix(&mut state);
        tick(&mut state, &egui::Context::default());
        assert!(state.runtime.sky_align.preview.is_none());
        assert_eq!(state.doc.to_vmf_string(), text, "the edit and the fix under it stay");
    }
}
