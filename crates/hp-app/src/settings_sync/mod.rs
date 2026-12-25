//! CSEET: one settings.toml, several Hammer Pro windows.
//!
//! Every window keeps its own copy of the settings. Before this module each one wrote the whole file when it saved
//! and always when it closed, and never read it again, so a switch turned off in one window came back when another
//! one closed. Now:
//!
//! - A window saves only what it changed itself. It keeps `base`, the settings as it last took them from the file.
//!   To save it locks the file, reads it again, puts its own changes (`base` -> live settings) into what it read and
//!   writes that through a temporary file. Nothing to say and nothing to tidy: the file is not written.
//! - A window takes in what the others saved while it runs ([`SettingsSync::poll`], woken by a small watcher
//!   thread). A key both sides changed keeps this window's value until it saves: the last writer wins.
//! - Tables merge key by key, the lists of named things (mod profiles, compilers, compile presets) by name, the
//!   recently used lists keep both sides' new entries, every other list is one value (last writer wins).
//! - Some keys are never taken in while running ([`HELD`]): they apply at the next start, exactly as a hand edit of
//!   the file did before. Privacy and AI permissions, the MCP server, the game folders and the mod profiles.
//! - Keys this build does not know (written by a newer or another build) are carried over when it saves.
//! - The held privacy and AI permission keys have a tripwire: [`privacy_seen`] asks at start-up when the file
//!   does not say what the user last set or confirmed in a window.

mod merge;
pub mod privacy_seen;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use toml::{Table, Value};

use crate::settings::Settings;
use merge::Op;

pub const TR: crate::i18n::TrTable = &[(
    "settings_sync.taken_in",
    "Settings changed in another Hammer Pro window (or in settings.toml) were taken in.",
    "Les paramètres modifiés dans une autre fenêtre de Hammer Pro (ou dans settings.toml) ont été repris.",
)];

/// Never taken in while running: they apply at the next start, as a hand edit of the file always did.
/// `privacy` and `mcp` so that nothing but the user in this window changes what AI tools may do here; `game` and
/// `mod_profiles` because the content and the FGDs of a running window belong to the mod it has loaded.
pub const HELD: &[&[&str]] = &[&["privacy"], &["mcp"], &["game"], &["mod_profiles"]];

/// The live settings that belong to the active mod profile (what `mod_profiles::capture` / `apply` move, besides
/// `game`). Shared between windows on the same mod, kept apart between windows on different mods.
const MOD_BLOCK: &[&[&str]] = &[
    &["automation"],
    &["compile", "compilers"],
    &["compile", "compiler_by_game"],
    &["compile", "named_presets"],
    &["compile", "named_preset"],
    &["compile", "lighting_auto_order"],
    &["compile", "maps_dir_override"],
    &["compile", "game_exe_path"],
    &["compile", "game_args"],
];

/// Why this instance never writes settings.toml.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSave {
    /// `--script`, `--screenshot`, `--bench-open`: runs on the default settings.
    Automated,
    /// `--no-save-settings`.
    NoSaveSettings,
}

impl NoSave {
    pub fn reason(self) -> &'static str {
        match self {
            NoSave::Automated => {
                "this Hammer Pro was started with --script, --screenshot or --bench-open: it runs on the default \
                 settings and never writes settings.toml. The change holds until it closes"
            }
            NoSave::NoSaveSettings => {
                "this Hammer Pro was started with --no-save-settings: the change holds until it closes and \
                 settings.toml is not written"
            }
        }
    }
}

/// `state.runtime.settings_sync`.
#[derive(Debug, Default)]
pub struct SyncRuntime {
    pub sync: Option<SettingsSync>,
    pub no_save: Option<NoSave>,
    /// The privacy settings tripwire: what the user last set or confirmed, and the start-up warning.
    pub seen: privacy_seen::SeenRuntime,
}

impl SyncRuntime {
    /// The truthful `saved` of an MCP answer: false with the reason in an instance that never saves.
    pub fn report_saved(&self, out: &mut serde_json::Value) {
        out["saved"] = serde_json::Value::Bool(self.no_save.is_none());
        if let Some(why) = self.no_save {
            out["not_saved"] = serde_json::Value::String(why.reason().to_owned());
        }
    }
}

type Stamp = Option<(SystemTime, u64, u64)>;

fn stamp_of(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    // Two saves in one clock tick can leave the same time and length (75.0 -> 70.0), so the text counts too.
    let text = std::fs::read(path).map_or(0, |b| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        b.hash(&mut h);
        h.finish()
    });
    Some((m.modified().ok()?, m.len(), text))
}

