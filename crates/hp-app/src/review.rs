//! CSEET: Review and approvals. With "Stage automatic fixes for review" on (Settings > Checks and automation),
//! automatic fixes (Smart ground, Smart Seamless, auto-nodraw, the model fixer and edict optimizer, Repair ids,
//! lighting fixes) and the AI's map edits while the AI permission mode is Ask do not change the map: each one
//! becomes a proposal, listed in the Review panel with a before/after ghost, counts and an evidence picture of
//! the 3D view. A proposal is approved (all or some of its changes, as one undo step, the changed objects going
//! into an "Approved: ..." visgroup) or rejected; every decision is logged in the map's sidecar.
//!
//! Features plug in with [`run_fix`] (or [`begin`] / [`finish`] around code that needs the whole state).
//! Nothing here depends on a game or a mod.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use glam::DVec3;
use hp_editor::proposal::{ApplyReport, Staged};
use hp_editor::{ObjRef, SelectOp};
use serde::{Deserialize, Serialize};

use crate::automation;
use crate::sidecar::SidecarSection;
use crate::state::AppState;

/// Decisions kept per map (the oldest go first).
pub const MAX_LOG: usize = 500;
/// Proposals waiting at most per map (the oldest are dropped, and logged as such).
pub const MAX_PENDING: usize = 200;
/// Prefix of the visgroup approved changes go into.
pub const APPROVED_VISGROUP_PREFIX: &str = "Approved: ";
/// Size of the evidence picture.
pub const EVIDENCE_SIZE: (u32, u32) = (320, 180);

/// What made a proposal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    SmartGround,
    SmartSeamless,
    AutoNodraw,
    ModelFix,
    EdictOptimizer,
    RepairIds,
    Lighting,
    Audio,
    ProblemFix,
    Mcp,
}

impl Source {
    pub const ALL: [Source; 10] = [
        Source::SmartGround,
        Source::SmartSeamless,
        Source::AutoNodraw,
        Source::ModelFix,
        Source::EdictOptimizer,
        Source::RepairIds,
        Source::Lighting,
        Source::Audio,
        Source::ProblemFix,
        Source::Mcp,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Source::SmartGround => "smart_ground",
            Source::SmartSeamless => "smart_seamless",
            Source::AutoNodraw => "auto_nodraw",
            Source::ModelFix => "model_fix",
            Source::EdictOptimizer => "edict_optimizer",
            Source::RepairIds => "repair_ids",
            Source::Lighting => "lighting",
            Source::Audio => "audio",
            Source::ProblemFix => "problem_fix",
            Source::Mcp => "mcp",
        }
    }

    pub fn parse(s: &str) -> Option<Source> {
        Self::ALL.into_iter().find(|x| x.id().eq_ignore_ascii_case(s.trim()))
    }

    /// English name, also the visgroup suffix (visgroup names are not translated: the map is shared).
    pub fn name(self) -> &'static str {
        match self {
            Source::SmartGround => "Smart ground",
            Source::SmartSeamless => "Smart Seamless",
            Source::AutoNodraw => "Auto nodraw",
            Source::ModelFix => "Model fixer",
            Source::EdictOptimizer => "Edict optimizer",
            Source::RepairIds => "Repair ids",
            Source::Lighting => "Lighting fixes",
            Source::Audio => "Audio fixes",
            Source::ProblemFix => "Problem fixes",
            Source::Mcp => "AI edits",
        }
    }

    pub fn label_key(self) -> String {
        format!("review.source.{}", self.id())
    }

    /// The source of an MCP tool that is an automatic fix (staged when the setting is on).
    pub fn of_tool(tool: &str) -> Option<Source> {
        Some(match tool {
            "smart_ground" | "drop_to_ground" => Source::SmartGround,
            "smart_sew" | "seamless_tiling" | "fix_terrain_tiling" => Source::SmartSeamless,
            "auto_nodraw" | "apply_nodraw" => Source::AutoNodraw,
            "model_fix_apply" => Source::ModelFix,
            "edict_optimize" | "edict_convert" => Source::EdictOptimizer,
            "repair_ids" => Source::RepairIds,
            "audit_lights" | "light_consistency" | "suggest_lightmap_scales" | "glow_sprites" => Source::Lighting,
            "ambient_suggest" | "sound_occlusion" => Source::Audio,
            "fix_problems" | "optimize_map" | "find_duplicate_brushes" => Source::ProblemFix,
            _ => return None,
        })
    }
}

