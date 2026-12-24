//! CSEET: a tripwire for the privacy and AI permission settings.
//!
//! The `privacy` and `mcp` tables of settings.toml decide what AI tools may do and reach. No MCP tool can change
//! them, and a running window never takes them in from the file, but a hand edit (or another program's edit) of the
//! file applies at the next start. This module makes that visible: beside the settings file lies a small record,
//! `settings.privacy-seen.toml`, of the values the user last set or confirmed in a Hammer Pro window. At start-up
//! the file is compared with the record and the user is asked about every difference (keep the new value, or put
//! the old one back).
//!
//! The record is written in three places only: the first start (no record yet), a change the user makes in the
//! user interface of a window ([`SeenRuntime::user_edit`]), and the buttons of the warning ([`SeenRuntime::keep`],
//! [`SeenRuntime::put_back`]). Never by an MCP tool, and not while an AI app drives the window
//! ([`SeenRuntime::ai_drives`]). A run that never saves the settings never writes it either.
//!
//! It is a tripwire, not a lock: a program that can change both files can hide a change.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use toml::Table;
pub use toml::Value;

use super::merge::{self, Op};
use crate::settings::Settings;

/// The watched settings as `table.key` -> value (lists are one value).
pub type Leaves = BTreeMap<String, Value>;

/// The tables that are watched, whole. Both are in [`super::HELD`].
pub const WATCHED: &[&str] = &["privacy", "mcp"];

/// One setting that is not what the user last set or confirmed.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// `privacy.ai_mode`, `privacy.ai_levels.write_files`, `mcp.start_with_app`, ...
    pub key: String,
    /// What the user last set or confirmed.
    pub was: Value,
    /// What the settings file says.
    pub now: Value,
}

/// `settings.privacy-seen.toml` beside `settings.toml`. The name starts with "settings" and holds ".toml", so the
/// rule that keeps AI tools away from Hammer Pro's settings files covers it (netsec.rs, `protected`).
pub fn record_path(settings: &Path) -> PathBuf {
    settings.with_extension("privacy-seen.toml")
}

/// The watched values of `s`.
pub fn watched(s: &Settings) -> Leaves {
    let mut out = Leaves::new();
    for (name, table) in [("privacy", Value::try_from(&s.privacy)), ("mcp", Value::try_from(&s.mcp))] {
        match table {
            Ok(Value::Table(t)) => flatten(name, &t, &mut out),
            Ok(_) => {}
            Err(e) => log::warn!("privacy settings check: {name} cannot be compared: {e}"),
        }
    }
    out
}

fn flatten(prefix: &str, t: &Table, out: &mut Leaves) {
    for (k, v) in t {
        let path = format!("{prefix}.{k}");
        match v {
            Value::Table(inner) => flatten(&path, inner, out),
            _ => {
                out.insert(path, v.clone());
            }
        }
    }
}

/// None: no record, or one that cannot be read.
fn read_record(path: &Path) -> Option<Leaves> {
    let text = std::fs::read_to_string(path).ok()?;
    match text.parse::<Table>() {
        Ok(t) => {
            let mut out = Leaves::new();
            for name in WATCHED {
                if let Some(Value::Table(inner)) = t.get(*name) {
                    flatten(name, inner, &mut out);
                }
            }
            Some(out)
        }
        Err(e) => {
            log::warn!("privacy settings check: {} cannot be read ({e}); it is written again", path.display());
            None
        }
    }
}

const HEADER: &str = "\
# Written by Hammer Pro. Not a settings file: nothing in here changes what Hammer Pro or AI tools may do.
# It holds the privacy and AI permission settings you last set or confirmed in a Hammer Pro window.
# At start-up Hammer Pro compares settings.toml with it and asks you about every difference.

";

fn write_record(path: &Path, leaves: &Leaves) -> std::io::Result<()> {
    let mut t = Table::new();
    for (k, v) in leaves {
        merge::apply(&mut t, &Op::Set(split(k), v.clone()));
    }
    let body = toml::to_string_pretty(&t).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    super::write_atomic(path, &format!("{HEADER}{body}"))
}

fn split(key: &str) -> Vec<String> {
    key.split('.').map(str::to_owned).collect()
}

/// Every watched value of the file that is not the recorded one. A key the record does not hold (it was written
/// by an older build) counts as recorded at its default.
fn differences(record: &Leaves, now: &Leaves) -> Vec<Change> {
    let defaults = watched(&Settings::default());
    now.iter()
        .filter_map(|(k, v)| {
            let was = record.get(k).or_else(|| defaults.get(k))?;
            (was != v).then(|| Change { key: k.clone(), was: was.clone(), now: v.clone() })
        })
        .collect()
}