#[derive(Debug, Default)]
struct Watch {
    changed: AtomicBool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// The file was written (false: it already said the same).
    pub written: bool,
    /// The live settings took in something another window had saved.
    pub taken_in: bool,
}

#[derive(Debug)]
pub struct SettingsSync {
    path: PathBuf,
    /// The settings as this window last took them from the file (every table written out, named lists by name).
    base: Table,
    stamp: Stamp,
    watch: Option<Arc<Watch>>,
    /// Keys taken in a moment ago, with the value this window had before.
    taken: Vec<(merge::KeyPath, Option<Value>, Instant)>,
    /// Keys this window put straight back after taking them in, and how often.
    bounced: Vec<(merge::KeyPath, u8)>,
    /// Keys that follow something only this window has (where one of its windows stands, say): it writes them,
    /// it no longer takes them in. Without this two windows would hand such a key back and forth for ever.
    own: Vec<merge::KeyPath>,
}

macro_rules! settings_fields {
    ($m:ident) => {
        $m!(
            revision, language, language_chosen, recent_files, view, edit, game, compile, ui, browser, keybindings,
            selection, brush, workflow, instances, visibility, helpers, mesh, entities, render, lighting, placement,
            physics, startup, launch, content, health, lab, mcp, grid, discord, scan, update, sniffer, blender, vtf,
            input, livelink, vertex, automation, transitions, layout, overlays, tour, privacy, seamless, budget,
            mod_profiles, mods, sky_align
        )
    };
}

/// Every top-level key written out, also the tables the file leaves out while they hold defaults, so that two
/// windows changing different keys of such a table do not see "the whole table" as changed. A new field of
/// `Settings` does not compile here until it is added to the list above.
pub(crate) fn full_table(s: &Settings) -> Table {
    macro_rules! put {
        ($($f:ident),*) => {{
            let Settings { $($f),* } = s;
            let mut t = Table::new();
            $(
                match Value::try_from($f) {
                    Ok(v) => {
                        t.insert(stringify!($f).to_owned(), v);
                    }
                    Err(e) => log::warn!("settings sync: {} cannot be compared: {e}", stringify!($f)),
                }
            )*
            t
        }};
    }
    merge::explode(settings_fields!(put))
}

pub(crate) fn from_full(t: Table) -> Result<Settings, toml::de::Error> {
    Value::Table(merge::implode(t)).try_into()
}

/// What the settings hold that the file never does (`#[serde(skip)]`): kept across a rebuild from tables.
/// `tests::every_unsaved_field_is_kept` counts the skip attributes so that a new one is not forgotten here.
fn keep_unsaved(new: &mut Settings, old: &Settings) {
    new.mod_profiles.backup_pending = old.mod_profiles.backup_pending;
    new.game.map_game = old.game.map_game.clone();
    new.compile.target = old.compile.target.clone();
    new.compile.target_dir = old.compile.target_dir.clone();
    new.sniffer.geometry = old.sniffer.geometry;
    new.sniffer.map_file = old.sniffer.map_file;
}

fn same_mod(a: &Settings, b: &Settings) -> bool {
    a.mod_profiles.active.trim().eq_ignore_ascii_case(b.mod_profiles.active.trim())
}

/// The live settings of the active mod as one value.
fn mod_block(s: &Settings) -> crate::mod_profiles::ModProfile {
    let mut p = crate::mod_profiles::ModProfile::default();
    crate::mod_profiles::capture(s, &mut p);
    p
}