/// A picture of the 3D view looking at the proposal (RGBA, `width` x `height`), and where it was saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Evidence {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub file: Option<PathBuf>,
}

/// One staged fix or edit waiting for a decision.
#[derive(Clone, Debug)]
pub struct Proposal {
    pub id: u64,
    pub source: Source,
    /// The tool or command that made it.
    pub tool: String,
    pub title: String,
    /// Unix seconds.
    pub created: u64,
    pub staged: Staged,
    /// Which changes are ticked for approval (all at first).
    pub checked: Vec<bool>,
    pub evidence: Option<Evidence>,
    /// The map it belongs to ([`crate::sidecar::Sidecar::serial`]).
    pub map: u64,
}

impl Proposal {
    pub fn chosen(&self) -> Vec<usize> {
        self.checked.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect()
    }

    pub fn visgroup(&self) -> String {
        format!("{APPROVED_VISGROUP_PREFIX}{}", self.source.name())
    }
}

/// One decision of the per-map history log.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decision {
    /// Unix seconds.
    pub when: u64,
    pub proposal: u64,
    pub source: String,
    pub tool: String,
    pub title: String,
    /// approved, partial, rejected or dropped.
    pub decision: String,
    pub items: usize,
    pub applied: usize,
    pub conflicts: usize,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// The `review` section of a map's sidecar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewLog {
    pub decisions: Vec<Decision>,
}

impl SidecarSection for ReviewLog {
    const NAME: &'static str = "review";
}

/// Who staged what, while a staging step is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staging {
    pub source: Source,
    pub tool: String,
}

