//! CSEET: "Checks and automation" : one registry of every problem check and every background or
//! automatic task, with the user's choices for each (global in settings.toml, per map in the map's
//! sidecar), a Quiet mode master switch and the default levels of tools that have levels.
//!
//! Problem checks have: enabled, a severity override and when they run (live, on save, on a timer,
//! manual only). Background tasks have an interval (5/15/30/60 min or off). Safety checks can be
//! hidden but never disabled.
//!
//! Other features plug in with [`register`] (or by adding a [`Entry`] to the built-in list), then ask
//! [`task_due`] / [`task_ran`] before running a background task or showing an automatic prompt, and
//! [`level`] for the default level of their tool.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::RwLock;
use std::time::{Duration, Instant};

use hp_editor::Severity;
use hp_editor::limits::checks::{CHECK_GROUPS, CheckPlan, SeverityOverride};
use serde::{Deserialize, Serialize};

use crate::sidecar::SidecarSection;
use crate::state::AppState;

/// When a problem check runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Timing {
    /// In the background a moment after each edit.
    Live,
    /// When the map is saved.
    OnSave,
    /// In the background every few minutes.
    Timer,
    /// Only by Check for problems / Check the map again.
    Manual,
}

impl Timing {
    pub const ALL: [Timing; 4] = [Timing::Live, Timing::OnSave, Timing::Timer, Timing::Manual];

    pub fn id(self) -> &'static str {
        match self {
            Timing::Live => "live",
            Timing::OnSave => "on_save",
            Timing::Timer => "timer",
            Timing::Manual => "manual",
        }
    }

    pub fn parse(s: &str) -> Option<Timing> {
        Self::ALL.into_iter().find(|t| t.id().eq_ignore_ascii_case(s.trim()))
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Timing::Live => "shell.automation.timing.live",
            Timing::OnSave => "shell.automation.timing.on_save",
            Timing::Timer => "shell.automation.timing.timer",
            Timing::Manual => "shell.automation.timing.manual",
        }
    }
}

/// The severity a check's problems are shown with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeverityChoice {
    /// As each problem was found.
    #[default]
    Default,
    Error,
    Warning,
    Info,
    /// Still checked, never listed.
    Hidden,
}

impl SeverityChoice {
    pub const ALL: [SeverityChoice; 5] = [
        SeverityChoice::Default,
        SeverityChoice::Error,
        SeverityChoice::Warning,
        SeverityChoice::Info,
        SeverityChoice::Hidden,
    ];

    pub fn id(self) -> &'static str {
        match self {
            SeverityChoice::Default => "default",
            SeverityChoice::Error => "error",
            SeverityChoice::Warning => "warning",
            SeverityChoice::Info => "info",
            SeverityChoice::Hidden => "hidden",
        }
    }

    pub fn parse(s: &str) -> Option<SeverityChoice> {
        Self::ALL.into_iter().find(|t| t.id().eq_ignore_ascii_case(s.trim()))
    }

    pub fn label_key(self) -> &'static str {
        match self {
            SeverityChoice::Default => "shell.automation.severity.default",
            SeverityChoice::Error => "shell.automation.severity.error",
            SeverityChoice::Warning => "shell.automation.severity.warning",
            SeverityChoice::Info => "shell.automation.severity.info",
            SeverityChoice::Hidden => "shell.automation.severity.hidden",
        }
    }

    pub fn to_override(self) -> SeverityOverride {
        match self {
            SeverityChoice::Default => SeverityOverride::Default,
            SeverityChoice::Error => SeverityOverride::Force(Severity::Error),
            SeverityChoice::Warning => SeverityOverride::Force(Severity::Warning),
            SeverityChoice::Info => SeverityOverride::Force(Severity::Info),
            SeverityChoice::Hidden => SeverityOverride::Hidden,
        }
    }
}

/// How often a background task (or a check on a timer) runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Interval {
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "5min")]
    Min5,
    #[serde(rename = "15min")]
    Min15,
    #[serde(rename = "30min")]
    Min30,
    #[serde(rename = "60min")]
    Min60,
}

impl Interval {
    pub const ALL: [Interval; 5] = [Interval::Off, Interval::Min5, Interval::Min15, Interval::Min30, Interval::Min60];