/// Make the active mod's live settings of `m` those of `from`.
fn impose_mod_block(m: &mut Settings, from: &Settings) {
    let Some(mut p) = from.mod_profiles.active().cloned() else { return };
    crate::mod_profiles::capture(from, &mut p);
    let map_game = m.game.map_game.take();
    crate::mod_profiles::apply(m, &p);
    m.game.map_game = map_game;
}
impl SettingsSync {
    /// Read the settings file once: the settings (as `Settings::load_or_default`) and the sync that remembers them.
    pub fn load(path: &Path) -> (Settings, SettingsSync) {
        let stamp = stamp_of(path);
        let text = std::fs::read_to_string(path).ok();
        let (settings, _) = Settings::from_text(text.as_deref(), path);
        let sync = SettingsSync { path: path.to_path_buf(), base: full_table(&settings),
            stamp,
            watch: None,
            taken: Vec::new(),
            bounced: Vec::new(),
            own: Vec::new(),
        };
        (settings, sync)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Start the watcher: `wake` is called (from its thread) when the file changed and then stayed the same for a
    /// moment, so a file that is still being written is not read half way. It ends with this `SettingsSync`.
    pub fn watch(&mut self, wake: impl Fn() + Send + 'static) {
        let watch = Arc::new(Watch::default());
        let weak = Arc::downgrade(&watch);
        let path = self.path.clone();
        let mut seen = self.stamp;
        let spawned = std::thread::Builder::new().name("settings-watch".to_owned()).spawn(move || {
            let mut pending: Option<Stamp> = None;
            loop {
                std::thread::sleep(WATCH_EVERY);
                let Some(watch) = weak.upgrade() else { break };
                let now = stamp_of(&path);
                if now == seen {
                    pending = None;
                } else if pending == Some(now) {
                    seen = now;
                    pending = None;
                    watch.changed.store(true, Ordering::Relaxed);
                    wake();
                } else {
                    pending = Some(now);
                }
            }
        });
        match spawned {
            Ok(_) => self.watch = Some(watch),
            Err(e) => log::warn!("settings sync: no watcher thread, other windows' changes come in at the next save: {e}"),
        }
    }

    /// The watcher saw a change since the last call.
    pub fn changed(&self) -> bool {
        self.watch.as_ref().is_some_and(|w| w.changed.swap(false, Ordering::Relaxed))
    }

    /// Take in what the file says now, if it changed since this window last read or wrote it. True when the live
    /// settings changed. A file that cannot be read (half written, a typo) is left for the next change.
    pub fn poll(&mut self, cur: &mut Settings) -> bool {
        let stamp = stamp_of(&self.path);
        if stamp == self.stamp {
            return false;
        }
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(_) if stamp.is_some() => {
                // Locked for a moment (another window replacing it, a virus scanner): this change is not seen yet,
                // so the stamp stays and the next frame tries again.
                if let Some(w) = &self.watch {
                    w.changed.store(true, Ordering::Relaxed);
                }
                return false;
            }
            Err(_) => {
                self.stamp = stamp;
                return false;
            }
        };
        self.stamp = stamp;
        if text.trim().is_empty() {
            return false;
        }
        let (disk, valid) = Settings::from_text(Some(&text), &self.path);
        valid && self.take_in(&disk, cur)
    }