/// `privacy.ai_mode: "levels" -> "auto"; ...` for the console.
pub fn console_line(changes: &[Change]) -> String {
    changes.iter().map(|c| format!("{}: {} -> {}", c.key, c.was, c.now)).collect::<Vec<_>>().join("; ")
}

/// What this run may do with the record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The run does not read settings.toml (`--script`, `--screenshot`, `--bench-open`, tests): nothing is read,
    /// compared or written.
    #[default]
    Unchecked,
    /// `--no-save-settings`: compared and reported (console, get_ai_permissions), never written, no dialog.
    ReadOnly,
    /// A normal window: it asks the user and writes the record.
    Window,
}

/// A window that is saving right now writes the record and the settings file one after the other: a difference
/// seen at start-up is looked at once more after this long.
const RECHECK: Duration = Duration::from_millis(200);
/// How long after the last input an AI app sent into the window the user interface counts as driven by it.
const AI_GRACE: Duration = Duration::from_millis(500);

/// `state.runtime.settings_sync.seen`.
#[derive(Debug, Default)]
pub struct SeenRuntime {
    mode: Mode,
    record: Option<PathBuf>,
    /// The differences found at start-up that the user has not answered yet (`Window`), or that were found
    /// (`ReadOnly`).
    pending: Vec<Change>,
    /// Watched values the user changed in this window's user interface, not yet put into the record.
    edits: Vec<(String, Value)>,
    ai_until: Option<Instant>,
}