    pub fn minutes(self) -> Option<u32> {
        match self {
            Interval::Off => None,
            Interval::Min5 => Some(5),
            Interval::Min15 => Some(15),
            Interval::Min30 => Some(30),
            Interval::Min60 => Some(60),
        }
    }

    pub fn duration(self) -> Option<Duration> {
        self.minutes().map(|m| Duration::from_secs(u64::from(m) * 60))
    }

    pub fn id(self) -> &'static str {
        match self {
            Interval::Off => "off",
            Interval::Min5 => "5",
            Interval::Min15 => "15",
            Interval::Min30 => "30",
            Interval::Min60 => "60",
        }
    }

    /// "off", "5", "5min", "15 min"...
    pub fn parse(s: &str) -> Option<Interval> {
        let t = s.trim().to_ascii_lowercase();
        let t = t.trim_end_matches("min").trim();
        Self::ALL.into_iter().find(|i| i.id() == t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    /// A problem check: enabled, severity, timing.
    Check,
    /// A background task or automatic prompt: interval.
    Task,
}

impl EntryKind {
    pub fn id(self) -> &'static str {
        match self {
            EntryKind::Check => "check",
            EntryKind::Task => "task",
        }
    }
}

/// One registered check or task. Its label is the translation `automation.item.<id>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: &'static str,
    pub kind: EntryKind,
    /// Safety checks can be hidden but not disabled; translation key of the reason shown.
    pub safety: Option<&'static str>,
    /// Recommended timing (checks).
    pub timing: Timing,
    /// Recommended interval (tasks; for checks, the timer interval when on a timer).
    pub interval: Interval,
    /// The feature is not merged in this build yet: the entry is a hook it will use.
    pub placeholder: bool,
}

impl Entry {
    pub const fn check(id: &'static str) -> Entry {
        Entry { id, kind: EntryKind::Check, safety: None, timing: Timing::Live, interval: Interval::Min15, placeholder: false }
    }

    pub const fn safety(id: &'static str, reason: &'static str) -> Entry {
        Entry { safety: Some(reason), ..Entry::check(id) }
    }

    pub const fn task(id: &'static str, interval: Interval) -> Entry {
        Entry { id, kind: EntryKind::Task, safety: None, timing: Timing::Live, interval, placeholder: false }
    }

    pub const fn placeholder(self) -> Entry {
        Entry { placeholder: true, ..self }
    }

    pub fn label_key(&self) -> String {
        format!("shell.automation.item.{}", self.id)
    }
}

/// A tool with levels and the user's default level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelTool {
    pub id: &'static str,
    pub levels: &'static [&'static str],
    pub recommended: &'static str,
}

impl LevelTool {
    pub fn label_key(&self) -> String {
        format!("shell.automation.level.{}", self.id)
    }

    pub fn level_key(&self, level: &str) -> String {
        format!("shell.automation.level.{}.{}", self.id, level)
    }
}

pub const LEVEL_TOOLS: &[LevelTool] = &[
    LevelTool { id: "auto_nodraw", levels: &["safe", "smart", "aggressive"], recommended: "smart" },
    LevelTool { id: "smart_ground", levels: &["flat", "upright", "lean"], recommended: "lean" },
];

/// An on/off choice of the registry (global, or per map), like "Stage automatic fixes for review".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Toggle {
    pub id: &'static str,
    pub recommended: bool,
}

impl Toggle {
    pub fn label_key(&self) -> String {
        format!("shell.automation.toggle.{}", self.id)
    }

    pub fn tip_key(&self) -> String {
        format!("shell.automation.toggle.{}_tip", self.id)
    }
}

/// CSEET Review and approvals: automatic fixes and AI edits become proposals in the Review panel instead of
/// changing the map at once.
pub const STAGE_FOR_REVIEW: &str = "stage_for_review";

pub const TOGGLES: &[Toggle] = &[Toggle { id: STAGE_FOR_REVIEW, recommended: false }];

pub fn toggle_entry(id: &str) -> Option<&'static Toggle> {
    TOGGLES.iter().find(|t| t.id == id)
}

pub const SAFETY_IDS: &str = "shell.automation.safety.ids";
pub const SAFETY_SOLIDS: &str = "shell.automation.safety.solids";
pub const SAFETY_LIMITS: &str = "shell.automation.safety.limits";