    /// Save what this window changed. `cur` also takes in what the others saved meanwhile.
    pub fn save(&mut self, cur: &mut Settings) -> std::io::Result<Saved> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _lock = FileLock::acquire(&self.path);
        let text = std::fs::read_to_string(&self.path).ok();
        let disk = text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .map(|t| Settings::from_text(Some(t), &self.path))
            .and_then(|(d, valid)| valid.then_some(d));
        let merged = match &disk {
            Some(disk) => {
                let cur_full = full_table(cur);
                self.note_bounces(&cur_full);
                self.merged(cur, &cur_full, disk)
            }
            None => cur.clone(),
        };
        let out = render(&merged, disk.as_ref().and(text.as_deref()))?;
        let written = text.as_deref() != Some(out.as_str());
        if written {
            if merged.mod_profiles.backup_pending
                && let Some(b) = crate::mod_profiles::backup_before_migration(&self.path)
            {
                log::info!("settings backed up before the mod profiles conversion: {}", b.display());
            }
            if disk.is_none() && text.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                // The file could not be read (a typo in a hand edit): it is replaced as before, but a copy stays.
                let _ = std::fs::copy(&self.path, self.path.with_extension("toml.invalid.bak"));
            }
            write_atomic(&self.path, &out)?;
        }
        self.stamp = stamp_of(&self.path);
        let taken_in = self.take_in(&merged, cur);
        Ok(Saved { written, taken_in })
    }

    /// The file's settings with this window's own changes put in.
    fn merged(&self, cur: &Settings, cur_full: &Table, disk: &Settings) -> Settings {
        let mine = merge::diff(&self.base, cur_full);
        if mine.is_empty() {
            return disk.clone();
        }
        let disk_full = full_table(disk);
        let mut t = disk_full.clone();
        for op in &mine {
            match (op, merge::list_cap(op.path())) {
                (Op::Set(p, v), Some(cap)) => {
                    let v = merge::merge_lists(merge::get(&self.base, p), v, merge::get(&disk_full, p), cap);
                    merge::apply(&mut t, &Op::Set(p.clone(), v));
                }
                _ => merge::apply(&mut t, op),
            }
        }
        let mut m = match from_full(t) {
            Ok(m) => m,
            Err(e) => {
                log::warn!("settings sync: the merged settings do not read back ({e}); this window's are written");
                return cur.clone();
            }
        };
        keep_unsaved(&mut m, disk);
        m.mod_profiles.backup_pending |= cur.mod_profiles.backup_pending;
        self.merge_mod_block(&mut m, cur, disk);
        m
    }

    /// A key that was taken in and is back at this window's old value a moment later is not a choice somebody
    /// made here: the window works it out from its own state. The second time it becomes this window's own.
    fn note_bounces(&mut self, cur_full: &Table) {
        let taken = std::mem::take(&mut self.taken);
        for (path, before, at) in taken {
            if at.elapsed() > BOUNCE {
                continue;
            }
            let now = merge::get(cur_full, &path);
            if now == merge::get(&self.base, &path) {
                self.taken.push((path, before, at));
            } else if now == before.as_ref() {
                let n = match self.bounced.iter_mut().find(|(p, _)| *p == path) {
                    Some((_, n)) => {
                        *n += 1;
                        *n
                    }
                    None => {
                        self.bounced.push((path.clone(), 1));
                        1
                    }
                };
                if n >= 2 && !self.own.contains(&path) {
                    log::info!("settings sync: {} follows this window, it is no longer taken in", path.join("."));
                    self.own.push(path);
                }
            }
        }
    }

    /// The live settings of the active mod are one block: they follow `mod_profiles.active`.
    fn merge_mod_block(&self, m: &mut Settings, cur: &Settings, disk: &Settings) {
        if cur.mod_profiles.active().is_none() || disk.mod_profiles.active().is_none() {
            return;
        }
        let Ok(base) = from_full(self.base.clone()) else { return };
        if !same_mod(&base, cur) {
            // This window switched the mod: the block is this window's as a whole.
            impose_mod_block(m, cur);
        } else if !same_mod(disk, cur) {
            // Another window switched the mod and this one stays on its own: the file's block is the other mod's.
            // What this window changed in its block goes to its own profile.
            if mod_block(cur) != mod_block(&base)
                && let Some(p) = m.mod_profiles.find_mut(&cur.mod_profiles.active)
            {
                crate::mod_profiles::capture(cur, p);
            }
            impose_mod_block(m, disk);
        }
    }

    /// Take `disk` in: every key this window did not change itself and that is not held back. `base` follows.
    fn take_in(&mut self, disk: &Settings, cur: &mut Settings) -> bool {
        let disk_full = full_table(disk);
        let theirs = merge::diff(&self.base, &disk_full);
        if theirs.is_empty() {
            return false;
        }
        let cur_full = full_table(cur);
        let mine = merge::diff(&self.base, &cur_full);
        let other_mod = !same_mod(disk, cur);
        let own = &self.own;
        let held = |p: &[String]| {
            merge::touches(p, HELD)
                || (other_mod && merge::touches(p, MOD_BLOCK))
                || own.iter().any(|o| merge::related(o, p))
        };
        let mut taken = Vec::new();
        let mut base = self.base.clone();
        let mut live = cur_full.clone();
        let mut changed = false;
        for op in &theirs {
            let p = op.path();
            if merge::get(&cur_full, p) == op.value() {
                merge::apply(&mut base, op);
            } else if mine.iter().any(|m| merge::related(m.path(), p)) {
                // Both changed it: this window's value stays and is written at its next save. The recently used
                // lists keep both sides' new entries.
                if let (Op::Set(_, v), Some(cap)) = (op, merge::list_cap(p))
                    && let Some(mine) = merge::get(&cur_full, p)
                    && !held(p)
                {
                    let both = merge::merge_lists(merge::get(&self.base, p), mine, Some(v), cap);
                    merge::apply(&mut base, op);
                    changed |= Some(&both) != merge::get(&cur_full, p);
                    merge::apply(&mut live, &Op::Set(p.to_vec(), both));
                }
            } else if !held(p) {
                taken.push((p.to_vec(), merge::get(&cur_full, p).cloned(), Instant::now()));
                merge::apply(&mut base, op);
                merge::apply(&mut live, op);
                changed = true;
            }
        }
        if !changed {
            self.base = base;
            return false;
        }
        match from_full(live) {
            Ok(mut new) => {
                keep_unsaved(&mut new, cur);
                self.base = base;
                self.taken.extend(taken);
                *cur = new;
                true
            }
            Err(e) => {
                log::warn!("settings sync: the other window's settings do not read here ({e}); nothing was taken in");
                false
            }
        }
    }
}
const WATCH_EVERY: Duration = Duration::from_millis(700);
const LOCK_WAIT: Duration = Duration::from_secs(3);
/// How soon after taking a key in a window must have put its old value back for it to count as a bounce.
const BOUNCE: Duration = Duration::from_secs(10);