impl SeenRuntime {
    /// Start-up: compare what the settings file said (`file`, before anything of this run was laid over it) with
    /// the record. No record: the current values are recorded silently (`Window` only).
    pub fn start(settings_path: &Path, file: &Settings, mode: Mode) -> SeenRuntime {
        let mut rt = SeenRuntime { mode, ..SeenRuntime::default() };
        if mode == Mode::Unchecked {
            return rt;
        }
        let record = record_path(settings_path);
        rt.record = Some(record.clone());
        let now = watched(file);
        let Some(rec) = read_record(&record) else {
            if mode == Mode::Window
                && let Err(e) = write_record(&record, &now)
            {
                log::warn!("privacy settings check: cannot write {}: {e}", record.display());
            }
            return rt;
        };
        let mut changes = differences(&rec, &now);
        if !changes.is_empty() {
            std::thread::sleep(RECHECK);
            let again = std::fs::read_to_string(settings_path)
                .ok()
                .filter(|t| !t.trim().is_empty())
                .map(|t| Settings::from_text(Some(&t), settings_path))
                .and_then(|(s, valid)| valid.then(|| watched(&s)));
            if let (Some(rec), Some(now)) = (read_record(&record), again)
                && differences(&rec, &now).is_empty()
            {
                // Another window saved the user's own change in this very moment.
                changes.clear();
            }
        }
        if !changes.is_empty() {
            let then = match mode {
                Mode::Window => "Hammer Pro asks which values to keep",
                _ => "this run never writes the settings, Hammer Pro asks at the next normal start",
            };
            log::warn!(
                "privacy / AI permission settings were changed outside Hammer Pro's Settings since you last set or \
                 confirmed them ({}); {then}",
                console_line(&changes)
            );
        }
        rt.pending = changes;
        rt
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The differences not answered yet.
    pub fn pending(&self) -> &[Change] {
        &self.pending
    }

    /// The warning is due: a normal window with differences the user has not answered. Quiet mode does not
    /// change this.
    pub fn asks(&self) -> bool {
        self.mode == Mode::Window && !self.pending.is_empty()
    }

    /// An AI app sent input into this window (ui_click, ui_key, ui_type) this frame. For a moment nothing that
    /// happens in the user interface counts as the user's own: no record is written and the warning's buttons
    /// do not answer.
    pub fn ai_drives(&mut self) {
        self.ai_until = Some(Instant::now() + AI_GRACE);
    }

    pub fn ai_driving(&self) -> bool {
        self.ai_until.is_some_and(|t| Instant::now() < t)
    }

    /// The user interface changed watched settings: `before` is [`watched`] from before the widgets ran, `s` the
    /// settings after. Only for code a person's click or key press reaches; never call it from an MCP tool.
    pub fn user_edit(&mut self, before: &Leaves, s: &Settings) {
        if self.mode != Mode::Window {
            return;
        }
        let after = watched(s);
        let changed: Vec<(String, Value)> =
            after.into_iter().filter(|(k, v)| before.get(k) != Some(v)).collect();
        if changed.is_empty() {
            return;
        }
        if self.ai_driving() {
            log::info!(
                "privacy settings changed while an AI app drove the window: not recorded as the user's own choice"
            );
            return;
        }
        for (k, v) in changed {
            self.edits.retain(|(e, _)| *e != k);
            self.edits.push((k, v));
        }
    }

    /// Every frame: put what the user changed into the record. True: the settings must be saved now, so that
    /// the file and the record say the same before another window starts.
    pub fn tick(&mut self, live: &Settings) -> bool {
        if self.edits.is_empty() {
            return false;
        }
        let edits = std::mem::take(&mut self.edits);
        if self.ai_driving() {
            log::info!(
                "privacy settings changed while an AI app drove the window: not recorded as the user's own choice"
            );
            return false;
        }
        // The user decided these themselves: nothing left to ask about them.
        self.pending.retain(|c| !edits.iter().any(|(k, _)| *k == c.key));
        self.write_keys(edits, live);
        true
    }

    /// "Keep the new values": they become what the user confirmed.
    pub fn keep(&mut self, live: &Settings) {
        let pending = std::mem::take(&mut self.pending);
        self.write_keys(pending.into_iter().map(|c| (c.key, c.now)).collect(), live);
    }

    /// "Put the old values back": the live settings get the recorded values again (the caller saves them). A
    /// setting this window changed itself since the start (`--offline`, say) is left as it is and asked about
    /// again at the next start. `Err`: the recorded values do not read as settings; nothing was changed and the
    /// warning stays.
    pub fn put_back(&mut self, live: &mut Settings) -> Result<Vec<Change>, String> {
        if self.mode != Mode::Window {
            return Ok(Vec::new());
        }
        let have = watched(live);
        let mut t = super::full_table(live);
        let mut restored = Vec::new();
        for c in &self.pending {
            if have.get(&c.key) == Some(&c.now) {
                merge::apply(&mut t, &Op::Set(split(&c.key), c.was.clone()));
                restored.push(c.clone());
            } else {
                log::info!("privacy settings check: {} was changed in this window since the start, left as it is", c.key);
            }
        }
        if !restored.is_empty() {
            let mut new = super::from_full(t).map_err(|e| e.to_string())?;
            super::keep_unsaved(&mut new, live);
            *live = new;
        }
        self.pending.clear();
        self.write_keys(restored.iter().map(|c| (c.key.clone(), c.was.clone())).collect(), live);
        Ok(restored)
    }

    /// Put `values` into the record, key by key: what another window recorded meanwhile stays.
    fn write_keys(&self, values: Vec<(String, Value)>, live: &Settings) {
        let Some(path) = self.record.as_ref().filter(|_| self.mode == Mode::Window) else { return };
        let mut rec = read_record(path).unwrap_or_else(|| watched(live));
        rec.extend(values);
        if let Err(e) = write_record(path, &rec) {
            log::warn!("privacy settings check: cannot write {}: {e}", path.display());
        }
    }

    /// For get_ai_permissions. Read only: there is no MCP way to answer the warning.
    pub fn report(&self) -> serde_json::Value {
        use serde_json::json;
        let settings: Vec<serde_json::Value> = self
            .pending
            .iter()
            .map(|c| {
                json!({
                    "setting": c.key,
                    "last_confirmed_by_user": serde_json::to_value(&c.was).unwrap_or(serde_json::Value::Null),
                    "now": serde_json::to_value(&c.now).unwrap_or(serde_json::Value::Null),
                })
            })
            .collect();
        let note = match (self.mode, self.pending.is_empty()) {
            (Mode::Unchecked, _) => {
                "Not checked: this run does not read settings.toml (--script, --screenshot or --bench-open)."
            }
            (_, true) => "The privacy and AI permission settings are what the user last set or confirmed in Settings.",
            (Mode::Window, false) => {
                "These privacy / AI permission settings were changed outside Hammer Pro's Settings (in the settings \
                 file or by another program) since the user last set or confirmed them. Hammer Pro shows the user a \
                 dialog (Keep the new values / Put the old values back). Only the user can answer it, in the Hammer \
                 Pro window: no MCP tool can. Tell the user."
            }
            (Mode::ReadOnly, false) => {
                "These privacy / AI permission settings were changed outside Hammer Pro's Settings (in the settings \
                 file or by another program) since the user last set or confirmed them. This run never writes the \
                 settings (--no-save-settings), so Hammer Pro asks the user at the next normal start. Only the user \
                 can answer: no MCP tool can. Tell the user."
            }
        };
        json!({
            "checked": self.mode != Mode::Unchecked,
            "changed": !self.pending.is_empty(),
            "settings": settings,
            "note": note,
        })
    }
}

#[cfg(test)]
#[path = "privacy_seen_tests.rs"]
mod tests;