/// Entries beside the problem check groups of `check_snapshot`.
const BUILTIN: &[Entry] = &[
    Entry::safety("engine_limits", SAFETY_LIMITS),
    Entry::check("edicts"),
    Entry::check("leak"),
    // 3D skybox alignment (crate::sky_align), run by hammerpro dispatch::health::sky_align.
    Entry::check(crate::sky_align::CHECK_ID),
    Entry::task("budget_popup", Interval::Min15),
    // Smart ground's background suggestion (hammerpro dispatch::smart_ground) calls task_due/task_ran.
    Entry::task("smart_ground", Interval::Min15),
    // Hooks for features built on other branches: they call task_due/task_ran with these ids.
    Entry::task("transition_sync", Interval::Min5),
    // Mod profiles: look for new mods at start-up (crate::mod_profiles::discover), on unless its interval is off.
    Entry::task(crate::mod_profiles::TASK_ID, Interval::Min60),
    // New FGD detection: a start-up task (crate::fgd_scan), on unless its interval is off.
    Entry::task(crate::fgd_scan::TASK_ID, Interval::Min60),
];

fn group_entry(id: &'static str) -> Entry {
    match id {
        "check_ids" => Entry::safety(id, SAFETY_IDS),
        "check_solids" => Entry::safety(id, SAFETY_SOLIDS),
        _ => Entry::check(id),
    }
}

static REGISTERED: RwLock<Vec<Entry>> = RwLock::new(Vec::new());

/// Add an entry (or replace the entry with the same id, for example a placeholder once its
/// feature is merged).
pub fn register(entry: Entry) {
    let mut v = REGISTERED.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    v.retain(|e| e.id != entry.id);
    v.push(entry);
}

/// Every check and task, in display order.
pub fn entries() -> Vec<Entry> {
    let extra = REGISTERED.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let mut out: Vec<Entry> = CHECK_GROUPS.iter().map(|id| group_entry(id)).chain(BUILTIN.iter().copied()).collect();
    for e in extra {
        match out.iter_mut().find(|o| o.id == e.id) {
            Some(o) => *o = e,
            None => out.push(e),
        }
    }
    out
}

/// Start-up: tell the guided tours that Quiet mode exists (their "quiet" step shows its real text).
pub fn register_features() {
    crate::tour::register_feature("quiet_mode");
}

pub fn entry(id: &str) -> Option<Entry> {
    entries().into_iter().find(|e| e.id == id)
}

pub fn level_tool(id: &str) -> Option<&'static LevelTool> {
    LEVEL_TOOLS.iter().find(|t| t.id == id)
}

/// One check's choices; `None` keeps the layer below (the map falls back to global, global to the
/// recommended setting).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckSetting {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<SeverityChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<Interval>,
}

impl CheckSetting {
    pub fn is_empty(&self) -> bool {
        *self == CheckSetting::default()
    }
}

/// The user's choices: `[automation]` in settings.toml (global) and the `automation` section of a
/// map's sidecar (per-map overrides). Empty means everything recommended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet: Option<bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub checks: BTreeMap<String, CheckSetting>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tasks: BTreeMap<String, Interval>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub levels: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub toggles: BTreeMap<String, bool>,
}

impl SidecarSection for AutomationSettings {
    const NAME: &'static str = "automation";
}

/// The effective choices of one check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effective {
    pub enabled: bool,
    pub severity: SeverityChoice,
    pub timing: Timing,
    pub every: Interval,
}

/// Which pass is being planned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// The background pass after edits (timer checks join when due).
    Live,
    /// The pass after a save.
    Save,
    /// Check for problems / Check the map again: every enabled check.
    Manual,
}

/// The global and the map layer together.
#[derive(Clone, Copy, Debug)]
pub struct Layers<'a> {
    pub global: &'a AutomationSettings,
    pub map: &'a AutomationSettings,
}

