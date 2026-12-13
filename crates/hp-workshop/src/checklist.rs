//! The re-runnable release checklist: one entry per report item (per map where it applies), done or not.
//! Automatic checks tick themselves when a re-run no longer reports them; user ticks are kept.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::audit::{Action, Report};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Entry {
    pub title: String,
    pub map: Option<String>,
    pub kind: String,
    pub severity: String,
    pub done: bool,
    /// "open", "resolved" (no longer reported), or "ticked" (by the user).
    pub status: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Checklist {
    pub target: String,
    pub mod_dir: String,
    pub runs: u32,
    pub entries: BTreeMap<String, Entry>,
    pub decisions: BTreeMap<String, String>,
}

pub fn key(id: &str, map: Option<&str>) -> String {
    match map {
        Some(m) => format!("{id}@{m}"),
        None => id.to_owned(),
    }
}

impl Checklist {
    pub fn load(path: &Path) -> Checklist {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }

    /// Merges a new audit run.
    pub fn sync(&mut self, report: &Report) {
        if self.target != report.target || self.mod_dir != report.mod_dir {
            let decisions = std::mem::take(&mut self.decisions);
            *self = Checklist { target: report.target.clone(), mod_dir: report.mod_dir.clone(), decisions, ..Default::default() };
        }
        self.runs += 1;
        let mut seen = std::collections::BTreeSet::new();
        for it in &report.items {
            let k = key(&it.id, it.map.as_deref());
            seen.insert(k.clone());
            let kind = match &it.action {
                Action::Auto { .. } => "auto",
                Action::User { .. } => "user",
                Action::Decision { .. } => "decision",
            };
            let e = self.entries.entry(k.clone()).or_default();
            e.title = it.title.clone();
            e.map = it.map.clone();
            e.kind = kind.to_owned();
            e.severity = format!("{:?}", it.severity).to_ascii_lowercase();
            if e.status == "resolved" || e.status.is_empty() {
                e.done = false;
                e.status = "open".to_owned();
            }
            if kind == "decision" && self.decisions.contains_key(&it.id) {
                e.done = true;
                e.status = "ticked".to_owned();
            }
        }
        for (k, e) in self.entries.iter_mut() {
            if !seen.contains(k) && e.status != "ticked" {
                e.done = true;
                e.status = "resolved".to_owned();
            }
        }
    }

    pub fn set(&mut self, key: &str, done: bool) -> Result<(), String> {
        let e = self.entries.get_mut(key).ok_or_else(|| format!("no checklist entry {key:?}"))?;
        e.done = done;
        e.status = if done { "ticked" } else { "open" }.to_owned();
        Ok(())
    }

    pub fn decide(&mut self, id: &str, choice: &str) {
        self.decisions.insert(id.to_owned(), choice.to_owned());
        if let Some(e) = self.entries.get_mut(id) {
            e.done = true;
            e.status = "ticked".to_owned();
        }
    }

    pub fn is_done(&self, id: &str, map: Option<&str>) -> bool {
        self.entries.get(&key(id, map)).is_some_and(|e| e.done)
    }

    /// Per map: (open, done).
    pub fn per_map(&self) -> BTreeMap<String, (usize, usize)> {
        let mut out: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for e in self.entries.values() {
            if let Some(m) = &e.map {
                let s = out.entry(m.clone()).or_default();
                if e.done {
                    s.1 += 1;
                } else {
                    s.0 += 1;
                }
            }
        }
        out
    }

    pub fn to_markdown(&self, report: &Report) -> String {
        let mut md = report.to_markdown(&|id, map| self.is_done(id, map));
        let per = self.per_map();
        md.push_str("\n## Checklist by map\n\n| Map | open | done |\n|---|---|---|\n");
        for m in &report.maps {
            let (o, d) = per.get(&m.map).copied().unwrap_or((0, 0));
            md.push_str(&format!("| {} | {o} | {d} |\n", m.map));
        }
        if !self.decisions.is_empty() {
            md.push_str("\n## Decisions\n\n");
            for (k, v) in &self.decisions {
                md.push_str(&format!("- {k}: `{v}`\n"));
            }
        }
        md
    }
}