#[derive(Debug, Default)]
pub struct ReviewRuntime {
    pub proposals: Vec<Proposal>,
    next_id: u64,
    pub staging: Option<Staging>,
    /// The proposal shown in the views (ghost) and in the panel.
    pub selected: Option<u64>,
    /// Proposals waiting for their evidence picture (taken by the app, which can render).
    pub evidence_wanted: Vec<u64>,
    /// Changes when the proposals change (panels and overlays redraw).
    pub serial: u64,
    /// The last proposal made, for callers that report it (MCP).
    pub last_made: Option<u64>,
    /// Show the Review panel.
    pub show_panel: bool,
    /// Stage the next AI tool call whatever it is (set by the MCP gate in Ask mode).
    pub stage_next: Option<Source>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether automatic fixes are staged for review on the open map.
pub fn staging_on(state: &AppState) -> bool {
    automation::toggle(state, automation::STAGE_FOR_REVIEW)
}

/// Opens a staging step for `source` (false when one cannot be opened: another edit is in progress).
pub fn begin(state: &mut AppState, source: Source, tool: &str) -> bool {
    if state.runtime.review.staging.is_some() || state.doc.begin_stage().is_err() {
        return false;
    }
    state.runtime.review.staging = Some(Staging { source, tool: tool.to_owned() });
    true
}

/// Whether a staging step is open (edits nest into it instead of being refused).
pub fn is_staging(state: &AppState) -> bool {
    state.runtime.review.staging.is_some() && state.doc.is_staging()
}

/// Closes the staging step: the map is put back and the changes become a proposal (none: `None`).
pub fn finish(state: &mut AppState, title: &str) -> Option<u64> {
    let staging = state.runtime.review.staging.take()?;
    let staged = state.doc.finish_stage();
    if staged.is_empty() {
        return None;
    }
    Some(add(state, staging.source, &staging.tool, title, staged))
}

/// Adds a proposal made elsewhere.
pub fn add(state: &mut AppState, source: Source, tool: &str, title: &str, staged: Staged) -> u64 {
    let map = state.sidecar.serial();
    let rt = &mut state.runtime.review;
    rt.next_id += 1;
    let id = rt.next_id;
    let title = if title.trim().is_empty() { source.name().to_owned() } else { title.trim().to_owned() };
    let checked = vec![true; staged.items.len()];
    rt.proposals.push(Proposal {
        id,
        source,
        tool: tool.to_owned(),
        title,
        created: now(),
        staged,
        checked,
        evidence: None,
        map,
    });
    rt.evidence_wanted.push(id);
    rt.last_made = Some(id);
    rt.serial += 1;
    rt.show_panel = true;
    let title_now = rt.proposals.last().map(|p| p.title.clone()).unwrap_or_default();
    state.notify(crate::Severity::Info, crate::tf!("review.staged", title_now));
    let rt = &mut state.runtime.review;
    let mine: Vec<u64> = rt.proposals.iter().filter(|p| p.map == map).map(|p| p.id).collect();
    let over = mine.len().saturating_sub(MAX_PENDING);
    for old in mine.into_iter().take(over) {
        let _ = decide(state, old, "dropped", 0, 0, "too many proposals waiting");
    }
    id
}

/// Runs `f` staged when the setting is on (and no other edit is open): the map is not changed, the changes
/// become a proposal whose id is returned beside `f`'s result. Otherwise runs `f` as usual.
pub fn run_fix<R>(
    state: &mut AppState,
    source: Source,
    tool: &str,
    title: &str,
    f: impl FnOnce(&mut AppState) -> R,
) -> (R, Option<u64>) {
    if !staging_on(state) || is_staging(state) || !begin(state, source, tool) {
        return (f(state), None);
    }
    let r = f(state);
    (r, finish(state, title))
}

/// The proposals of the open map, oldest first.
pub fn pending(state: &AppState) -> impl Iterator<Item = &Proposal> {
    let map = state.sidecar.serial();
    state.runtime.review.proposals.iter().filter(move |p| p.map == map)
}

pub fn get(state: &AppState, id: u64) -> Option<&Proposal> {
    pending(state).find(|p| p.id == id)
}

pub fn get_mut(state: &mut AppState, id: u64) -> Option<&mut Proposal> {
    let map = state.sidecar.serial();
    state.runtime.review.proposals.iter_mut().find(|p| p.id == id && p.map == map)
}

/// Ticks (or unticks) changes of a proposal for a partial approval.
pub fn set_checked(state: &mut AppState, id: u64, items: &[usize], on: bool) -> Result<(), String> {
    let p = get_mut(state, id).ok_or_else(|| format!("no proposal {id} for this map"))?;
    if let Some(bad) = items.iter().find(|i| **i >= p.checked.len()) {
        return Err(format!("proposal {id} has no change {bad} (it has {})", p.checked.len()));
    }
    for i in items {
        p.checked[*i] = on;
    }
    state.runtime.review.serial += 1;
    Ok(())
}

fn remove(state: &mut AppState, id: u64) -> Option<Proposal> {
    let rt = &mut state.runtime.review;
    let at = rt.proposals.iter().position(|p| p.id == id)?;
    if rt.selected == Some(id) {
        rt.selected = None;
    }
    rt.evidence_wanted.retain(|x| *x != id);
    rt.serial += 1;
    Some(rt.proposals.remove(at))
}

fn decide(state: &mut AppState, id: u64, decision: &str, applied: usize, conflicts: usize, note: &str) -> Option<Decision> {
    let p = remove(state, id)?;
    let d = Decision {
        when: now(),
        proposal: p.id,
        source: p.source.id().to_owned(),
        tool: p.tool.clone(),
        title: p.title.clone(),
        decision: decision.to_owned(),
        items: p.staged.items.len(),
        applied,
        conflicts,
        note: note.chars().take(500).collect(),
    };
    log_decision(state, d.clone());
    Some(d)
}

/// Adds a decision to the open map's history (kept in its sidecar).
pub fn log_decision(state: &mut AppState, d: Decision) {
    let mut log: ReviewLog = state.sidecar.get();
    log.decisions.push(d);
    let extra = log.decisions.len().saturating_sub(MAX_LOG);
    log.decisions.drain(..extra);
    state.sidecar.set(&log);
}

/// The open map's decisions, oldest first.
pub fn history(state: &AppState) -> Vec<Decision> {
    state.sidecar.get::<ReviewLog>().decisions
}

/// What an approval did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub report: ApplyReport,
    pub decision: Decision,
}