impl Layers<'_> {
    pub fn quiet(&self) -> bool {
        self.map.quiet.or(self.global.quiet).unwrap_or(false)
    }

    fn pick<T: Copy>(&self, id: &str, f: impl Fn(&CheckSetting) -> Option<T>) -> Option<T> {
        self.map.checks.get(id).and_then(&f).or_else(|| self.global.checks.get(id).and_then(&f))
    }

    pub fn check(&self, id: &str) -> Effective {
        let e = entry(id).unwrap_or(Entry::check("unknown"));
        let mut timing = self.pick(id, |c| c.timing).unwrap_or(e.timing);
        if e.safety.is_some() && timing == Timing::Manual {
            timing = e.timing;
        }
        let every = match self.pick(id, |c| c.every).unwrap_or(e.interval) {
            Interval::Off => Interval::Min15,
            i => i,
        };
        Effective {
            enabled: e.safety.is_some() || self.pick(id, |c| c.enabled).unwrap_or(true),
            severity: self.pick(id, |c| c.severity).unwrap_or_default(),
            timing,
            every,
        }
    }

    pub fn task(&self, id: &str) -> Interval {
        let rec = entry(id).map_or(Interval::Min15, |e| e.interval);
        self.map.tasks.get(id).or_else(|| self.global.tasks.get(id)).copied().unwrap_or(rec)
    }

    pub fn level(&self, id: &str) -> &'static str {
        let Some(tool) = level_tool(id) else { return "" };
        let chosen = self.map.levels.get(id).or_else(|| self.global.levels.get(id));
        chosen
            .and_then(|c| tool.levels.iter().find(|l| l.eq_ignore_ascii_case(c.trim())))
            .copied()
            .unwrap_or(tool.recommended)
    }

    /// An on/off choice of [`TOGGLES`] (the map wins over global, global over the recommended value).
    pub fn toggle(&self, id: &str) -> bool {
        let rec = toggle_entry(id).is_some_and(|t| t.recommended);
        self.map.toggles.get(id).or_else(|| self.global.toggles.get(id)).copied().unwrap_or(rec)
    }

    /// Whether a check runs in a pass; `due` says whether a timer check's interval has passed.
    pub fn runs(&self, id: &str, trigger: Trigger, due: &dyn Fn(&str, Interval) -> bool) -> bool {
        let e = self.check(id);
        if !e.enabled {
            return false;
        }
        match (trigger, e.timing) {
            (Trigger::Manual, _) | (_, Timing::Live) => true,
            (Trigger::Save, Timing::OnSave) => true,
            (_, Timing::Timer) => due(id, e.every),
            _ => false,
        }
    }

    /// The plan of one pass over the check groups and the other registered checks.
    pub fn plan(&self, trigger: Trigger, due: &dyn Fn(&str, Interval) -> bool) -> CheckPlan {
        let mut plan = CheckPlan::default();
        for e in entries().into_iter().filter(|e| e.kind == EntryKind::Check) {
            if !self.runs(e.id, trigger, due) {
                plan.skip.push(e.id);
            }
            let s = self.check(e.id).severity;
            if s != SeverityChoice::Default {
                plan.severity.push((e.id, s.to_override()));
            }
        }
        plan
    }

    /// Changes when any choice changes (the background checks run again then).
    pub fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.global, self.map).hash(&mut h);
        h.finish()
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "yes" => Some(true),
        "off" | "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

fn is_inherit(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "inherit" | "recommended" | "reset" | "")
}