/// `settings.toml.lock` beside the file, locked by the system while one window reads, merges and writes. The
/// system drops the lock when the process ends, so a crashed window never blocks the others.
struct FileLock(std::fs::File);

impl FileLock {
    /// None: no lock could be had (a read-only folder, or another window held it for seconds). The save goes on:
    /// the file is still replaced in one step, only a change saved in that very moment could be lost.
    fn acquire(settings: &Path) -> Option<FileLock> {
        let path = settings.with_extension("toml.lock");
        let file = match std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("settings sync: cannot open {}: {e}", path.display());
                return None;
            }
        };
        let end = Instant::now() + LOCK_WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Some(FileLock(file)),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(4));
                }
                Err(e) => {
                    log::warn!("settings sync: saving without the lock {}: {e}", path.display());
                    return None;
                }
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("toml.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            // A reader (another window, an editor, a virus scanner) has the file open for a moment.
            Err(_) if tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        }
    }
}

/// At most this many keys of the file are tried for "does this build read it?" in one save.
const CARRY_TRIES: usize = 48;

/// The text to write: the settings as always, plus the keys of the file this build does not read (a newer or
/// another build wrote them). With nothing to carry the text is exactly what `Settings::save` wrote.
fn render(m: &Settings, disk_text: Option<&str>) -> std::io::Result<String> {
    let plain = toml::to_string_pretty(m).map_err(std::io::Error::other)?;
    let Some(raw) = disk_text.and_then(|t| t.parse::<Table>().ok()) else { return Ok(plain) };
    let Ok(read) = Value::Table(raw.clone()).try_into::<Settings>() else { return Ok(plain) };
    let (Ok(known), Ok(mut out)) = (Table::try_from(&read), Table::try_from(m)) else { return Ok(plain) };
    let mut carry = Carry { raw: &raw, read: &read, tries: CARRY_TRIES, carried: 0 };
    carry.walk(&raw, &known, &mut out, &mut Vec::new());
    if carry.carried == 0 {
        return Ok(plain);
    }
    toml::to_string_pretty(&out).map_err(std::io::Error::other)
}

struct Carry<'a> {
    raw: &'a Table,
    read: &'a Settings,
    tries: usize,
    carried: usize,
}

impl Carry<'_> {
    /// `raw`: the file. `known`: what this build writes after reading the file. `out`: what is about to be written.
    fn walk(&mut self, raw: &Table, known: &Table, out: &mut Table, path: &mut Vec<String>) {
        for (k, rv) in raw {
            path.push(k.clone());
            let none = Table::new();
            match (known.get(k), rv, out.get_mut(k)) {
                // A table on both sides: look inside. (`known` has none when the file's table held defaults.)
                (Some(Value::Table(_)) | None, Value::Table(rt), Some(Value::Table(ot))) => {
                    let kt = known.get(k).and_then(Value::as_table).unwrap_or(&none);
                    self.walk(rt, kt, ot, path);
                }
                (None, _, None) => {
                    if self.unread(path) {
                        out.insert(k.clone(), rv.clone());
                        self.carried += 1;
                    }
                }
                (Some(Value::Table(kt)), Value::Table(rt), None) => {
                    // The table is back at its defaults and no longer written: its unknown keys still are.
                    let mut ot = Table::new();
                    self.walk(rt, kt, &mut ot, path);
                    if !ot.is_empty() {
                        out.insert(k.clone(), Value::Table(ot));
                    }
                }
                _ => {}
            }
            path.pop();
        }
    }

    /// Taking the key out of the file changes nothing this build reads: an unknown key (or a default written out).
    /// A key that is read but not written back (an old name that is converted) is not carried.
    fn unread(&mut self, path: &[String]) -> bool {
        if self.tries == 0 {
            return false;
        }
        self.tries -= 1;
        let mut without = self.raw.clone();
        merge::apply(&mut without, &Op::Remove(path.to_vec()));
        Value::Table(without).try_into::<Settings>().is_ok_and(|s| s == *self.read)
    }
}