/// Approves a proposal: `only` its changes with these indices (`None`: the ticked ones), as one undo step, the
/// changed objects going into the proposal's "Approved: ..." visgroup. Changes not approved are rejected.
/// Changes whose object was edited since are left out unless `force`.
pub fn approve(state: &mut AppState, id: u64, only: Option<&[usize]>, force: bool, note: &str) -> Result<Approval, String> {
    if state.doc.in_transaction() {
        return Err("another edit is in progress; try again".to_owned());
    }
    let p = get(state, id).ok_or_else(|| format!("no proposal {id} for this map"))?;
    let chosen = only.map_or_else(|| p.chosen(), <[usize]>::to_vec);
    if chosen.is_empty() {
        return Err("no change is chosen: tick some, or reject the proposal".to_owned());
    }
    let label = format!("Approve: {}", p.title);
    let vg = p.visgroup();
    let staged = p.staged.clone();
    let total = staged.items.len();
    let report = state.doc.apply_staged(&staged, Some(&chosen), &label, Some(&vg), force).map_err(|e| e.to_string())?;
    let kind = if chosen.len() < total { "partial" } else { "approved" };
    let decision = decide(state, id, kind, report.applied, report.conflicts.len(), note)
        .ok_or_else(|| format!("no proposal {id}"))?;
    Ok(Approval { report, decision })
}

/// Rejects a proposal: the map is not changed.
pub fn reject(state: &mut AppState, id: u64, note: &str) -> Result<Decision, String> {
    get(state, id).ok_or_else(|| format!("no proposal {id} for this map"))?;
    decide(state, id, "rejected", 0, 0, note).ok_or_else(|| format!("no proposal {id}"))
}

/// Selects the objects of a proposal that are in the map (the highlighted-selection preview) and shows its ghost.
pub fn preview(state: &mut AppState, id: u64) -> Result<usize, String> {
    let p = get(state, id).ok_or_else(|| format!("no proposal {id} for this map"))?;
    let objs: Vec<ObjRef> =
        p.staged.items.iter().filter_map(|i| i.object()).filter(|o| state.doc.scene().contains(*o)).collect();
    state.runtime.review.selected = Some(id);
    state.runtime.review.serial += 1;
    state.doc.select(&objs, SelectOp::Replace);
    Ok(objs.len())
}