/// Change one choice of a layer. `key` is enabled, severity, timing, every (checks), interval
/// (tasks) or level (tools with levels); `value` "inherit" clears the choice.
pub fn set(layer: &mut AutomationSettings, id: &str, key: &str, value: &str) -> Result<(), String> {
    let key = key.trim().to_ascii_lowercase();
    let clear = is_inherit(value);
    if toggle_entry(id).is_some() {
        if key != "enabled" {
            return Err(format!("{id} is an on/off setting: its setting is enabled"));
        }
        if clear {
            layer.toggles.remove(id);
        } else {
            layer.toggles.insert(id.to_owned(), parse_bool(value).ok_or("enabled is on or off")?);
        }
        return Ok(());
    }
    if key == "level" {
        let tool = level_tool(id).ok_or_else(|| format!("{id} has no levels"))?;
        if clear {
            layer.levels.remove(id);
            return Ok(());
        }
        let level = tool
            .levels
            .iter()
            .find(|l| l.eq_ignore_ascii_case(value.trim()))
            .ok_or_else(|| format!("{id}: level is one of {}", tool.levels.join(", ")))?;
        layer.levels.insert(id.to_owned(), (*level).to_owned());
        return Ok(());
    }
    let e = entry(id).ok_or_else(|| format!("unknown check or task: {id}"))?;
    match (e.kind, key.as_str()) {
        (EntryKind::Task, "interval") => {
            if clear {
                layer.tasks.remove(id);
            } else {
                let i = Interval::parse(value).ok_or("interval is off, 5, 15, 30 or 60 (minutes)")?;
                layer.tasks.insert(id.to_owned(), i);
            }
            Ok(())
        }
        (EntryKind::Check, "enabled" | "severity" | "timing" | "every") => {
            let mut c = layer.checks.get(id).cloned().unwrap_or_default();
            match key.as_str() {
                "enabled" => {
                    c.enabled = if clear { None } else { Some(parse_bool(value).ok_or("enabled is on or off")?) };
                    if c.enabled == Some(false) && e.safety.is_some() {
                        return Err(format!("{id} is a safety check: it can be hidden but not turned off"));
                    }
                }
                "severity" => {
                    c.severity = if clear {
                        None
                    } else {
                        Some(SeverityChoice::parse(value).ok_or("severity is default, error, warning, info or hidden")?)
                    };
                }
                "timing" => {
                    c.timing = if clear {
                        None
                    } else {
                        Some(Timing::parse(value).ok_or("timing is live, on_save, timer or manual")?)
                    };
                    if c.timing == Some(Timing::Manual) && e.safety.is_some() {
                        return Err(format!("{id} is a safety check: it cannot be manual only"));
                    }
                }
                _ => {
                    c.every = if clear {
                        None
                    } else {
                        match Interval::parse(value) {
                            Some(Interval::Off) | None => return Err("every is 5, 15, 30 or 60 (minutes)".into()),
                            i => i,
                        }
                    };
                }
            }
            if c.is_empty() {
                layer.checks.remove(id);
            } else {
                layer.checks.insert(id.to_owned(), c);
            }
            Ok(())
        }
        (EntryKind::Task, _) => Err(format!("{id} is a task: its setting is interval")),
        (EntryKind::Check, _) => Err(format!("{id} is a check: its settings are enabled, severity, timing, every")),
    }
}

/// Back to the recommended settings (the layer forgets every choice).
pub fn reset(layer: &mut AutomationSettings) {
    *layer = AutomationSettings::default();
}

/// Per-map state: the map layer, when timer checks and tasks last ran, a pending save pass.
#[derive(Debug, Default)]
pub struct AutomationRuntime {
    pub map: AutomationSettings,
    /// The map was saved: the next pass runs the on-save checks.
    pub save_pending: bool,
    /// A pass was forced for a save or due timer checks and has not answered yet.
    pub pass_forced: bool,
    /// The timer checks the forced pass runs.
    pub pending_timers: Vec<String>,
    timer_last: HashMap<String, Instant>,
    task_last: HashMap<String, Instant>,
}

impl AutomationRuntime {
    pub fn for_map(map: AutomationSettings) -> Self {
        Self { map, ..Self::default() }
    }

    pub fn timer_due(&self, id: &str, every: Interval, now: Instant) -> bool {
        let Some(d) = every.duration() else { return false };
        self.timer_last.get(id).is_none_or(|t| now.saturating_duration_since(*t) >= d)
    }

    /// A pass answered: the save and timer checks it ran are done.
    pub fn pass_done(&mut self, now: Instant) {
        if self.pass_forced {
            let ids = std::mem::take(&mut self.pending_timers);
            self.timers_ran(ids, now);
            self.save_pending = false;
            self.pass_forced = false;
        }
    }

    pub fn timers_ran(&mut self, ids: impl IntoIterator<Item = String>, now: Instant) {
        for id in ids {
            self.timer_last.insert(id, now);
        }
    }

    pub fn task_due_at(&self, layers: Layers<'_>, id: &str, now: Instant) -> bool {
        if layers.quiet() {
            return false;
        }
        let Some(d) = layers.task(id).duration() else { return false };
        self.task_last.get(id).is_none_or(|t| now.saturating_duration_since(*t) >= d)
    }

    pub fn task_ran_at(&mut self, id: &str, now: Instant) {
        self.task_last.insert(id.to_owned(), now);
    }
}

