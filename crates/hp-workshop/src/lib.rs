//! CSEET "Prep for Workshop": audits a mod against a Workshop target's rules (built-in table, offline), recommends a
//! release shape, applies automatic fixes to a staging copy only (never the mod folder), and keeps a re-runnable
//! checklist that exports as markdown. Nothing here uploads or publishes.

pub mod audit;
pub mod bsp;
pub mod checklist;
pub mod closure;
pub mod fix;
pub mod rules;
pub mod scan;

#[cfg(test)]
mod tests;

pub use audit::{Action, AuditOptions, Item, Report, Severity, Shape, Tick, run_audit, run_audit_with};
pub use checklist::Checklist;
pub use fix::{FixOptions, FixResult, apply_fixes};
pub use rules::{Target, rules, target};

use std::sync::{Mutex, MutexGuard, OnceLock};

/// What the editor remembers between calls: the last report, the decisions and whether the window is open.
#[derive(Default)]
pub struct Session {
    pub report: Option<Report>,
    pub last_options: Option<AuditOptions>,
    pub decisions: std::collections::BTreeMap<String, String>,
    pub show_window: bool,
    pub last_fix: Option<FixResult>,
}

pub fn session() -> MutexGuard<'static, Session> {
    static S: OnceLock<Mutex<Session>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Session::default())).lock().unwrap_or_else(|p| p.into_inner())
}