/// The ghost of the selected proposal: lines before (index 0) and after (index 1) its ticked changes.
pub fn selected_ghost(state: &AppState) -> Option<[Vec<[DVec3; 2]>; 2]> {
    let p = get(state, state.runtime.review.selected?)?;
    let chosen = p.chosen();
    Some(p.staged.ghost(Some(&chosen)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{STAGE_FOR_REVIEW, Scope};
    use hp_editor::Owner;

    fn boxed(state: &mut AppState, x: f64) -> u32 {
        let bounds = hp_geom::Aabb::new(DVec3::new(x, 0.0, 0.0), DVec3::new(x + 64.0, 64.0, 64.0));
        state.doc.create_primitive(&hp_geom::PrimitiveParams { bounds, ..Default::default() }, Owner::World).unwrap()[0]
    }

    fn stage_on(state: &mut AppState) {
        automation::edit(state, Scope::Global, |l| automation::set(l, STAGE_FOR_REVIEW, "enabled", "on")).unwrap();
    }

    #[test]
    fn fixes_run_directly_until_the_setting_is_on() {
        let mut s = crate::testing::test_state();
        let a = boxed(&mut s, 0.0);
        let mv = |s: &mut AppState| s.doc.translate(&[ObjRef::Solid(a)], DVec3::X * 8.0);
        let (r, id) = run_fix(&mut s, Source::SmartGround, "test", "Move", mv);
        assert!(r.is_ok() && id.is_none());
        assert_eq!(s.doc.scene().solid_bounds(a).unwrap().min.x, 8.0);
        stage_on(&mut s);
        let steps = s.doc.history_len();
        let (r, id) = run_fix(&mut s, Source::SmartGround, "test", "Move", mv);
        assert!(r.is_ok());
        let id = id.expect("staged");
        assert_eq!(s.doc.scene().solid_bounds(a).unwrap().min.x, 8.0, "the map is not changed");
        assert_eq!(s.doc.history_len(), steps);
        assert_eq!(pending(&s).count(), 1);
        assert!(s.runtime.review.evidence_wanted.contains(&id));
        assert_eq!(preview(&mut s, id).unwrap(), 1);
        assert!(selected_ghost(&s).is_some_and(|g| !g[0].is_empty() && !g[1].is_empty()));
        let steps = s.doc.history_len();
        let done = approve(&mut s, id, None, false, "looks right").unwrap();
        assert_eq!(done.report.applied, 1);
        assert_eq!(done.decision.decision, "approved");
        assert_eq!(s.doc.scene().solid_bounds(a).unwrap().min.x, 16.0);
        assert!(s.doc.visgroup_by_name("Approved: Smart ground").is_some());
        assert_eq!(s.doc.history_len().0, steps.0 + 1, "one undo step");
        assert_eq!(pending(&s).count(), 0);
        let log = history(&s);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].note, "looks right");
    }

    #[test]
    fn partial_approval_and_rejection_are_logged() {
        let mut s = crate::testing::test_state();
        stage_on(&mut s);
        let a = boxed(&mut s, 0.0);
        let b = boxed(&mut s, 256.0);
        let (_, id) = run_fix(&mut s, Source::AutoNodraw, "test", "Two moves", |s| {
            s.doc.translate(&[ObjRef::Solid(a), ObjRef::Solid(b)], DVec3::Z * 16.0)
        });
        let id = id.unwrap();
        let p = get(&s, id).unwrap();
        assert_eq!(p.staged.items.len(), 2);
        let first = p.staged.items.iter().position(|i| i.id() == a).unwrap();
        set_checked(&mut s, id, &[1 - first], false).unwrap();
        assert!(set_checked(&mut s, id, &[9], false).is_err());
        let r = approve(&mut s, id, None, false, "").unwrap();
        assert_eq!(r.decision.decision, "partial");
        assert_eq!(s.doc.scene().solid_bounds(a).unwrap().min.z, 16.0);
        assert_eq!(s.doc.scene().solid_bounds(b).unwrap().min.z, 0.0);
        let (_, id) = run_fix(&mut s, Source::Lighting, "test", "", |s| s.doc.translate(&[ObjRef::Solid(b)], DVec3::Z));
        let id = id.unwrap();
        assert_eq!(get(&s, id).unwrap().title, "Lighting fixes");
        reject(&mut s, id, "no").unwrap();
        assert!(reject(&mut s, id, "again").is_err());
        let log = history(&s);
        assert_eq!(log.iter().map(|d| d.decision.as_str()).collect::<Vec<_>>(), ["partial", "rejected"]);
        let (_, none) = run_fix(&mut s, Source::Mcp, "test", "nothing", |_| ());
        assert!(none.is_none(), "an edit that changes nothing makes no proposal");
    }

    #[test]
    fn sources_round_trip() {
        for s in Source::ALL {
            assert_eq!(Source::parse(s.id()), Some(s));
        }
        assert_eq!(Source::of_tool("smart_sew"), Some(Source::SmartSeamless));
        assert_eq!(Source::of_tool("create_brush"), None);
    }
}