pub fn layers(state: &AppState) -> Layers<'_> {
    Layers { global: &state.settings.automation, map: &state.runtime.health.automation.map }
}

/// Quiet mode: background checks and automatic prompts are paused.
pub fn quiet(state: &AppState) -> bool {
    layers(state).quiet()
}

/// Whether a background task or automatic prompt may run now (not quiet, not off, its interval
/// passed since it last ran). Call [`task_ran`] when it ran.
pub fn task_due(state: &AppState, id: &str) -> bool {
    state.runtime.health.automation.task_due_at(layers(state), id, Instant::now())
}

pub fn task_ran(state: &mut AppState, id: &str) {
    state.runtime.health.automation.task_ran_at(id, Instant::now());
}

/// An on/off choice of the registry for the open map ([`TOGGLES`]).
pub fn toggle(state: &AppState, id: &str) -> bool {
    layers(state).toggle(id)
}

/// The user's default level of a tool with levels (the recommended one unless changed).
pub fn level(state: &AppState, id: &str) -> &'static str {
    layers(state).level(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Map,
}

impl Scope {
    pub fn parse(s: &str) -> Option<Scope> {
        match s.trim().to_ascii_lowercase().as_str() {
            "global" => Some(Scope::Global),
            "map" => Some(Scope::Map),
            _ => None,
        }
    }
}

/// Edit a layer of the state and store it (settings.toml or the map's sidecar); the checks run again.
pub fn edit<R>(state: &mut AppState, scope: Scope, f: impl FnOnce(&mut AutomationSettings) -> R) -> R {
    let r = match scope {
        Scope::Global => {
            let r = f(&mut state.settings.automation);
            state.settings_dirty = true;
            r
        }
        Scope::Map => {
            let r = f(&mut state.runtime.health.automation.map);
            let map = state.runtime.health.automation.map.clone();
            state.sidecar.set(&map);
            r
        }
    };
    state.runtime.health.recheck = !quiet(state);
    r
}

/// The text command of scripts: `[global|map] quiet on|off`, `[global|map] reset`, or
/// `[global|map] <id> <key> <value>` (see [`set`]).
pub fn apply_command(state: &mut AppState, text: &str) -> Result<String, String> {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    let scope = match words.first().and_then(|w| Scope::parse(w)) {
        Some(s) => {
            words.remove(0);
            s
        }
        None => Scope::Global,
    };
    match words.as_slice() {
        ["quiet", v] => {
            let on = if is_inherit(v) { None } else { Some(parse_bool(v).ok_or("quiet is on or off")?) };
            edit(state, scope, |l| l.quiet = on);
            Ok(format!("quiet mode {}", if quiet(state) { "on" } else { "off" }))
        }
        ["reset"] => {
            edit(state, scope, reset);
            Ok("reset to recommended".to_owned())
        }
        [id, key, value @ ..] => {
            let value = value.join(" ");
            edit(state, scope, |l| set(l, id, key, &value))?;
            Ok(format!("{id} {key} = {value}"))
        }
        _ => Err("automation [global|map] quiet on|off | reset | <id> <key> <value>".to_owned()),
    }
}

