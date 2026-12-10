//! CSEET: the in-editor guided tour. The steps are data (`data/tours.toml`, or `tours.toml` in the settings
//! folder), the state of the running tour lives in `AppState::ui.tour` so the UI, MCP and tests drive the same
//! thing, and the saved progress is `settings.tour`.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use parking_lot::RwLock;
use serde::Deserialize;

use crate::i18n::{Lang, TrTable};
use crate::state::AppState;

pub const BUILTIN: &str = include_str!("../data/tours.toml");

/// Text in several languages; English is the fallback.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Text(pub BTreeMap<String, String>);

impl Text {
    pub fn get(&self, lang: Lang) -> &str {
        self.0
            .get(lang.code())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.0.get("en"))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.0.values().all(|s| s.trim().is_empty())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Step {
    pub id: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub open: Option<String>,
    #[serde(default)]
    pub requires: Option<String>,
    #[serde(default)]
    pub title: Text,
    #[serde(default)]
    pub body: Text,
    #[serde(default)]
    pub missing: Text,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Track {
    pub id: String,
    #[serde(default)]
    pub title: Text,
    #[serde(default)]
    pub summary: Text,
    #[serde(default, rename = "step")]
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Tours {
    #[serde(default, rename = "track")]
    pub tracks: Vec<Track>,
}

impl Tours {
    pub fn parse(text: &str) -> Result<Tours, String> {
        let tours: Tours = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut ids = HashSet::new();
        for t in &tours.tracks {
            if t.id.trim().is_empty() || !ids.insert(t.id.as_str()) {
                return Err(format!("track id {:?} is empty or repeated", t.id));
            }
            let mut steps = HashSet::new();
            for s in &t.steps {
                if s.id.trim().is_empty() || !steps.insert(s.id.as_str()) {
                    return Err(format!("{}: step id {:?} is empty or repeated", t.id, s.id));
                }
                if s.body.is_empty() && s.missing.is_empty() {
                    return Err(format!("{}/{}: no text", t.id, s.id));
                }
            }
        }
        Ok(tours)
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }
}

/// The tours in use: the settings-folder copy when it parses, otherwise the built-in file.
pub fn tours() -> &'static Tours {
    static TOURS: OnceLock<Tours> = OnceLock::new();
    TOURS.get_or_init(|| {
        let custom = crate::settings::Settings::config_dir().join("tours.toml");
        if let Ok(text) = std::fs::read_to_string(&custom) {
            match Tours::parse(&text) {
                Ok(t) if !t.tracks.is_empty() => return t,
                Ok(_) => {}
                Err(e) => log::warn!("{}: {e}; using the built-in tours", custom.display()),
            }
        }
        Tours::parse(BUILTIN).unwrap_or_default()
    })
}

fn features() -> &'static RwLock<HashSet<String>> {
    static F: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();
    F.get_or_init(Default::default)
}

/// Placeholder hook: a branch that adds a feature a tour step `requires` (for example `offline_mode` from
/// cseet-netsec, or `quiet_mode`) registers it at start-up, and the step shows its real text.
pub fn register_feature(name: &str) {
    features().write().insert(name.to_owned());
}

pub fn has_feature(name: &str) -> bool {
    features().read().contains(name)
}

/// What a step shows once its feature hook is resolved; `None`: skip it.
pub fn step_body(step: &Step, lang: Lang) -> Option<&str> {
    match &step.requires {
        Some(f) if !has_feature(f) => (!step.missing.is_empty()).then(|| step.missing.get(lang)),
        _ => Some(step.body.get(lang)),
    }
}

/// Replace `{key:action_id}` with the action's current shortcut (or "no shortcut").
pub fn expand_keys(state: &AppState, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("{key:") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 5..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let id = &after[..end];
        let label = crate::Action::from_id(id)
            .and_then(|a| state.keys.shortcut(a))
            .map(|sc| crate::actions::shortcut_label(&sc))
            .unwrap_or_else(|| crate::i18n::tr("tour.no_shortcut").to_owned());
        out.push_str(&label);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The running tour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TourRun {
    pub track: Option<String>,
    pub step: usize,
    /// +1 or -1: where to go when the current step must be skipped (target missing).
    pub dir: i8,
    /// Show the "take a tour?" card (after the setup assistant, or from Help > Tutorials).
    pub offer: bool,
    /// The step whose `open` hook already ran.
    pub opened: Option<(String, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Next,
    Back,
    Skip,
}

pub fn start(state: &mut AppState, track: &str, resume: bool) -> Result<(), String> {
    let t = tours().track(track).ok_or_else(|| format!("no tutorial track {track:?}"))?;
    let at = if resume { state.settings.tour.progress.get(track).copied().unwrap_or(0) } else { 0 };
    let run = &mut state.ui.tour;
    run.track = Some(t.id.clone());
    run.step = at.min(t.steps.len().saturating_sub(1));
    run.dir = 1;
    run.offer = false;
    run.opened = None;
    settle(state);
    Ok(())
}

/// Stop the tour and keep where it was, so it can resume.
pub fn stop(state: &mut AppState) {
    if let Some(id) = state.ui.tour.track.take() {
        state.settings.tour.progress.insert(id, state.ui.tour.step);
        state.settings_dirty = true;
    }
    state.ui.tour.opened = None;
}

/// Move the running tour. Returns false when it ended.
pub fn step(state: &mut AppState, m: Move) -> bool {
    let Some(id) = state.ui.tour.track.clone() else { return false };
    let len = tours().track(&id).map_or(0, |t| t.steps.len());
    match m {
        Move::Skip => {
            stop(state);
            return false;
        }
        Move::Back => {
            state.ui.tour.step = state.ui.tour.step.saturating_sub(1);
            state.ui.tour.dir = -1;
        }
        Move::Next => {
            if state.ui.tour.step + 1 >= len {
                finish(state, &id);
                return false;
            }
            state.ui.tour.step += 1;
            state.ui.tour.dir = 1;
        }
    }
    state.settings.tour.progress.insert(id, state.ui.tour.step);
    state.settings_dirty = true;
    settle(state)
}

fn finish(state: &mut AppState, id: &str) {
    state.ui.tour.track = None;
    state.ui.tour.opened = None;
    state.settings.tour.progress.remove(id);
    state.settings.tour.done.insert(id.to_owned());
    state.settings_dirty = true;
}

/// Skip steps whose feature hook is missing and has no fallback text. Returns false when the tour ended.
fn settle(state: &mut AppState) -> bool {
    let lang = crate::i18n::lang();
    skip_while(state, |s| step_body(s, lang).is_none())
}

/// Skip steps the predicate rejects, in the current direction; at the start, turn around.
pub fn skip_while(state: &mut AppState, skip: impl Fn(&Step) -> bool) -> bool {
    let Some(id) = state.ui.tour.track.clone() else { return false };
    let Some(t) = tours().track(&id) else {
        state.ui.tour.track = None;
        return false;
    };
    let mut guard = 0;
    while let Some(s) = t.steps.get(state.ui.tour.step) {
        if !skip(s) {
            return true;
        }
        guard += 1;
        if guard > t.steps.len() * 2 + 2 {
            break;
        }
        if state.ui.tour.dir < 0 && state.ui.tour.step == 0 {
            state.ui.tour.dir = 1;
            continue;
        }
        if state.ui.tour.dir < 0 {
            state.ui.tour.step -= 1;
        } else if state.ui.tour.step + 1 < t.steps.len() {
            state.ui.tour.step += 1;
        } else {
            finish(state, &id);
            return false;
        }
    }
    if state.ui.tour.track.is_some() && t.steps.get(state.ui.tour.step).is_none() {
        finish(state, &id);
    }
    state.ui.tour.track.is_some()
}

pub fn current(state: &AppState) -> Option<(&'static Track, &'static Step)> {
    let id = state.ui.tour.track.as_deref()?;
    let t = tours().track(id)?;
    Some((t, t.steps.get(state.ui.tour.step)?))
}

/// JSON-friendly progress of every track.
pub fn progress(state: &AppState) -> Vec<(String, usize, usize, bool)> {
    tours()
        .tracks
        .iter()
        .map(|t| {
            let at = if state.ui.tour.track.as_deref() == Some(t.id.as_str()) {
                state.ui.tour.step
            } else {
                state.settings.tour.progress.get(&t.id).copied().unwrap_or(0)
            };
            (t.id.clone(), at, t.steps.len(), state.settings.tour.done.contains(&t.id))
        })
        .collect()
}

pub const TR: TrTable = &[
    ("tour.menu", "Tutorials", "Tutoriels"),
    ("tour.next", "Next", "Suivant"),
    ("tour.back", "Back", "Retour"),
    ("tour.skip", "Skip", "Passer"),
    ("tour.finish", "Finish", "Terminer"),
    ("tour.dont_show", "Don't show again", "Ne plus afficher"),
    ("tour.step_of", "{0} of {1}", "{0} sur {1}"),
    ("tour.offer_title", "Take a quick tour?", "Une visite rapide ?"),
    (
        "tour.offer_body",
        "Short guided tours point at the real buttons. You can open them later from Help > Tutorials.",
        "De courtes visites guidées montrent les vrais boutons. Vous pourrez les rouvrir via Aide > Tutoriels.",
    ),
    ("tour.not_now", "Not now", "Pas maintenant"),
    ("tour.resume", "Resume ({0} of {1})", "Reprendre ({0} sur {1})"),
    ("tour.restart", "Start over", "Recommencer"),
    ("tour.done_mark", "done", "terminé"),
    ("tour.reset_hints", "Show overlay hints again", "Réafficher les astuces des overlays"),
    ("tour.no_shortcut", "no shortcut", "pas de raccourci"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_tours_parse_with_three_tracks_in_three_languages() {
        let t = Tours::parse(BUILTIN).expect("tours.toml");
        let ids: Vec<&str> = t.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["hammerpp", "whats_new", "turn_off"]);
        for track in &t.tracks {
            for lang in ["en", "fr", "ru"] {
                assert!(track.title.0.contains_key(lang), "{} title {lang}", track.id);
            }
            for s in &track.steps {
                for lang in ["en", "fr", "ru"] {
                    assert!(
                        s.title.0.contains_key(lang) && s.body.0.contains_key(lang),
                        "{}/{} {lang}",
                        track.id,
                        s.id
                    );
                    let body = s.body.0.get(lang).map(String::as_str).unwrap_or("");
                    assert!(body.len() < 400, "{}/{} is too long", track.id, s.id);
                    assert!(!body.contains('\u{2013}') && !body.contains('\u{2014}'));
                }
            }
        }
        assert!(Tours::parse("[[track]]\nid = \"a\"\n[[track]]\nid = \"a\"\n").is_err());
        assert!(Tours::parse("[[track]]\nid = \"a\"\n[[track.step]]\nid = \"s\"\n").is_err(), "no text");
    }

    #[test]
    fn next_back_skip_and_resume() {
        let mut state = crate::testing::test_state();
        start(&mut state, "hammerpp", false).unwrap();
        assert_eq!(current(&state).unwrap().1.id, "welcome");
        assert!(step(&mut state, Move::Next));
        assert!(step(&mut state, Move::Next));
        assert_eq!(state.ui.tour.step, 2);
        assert!(step(&mut state, Move::Back));
        assert_eq!(state.ui.tour.step, 1);
        assert!(!step(&mut state, Move::Skip));
        assert!(state.ui.tour.track.is_none());
        assert_eq!(state.settings.tour.progress.get("hammerpp"), Some(&1));
        start(&mut state, "hammerpp", true).unwrap();
        assert_eq!(state.ui.tour.step, 1);
        while step(&mut state, Move::Next) {}
        assert!(state.settings.tour.done.contains("hammerpp"));
        assert!(!state.settings.tour.progress.contains_key("hammerpp"));
        assert!(start(&mut state, "nope", false).is_err());
    }

    #[test]
    fn missing_targets_and_features_are_skipped_gracefully() {
        let mut state = crate::testing::test_state();
        start(&mut state, "hammerpp", false).unwrap();
        // Pretend the layout presets anchor does not exist: the UI skips over it.
        state.ui.tour.step = 5;
        state.ui.tour.dir = 1;
        assert!(step(&mut state, Move::Next));
        assert_eq!(current(&state).unwrap().1.id, "layout_presets");
        assert!(skip_while(&mut state, |s| s.target.as_deref() == Some("layout.presets")));
        assert_eq!(current(&state).unwrap().1.id, "tools");
        state.ui.tour.dir = -1;
        state.ui.tour.step = 6;
        assert!(skip_while(&mut state, |s| s.target.as_deref() == Some("layout.presets")));
        assert_eq!(current(&state).unwrap().1.id, "buttons");
        // offline_mode is not registered on this branch: the fallback text is shown.
        let t = tours().track("turn_off").unwrap();
        let offline = t.steps.iter().find(|s| s.id == "offline").unwrap();
        assert!(step_body(offline, Lang::En).unwrap().contains("comes with"));
        register_feature("offline_mode");
        assert!(step_body(offline, Lang::En).unwrap().contains("stops every network use"));
        // Every step skipped: the tour ends instead of looping.
        start(&mut state, "whats_new", false).unwrap();
        assert!(!skip_while(&mut state, |_| true));
        assert!(state.ui.tour.track.is_none());
    }

    #[test]
    fn shortcuts_are_filled_in() {
        let state = crate::testing::test_state();
        let text = expand_keys(&state, "P is {key:toggle_grid_3d}, none {key:no_such_action} {key:");
        assert!(text.starts_with("P is P,"), "{text}");
        assert!(text.ends_with("{key:"), "{text}");
    }
}