/// Every English text key the registry uses (the translation tests check them).
pub fn text_keys() -> Vec<String> {
    let mut keys: Vec<String> = entries().iter().map(Entry::label_key).collect();
    keys.extend([SAFETY_IDS, SAFETY_SOLIDS, SAFETY_LIMITS].map(str::to_owned));
    keys.extend(Timing::ALL.map(|t| t.label_key().to_owned()));
    keys.extend(SeverityChoice::ALL.map(|t| t.label_key().to_owned()));
    for t in TOGGLES {
        keys.push(t.label_key());
        keys.push(t.tip_key());
    }
    for t in LEVEL_TOOLS {
        keys.push(t.label_key());
        keys.extend(t.levels.iter().map(|l| t.level_key(l)));
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str, _: Interval) -> bool {
        false
    }

    #[test]
    fn everything_is_on_and_recommended_by_default() {
        let g = AutomationSettings::default();
        let m = AutomationSettings::default();
        let l = Layers { global: &g, map: &m };
        assert!(!l.quiet());
        for e in entries() {
            match e.kind {
                EntryKind::Check => {
                    let c = l.check(e.id);
                    assert!(c.enabled, "{}", e.id);
                    assert_eq!(c.timing, Timing::Live);
                    assert_eq!(c.severity, SeverityChoice::Default);
                }
                EntryKind::Task => assert_ne!(l.task(e.id), Interval::Off, "{}", e.id),
            }
        }
        assert_eq!(l.level("auto_nodraw"), "smart");
        assert_eq!(l.level("smart_ground"), "lean");
        assert_eq!(l.plan(Trigger::Live, &none), CheckPlan::default());
        for id in ["budget_popup", "smart_ground", "transition_sync", "engine_limits", "check_ids", "check_solids"] {
            assert!(entry(id).is_some(), "{id}");
        }
        assert!(CHECK_GROUPS.iter().all(|g| entry(g).is_some()));
    }

    #[test]
    fn timing_decides_which_pass_runs_a_check() {
        let mut g = AutomationSettings::default();
        set(&mut g, "check_texture_seams", "timing", "on_save").unwrap();
        set(&mut g, "check_lightmap_scales", "timing", "manual").unwrap();
        set(&mut g, "check_redundant", "timing", "timer").unwrap();
        set(&mut g, "check_redundant", "every", "30").unwrap();
        set(&mut g, "check_assets", "enabled", "off").unwrap();
        let m = AutomationSettings::default();
        let l = Layers { global: &g, map: &m };
        let live = l.plan(Trigger::Live, &none);
        for id in ["check_texture_seams", "check_lightmap_scales", "check_redundant", "check_assets"] {
            assert!(!live.runs(id), "{id}");
        }
        assert!(live.runs("check_solids"));
        let save = l.plan(Trigger::Save, &none);
        assert!(save.runs("check_texture_seams") && !save.runs("check_lightmap_scales"));
        let due = |id: &str, every: Interval| id == "check_redundant" && every == Interval::Min30;
        assert!(l.plan(Trigger::Live, &due).runs("check_redundant"));
        let manual = l.plan(Trigger::Manual, &none);
        assert!(manual.runs("check_lightmap_scales") && manual.runs("check_redundant"));
        assert!(!manual.runs("check_assets"), "a disabled check is skipped even by hand");
    }

    #[test]
    fn stage_for_review_is_off_by_default_and_the_map_wins() {
        let mut g = AutomationSettings::default();
        let mut m = AutomationSettings::default();
        assert!(!Layers { global: &g, map: &m }.toggle(STAGE_FOR_REVIEW));
        set(&mut g, STAGE_FOR_REVIEW, "enabled", "on").unwrap();
        assert!(Layers { global: &g, map: &m }.toggle(STAGE_FOR_REVIEW));
        set(&mut m, STAGE_FOR_REVIEW, "enabled", "off").unwrap();
        assert!(!Layers { global: &g, map: &m }.toggle(STAGE_FOR_REVIEW));
        set(&mut m, STAGE_FOR_REVIEW, "enabled", "inherit").unwrap();
        assert!(Layers { global: &g, map: &m }.toggle(STAGE_FOR_REVIEW));
        assert!(set(&mut g, STAGE_FOR_REVIEW, "interval", "5").is_err());
        assert!(set(&mut g, STAGE_FOR_REVIEW, "enabled", "maybe").is_err());
        let text = toml::to_string(&g).unwrap();
        assert!(text.contains("stage_for_review = true"), "{text}");
        assert!(text_keys().contains(&"shell.automation.toggle.stage_for_review".to_owned()));
    }

    #[test]
    fn safety_checks_hide_but_never_turn_off() {
        let mut g = AutomationSettings::default();
        for id in ["check_ids", "check_solids", "engine_limits"] {
            assert!(set(&mut g, id, "enabled", "off").is_err());
            assert!(set(&mut g, id, "timing", "manual").is_err());
            set(&mut g, id, "severity", "hidden").unwrap();
            assert!(entry(id).unwrap().safety.is_some());
        }
        g.checks.get_mut("check_ids").unwrap().enabled = Some(false);
        let m = AutomationSettings::default();
        let l = Layers { global: &g, map: &m };
        assert!(l.check("check_ids").enabled, "a hand-edited file cannot turn it off");
        let plan = l.plan(Trigger::Live, &none);
        assert!(plan.runs("check_ids"));
        assert_eq!(plan.severity_of("check_ids"), SeverityOverride::Hidden);
    }

    #[test]
    fn the_map_overrides_global_and_reset_clears() {
        let mut g = AutomationSettings::default();
        let mut m = AutomationSettings::default();
        set(&mut g, "check_outputs", "severity", "warning").unwrap();
        set(&mut g, "budget_popup", "interval", "60").unwrap();
        set(&mut g, "auto_nodraw", "level", "aggressive").unwrap();
        set(&mut m, "check_outputs", "severity", "info").unwrap();
        set(&mut m, "smart_ground", "level", "flat").unwrap();
        m.quiet = Some(true);
        let l = Layers { global: &g, map: &m };
        assert_eq!(l.check("check_outputs").severity, SeverityChoice::Info);
        assert_eq!(l.task("budget_popup"), Interval::Min60);
        assert_eq!(l.level("auto_nodraw"), "aggressive");
        assert_eq!(l.level("smart_ground"), "flat");
        assert!(l.quiet());
        assert!(set(&mut g, "auto_nodraw", "level", "extreme").is_err());
        assert!(set(&mut g, "nope", "enabled", "on").is_err());
        assert!(set(&mut g, "budget_popup", "timing", "live").is_err());
        set(&mut m, "check_outputs", "severity", "inherit").unwrap();
        assert!(!m.checks.contains_key("check_outputs"));
        let text = toml::to_string(&g).unwrap();
        let back: AutomationSettings = toml::from_str(&text).unwrap();
        assert_eq!(back, g);
        reset(&mut g);
        assert_eq!(g, AutomationSettings::default());
        assert_eq!(toml::to_string(&g).unwrap().trim(), "");
    }

    #[test]
    fn tasks_wait_for_their_interval_and_quiet_mode() {
        let g = AutomationSettings::default();
        let mut quiet = AutomationSettings::default();
        quiet.quiet = Some(true);
        let mut rt = AutomationRuntime::default();
        let t0 = Instant::now();
        let empty = AutomationSettings::default();
        let l = Layers { global: &g, map: &empty };
        assert!(rt.task_due_at(l, "budget_popup", t0));
        rt.task_ran_at("budget_popup", t0);
        assert!(!rt.task_due_at(l, "budget_popup", t0 + Duration::from_secs(60)));
        assert!(rt.task_due_at(l, "budget_popup", t0 + Duration::from_secs(15 * 60)));
        let q = Layers { global: &g, map: &quiet };
        assert!(!rt.task_due_at(q, "transition_sync", t0));
        assert!(rt.timer_due("x", Interval::Min5, t0));
        rt.timers_ran(["x".to_owned()], t0);
        assert!(!rt.timer_due("x", Interval::Min5, t0 + Duration::from_secs(10)));
    }

    #[test]
    fn quiet_mode_is_known_to_the_tours() {
        register_features();
        assert!(crate::tour::has_feature("quiet_mode"));
    }

    #[test]
    fn registered_entries_replace_placeholders() {
        register(Entry::task("smart_ground", Interval::Min30));
        let e = entry("smart_ground").unwrap();
        assert!(!e.placeholder && e.interval == Interval::Min30);
        register(Entry::task("smart_ground", Interval::Min15).placeholder());
        assert_eq!(entries().iter().filter(|e| e.id == "smart_ground").count(), 1);
    }

    #[test]
    fn script_commands_edit_the_layers() {
        let mut state = crate::testing::test_state();
        apply_command(&mut state, "check_texture_seams timing on_save").unwrap();
        assert_eq!(state.settings.automation.checks["check_texture_seams"].timing, Some(Timing::OnSave));
        apply_command(&mut state, "map quiet on").unwrap();
        assert!(quiet(&state));
        assert!(state.sidecar.get::<AutomationSettings>().quiet == Some(true));
        assert!(!task_due(&state, "budget_popup"));
        apply_command(&mut state, "map reset").unwrap();
        apply_command(&mut state, "reset").unwrap();
        assert_eq!(state.settings.automation, AutomationSettings::default());
        assert!(apply_command(&mut state, "check_ids enabled off").is_err());
        assert!(apply_command(&mut state, "").is_err());
        assert_eq!(level(&state, "auto_nodraw"), "smart");
    }
}
