//! CSEET: the Transitions tab of Map information (transition sync) and the "looks like it follows" prompt.
//!
//! The tab lists the changelevels of the map, the problems of its confirmed pairs, the mod map order of the
//! active game, and compares the area around a landmark with the other map side by side. "Copy from other
//! map" changes only the open map, in one undo step.

use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{RichText, Ui};
use hp_app::settings::PairAnswer;
use hp_app::settings::transitions::{Suggestion, changelevel_links, maps_in_folder, suggestions};
use hp_app::transition_sync as ts;
use hp_app::{AppState, t, tf, theme};
use hp_editor::transition::{self as tr, DiffStatus, MapSummary, PairIssue, TransitionCompare};
use hp_editor::{Document, ObjRef, SelectOp};

mod world;

type CompareJob = Receiver<Result<Document, String>>;

#[derive(Default)]
pub(crate) struct TransitionsTab {
    world: world::Panel,
    doc_key: Option<(crate::util::DocKey, String)>,
    pub(crate) issues: Vec<PairIssue>,
    pub(crate) summary: MapSummary,
    job: Option<(String, String, CompareJob)>,
    pub(crate) compared: Option<(String, Document, TransitionCompare)>,
    pub(crate) chosen: Vec<bool>,
    pub(crate) error: Option<String>,
    pub(crate) maps_text: String,
    pub(crate) maps_text_for: Option<String>,
    pub(crate) message: Option<String>,
}

fn status_text(s: DiffStatus) -> &'static str {
    match s {
        DiffStatus::OnlyHere => t!("transitions.only_here"),
        DiffStatus::OnlyOther => t!("transitions.only_other"),
        DiffStatus::Changed => t!("transitions.changed"),
    }
}

pub(crate) fn issue_text(i: &PairIssue) -> String {
    match i.code {
        "changelevel_target_missing" => tf!("transitions.issue_missing", i.changelevel, &i.map),
        "changelevel_target_no_landmark" => tf!("transitions.issue_no_landmark", i.changelevel, &i.map, &i.landmark),
        "changelevel_no_reverse" => tf!("transitions.issue_no_reverse", &i.map, &i.landmark),
        _ => tf!("transitions.issue_angles", &i.landmark, &i.map),
    }
}

impl TransitionsTab {
    pub(crate) fn refresh(&mut self, state: &AppState) {
        let order = ts::order(state).cloned().unwrap_or_default();
        let key = (crate::util::DocKey::of(&state.doc), format!("{order:?}"));
        if self.doc_key.as_ref() == Some(&key) {
            return;
        }
        self.world.invalidate();
        self.summary = MapSummary::of_document(&state.doc);
        self.issues = tr::pair_issues_in_folder(&state.doc, &|a, b| order.confirmed(a, b));
        self.doc_key = Some(key);
    }

    fn start_compare(&mut self, state: &AppState, map: &str, landmark: &str) {
        let Some(path) = state.doc.path().or(state.doc.opened_from()).map(std::path::Path::to_path_buf) else {
            self.error = Some(t!("transitions.save_first").to_owned());
            return;
        };
        let m = map.to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("hp-transition-compare".into()).spawn(move || {
            hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
            let _ = tx.send(tr::open_paired(&path, &m).map(|(_, d)| d).map_err(|e| e.to_string()));
        });
        if spawned.is_ok() {
            self.error = None;
            self.message = None;
            self.job = Some((map.to_owned(), landmark.to_owned(), rx));
        }
    }

    fn poll(&mut self, state: &AppState) -> bool {
        let Some((map, landmark, rx)) = &self.job else { return false };
        match rx.try_recv() {
            Ok(Ok(other)) => {
                match tr::compare(&state.doc, &other, landmark, state.settings.transitions.radius()) {
                    Ok(cmp) => {
                        self.chosen = vec![false; cmp.diffs.len()];
                        self.compared = Some((map.clone(), other, cmp));
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
                self.job = None;
            }
            Ok(Err(e)) => {
                self.error = Some(e);
                self.job = None;
            }
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => self.job = None,
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn wait(&mut self, state: &AppState) {
        while self.job.is_some() {
            if !self.poll(state) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub(crate) fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        self.refresh(state);
        if self.poll(state) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        egui::ScrollArea::vertical().id_salt("hp_map_info_transitions").auto_shrink([false, false]).show(ui, |ui| {
            if self.world.ui(ui, state) {
                self.world.invalidate();
                self.compared = None;
                self.job = None;
                self.message = Some(t!("world.saved").to_owned());
                return;
            }
            ui.add_space(8.0);
            self.changelevels_ui(ui, state);
            ui.add_space(8.0);
            self.compare_ui(ui, state);
            ui.add_space(8.0);
            self.order_ui(ui, state);
        });
    }

    fn changelevels_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        hp_app::widgets::section(ui, t!("transitions.changelevels"));
        if self.summary.changelevels.is_empty() {
            ui.label(RichText::new(t!("transitions.none")).weak());
            return;
        }
        let mut compare: Option<(String, String)> = None;
        let mut confirm: Option<String> = None;
        let me = ts::current_map(&state.doc).map(|(_, n)| n);
        for c in &self.summary.changelevels {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} \u{2192} {}", c.id, c.map)).monospace());
                ui.label(RichText::new(tf!("transitions.landmark", &c.landmark)).weak());
                if c.map.is_empty() || c.landmark.is_empty() {
                    return;
                }
                if ts::confirmed(state, &c.map) {
                    let busy = self.job.is_some();
                    if ui.add_enabled(!busy && me.is_some(), egui::Button::new(t!("transitions.compare"))).clicked() {
                        compare = Some((c.map.clone(), c.landmark.clone()));
                    }
                } else if ui
                    .add_enabled(me.is_some(), egui::Button::new(t!("transitions.confirm")))
                    .on_hover_text(t!("transitions.confirm_tip"))
                    .clicked()
                {
                    confirm = Some(c.map.clone());
                }
            });
        }
        if let (Some(other), Some(me)) = (confirm, &me) {
            ts::answer(state, me, &other, PairAnswer::Yes);
            state.runtime.health.recheck = true;
        }
        if let Some((m, l)) = compare {
            self.start_compare(state, &m, &l);
        }
        for i in &self.issues {
            let color = if matches!(i.code, "changelevel_target_missing" | "changelevel_target_no_landmark") {
                theme::warning()
            } else {
                theme::info()
            };
            ui.label(RichText::new(issue_text(i)).color(color));
        }
    }

    fn compare_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        if self.job.is_some() {
            ui.horizontal(|ui| {
                hp_app::widgets::spinner(ui);
                ui.label(RichText::new(t!("transitions.comparing")).weak());
            });
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(theme::error()));
        }
        if let Some(m) = &self.message {
            ui.label(RichText::new(m).color(theme::success()));
        }
        let Some((map, other, cmp)) = &self.compared else { return };
        hp_app::widgets::section(ui, &tf!("transitions.compare_title", &cmp.landmark, map));
        ui.label(tf!(
            "transitions.summary",
            cmp.same,
            cmp.count(DiffStatus::OnlyHere),
            cmp.count(DiffStatus::OnlyOther),
            cmp.count(DiffStatus::Changed),
            cmp.radius
        ));
        if let Some(h) = cmp.offset_hint {
            ui.label(RichText::new(tf!("transitions.offset_hint", h.x, h.y, h.z)).color(theme::warning()));
        }
        let mut select: Option<ObjRef> = None;
        egui::Grid::new("hp_transition_diffs").striped(true).num_columns(4).show(ui, |ui| {
            ui.label("");
            ui.label(RichText::new(t!("transitions.col_status")).strong());
            ui.label(RichText::new(t!("transitions.col_here")).strong());
            ui.label(RichText::new(t!("transitions.col_other")).strong());
            ui.end_row();
            for (i, d) in cmp.diffs.iter().enumerate() {
                if let Some(c) = self.chosen.get_mut(i) {
                    ui.checkbox(c, "");
                }
                ui.label(format!("{} {}", d.kind.as_str(), status_text(d.status)));
                let here = if d.here.is_some() { d.label.as_str() } else { "-" };
                let theirs = match d.status {
                    DiffStatus::Changed => d.other_label.as_str(),
                    DiffStatus::OnlyOther => d.label.as_str(),
                    DiffStatus::OnlyHere => "-",
                };
                if ui.add(egui::Label::new(here).truncate().sense(egui::Sense::click())).clicked() {
                    select = d.here;
                }
                ui.add(egui::Label::new(theirs).truncate());
                ui.end_row();
            }
        });
        if let Some(o) = select {
            state.doc.select(&[o], SelectOp::Replace);
        }
        let picked: Vec<usize> = self.chosen.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect();
        let mut apply = false;
        ui.horizontal(|ui| {
            if ui.button(t!("transitions.choose_all")).clicked() {
                self.chosen.iter_mut().for_each(|c| *c = true);
            }
            if ui.button(t!("transitions.choose_none")).clicked() {
                self.chosen.iter_mut().for_each(|c| *c = false);
            }
            apply = ui
                .add_enabled(!picked.is_empty(), egui::Button::new(tf!("transitions.copy", picked.len())))
                .on_hover_text(t!("transitions.copy_tip"))
                .clicked();
        });
        if apply {
            match state.doc.copy_from_other(other, cmp, &picked) {
                Ok(r) => {
                    self.message = Some(tf!("transitions.copied", r.removed, r.added));
                    state.runtime.health.recheck = true;
                    let (m, l) = (map.clone(), cmp.landmark.clone());
                    self.compared = None;
                    self.start_compare(state, &m, &l);
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }

    fn order_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        let game = state.settings.game.active_game().to_owned();
        hp_app::widgets::section(ui, &tf!("transitions.order_title", &game));
        ui.label(RichText::new(t!("transitions.order_help")).weak());
        let current = ts::order(state).map(|o| o.maps.join("\n")).unwrap_or_default();
        if self.maps_text_for.as_deref() != Some(&format!("{game}\n{current}")) {
            self.maps_text.clone_from(&current);
            self.maps_text_for = Some(format!("{game}\n{current}"));
        }
        ui.add(egui::TextEdit::multiline(&mut self.maps_text).desired_rows(4).hint_text(t!("transitions.order_hint")));
        ui.horizontal(|ui| {
            let dirty = self.maps_text != current;
            if ui.add_enabled(dirty, egui::Button::new(t!("transitions.order_apply"))).clicked() {
                let maps: Vec<String> = self.maps_text.lines().map(str::to_owned).collect();
                ts::order_mut(state).set_maps(maps);
                state.runtime.health.recheck = true;
            }
            let can = ts::current_map(&state.doc).is_some();
            if ui
                .add_enabled(can, egui::Button::new(t!("transitions.import")))
                .on_hover_text(t!("transitions.import_tip"))
                .clicked()
            {
                let n = ts::import_from_folder(state);
                self.message = Some(tf!("transitions.imported", n));
                state.runtime.health.recheck = true;
            }
        });
        let answers: Vec<(String, PairAnswer)> =
            ts::order(state).map(|o| o.answers.iter().map(|(k, v)| (k.clone(), *v)).collect()).unwrap_or_default();
        let mut forget: Option<String> = None;
        for (k, v) in &answers {
            ui.horizontal(|ui| {
                let word = match v {
                    PairAnswer::Yes => t!("transitions.yes"),
                    PairAnswer::No => t!("transitions.no"),
                    PairAnswer::Never => t!("transitions.never"),
                };
                ui.label(RichText::new(k.replace('|', " \u{2194} ")).monospace());
                ui.label(RichText::new(word).weak());
                if ui.small_button(t!("transitions.forget")).clicked() {
                    forget = Some(k.clone());
                }
            });
        }
        if let Some(k) = forget {
            ts::order_mut(state).answers.remove(&k);
            state.runtime.health.recheck = true;
        }
    }
}

/// The "hill02 looks like it follows hill01: turn on transition sync between them?" prompt.
#[derive(Default)]
pub(crate) struct TransitionPrompt {
    for_map: Option<std::path::PathBuf>,
    job: Option<Receiver<Guess>>,
    pub(crate) pending: Vec<Suggestion>,
    /// CSEET: shown now (Checks and automation decides when it may show: interval, Quiet mode).
    pub(crate) showing: bool,
}

/// What the background thread found in the folder of the open map. The filter is None when no pair may be
/// suggested for this map at all (a working copy, a test copy of a mod, an ignored folder).
type Guess = (Vec<String>, Vec<(String, String)>, Option<ts::SuggestFilter>);

/// What a click in the prompt does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromptChoice {
    Answer(PairAnswer),
    /// "Don't ask again": `transitions.suggest_pairs` off, for every map.
    StopAsking,
}

impl TransitionPrompt {
    fn clear(&mut self) {
        self.for_map = None;
        self.job = None;
        self.pending.clear();
        self.showing = false;
    }

    fn refresh(&mut self, state: &AppState) {
        if !state.settings.transitions.suggest_pairs {
            // Forgets the map too, so turning the suggestions back on looks again.
            self.clear();
            return;
        }
        let Some((dir, me)) = ts::current_map(&state.doc) else {
            self.clear();
            return;
        };
        let key = dir.join(&me);
        if self.for_map.as_ref() == Some(&key) {
            return;
        }
        self.clear();
        self.for_map = Some(key);
        let filter = ts::SuggestFilter::from_settings(&state.settings);
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("hp-transition-guess".into()).spawn(move || {
            hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
            // Working copies and test copies of a mod are never offered a pair: nothing is read for them.
            let guess = if filter.skips_map(&dir, &me) {
                (Vec::new(), Vec::new(), None)
            } else {
                (maps_in_folder(&dir), changelevel_links(&dir), Some(filter))
            };
            let _ = tx.send(guess);
        });
        if spawned.is_ok() {
            self.job = Some(rx);
        }
    }

    fn poll(&mut self, state: &AppState) {
        let Some(rx) = &self.job else { return };
        match rx.try_recv() {
            Ok((maps, mut links, filter)) => {
                if let (Some((_, me)), Some(filter)) = (ts::current_map(&state.doc), filter) {
                    for c in MapSummary::of_document(&state.doc).changelevels {
                        if !c.map.is_empty() {
                            links.push((me.clone(), tr::map_key(&c.map)));
                        }
                    }
                    self.pending = filter.keep(suggestions(ts::order(state), &me, &maps, &links));
                }
                self.job = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.job = None,
        }
    }

    #[cfg(test)]
    pub(crate) fn wait(&mut self, state: &AppState) {
        self.refresh(state);
        while self.job.is_some() {
            self.poll(state);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        self.refresh(state);
        self.poll(state);
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let Some(s) = self.pending.first().cloned() else {
            self.showing = false;
            return;
        };
        // Turned off while it was on screen (Quiet mode, the task set to Off, the setting): it goes away at
        // once, and a prompt left open on one map never carries over to the next.
        if !ts::prompt_allowed(state) {
            self.showing = false;
            return;
        }
        if !self.showing {
            if !hp_app::automation::task_due(state, ts::PROMPT_TASK) {
                return;
            }
            hp_app::automation::task_ran(state, ts::PROMPT_TASK);
            self.showing = true;
        }
        let mut answer: Option<PromptChoice> = None;
        hp_app::chrome::Window::new(t!("transitions.prompt_title"))
            .id(egui::Id::unique("hp_transition_prompt"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
            .show(ctx, |ui| {
                ui.label(tf!("transitions.prompt", &s.second, &s.first));
                let why = if s.reason == "changelevel" { t!("transitions.why_changelevel") } else { t!("transitions.why_name") };
                ui.label(RichText::new(why).weak().small());
                ui.horizontal(|ui| {
                    if ui.button(t!("transitions.yes")).clicked() {
                        answer = Some(PromptChoice::Answer(PairAnswer::Yes));
                    }
                    if ui.button(t!("transitions.no")).clicked() {
                        answer = Some(PromptChoice::Answer(PairAnswer::No));
                    }
                    if ui.button(t!("transitions.never")).on_hover_text(t!("transitions.never_tip")).clicked() {
                        answer = Some(PromptChoice::Answer(PairAnswer::Never));
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(t!("transitions.stop_asking")).on_hover_text(t!("transitions.stop_asking_tip")).clicked() {
                        answer = Some(PromptChoice::StopAsking);
                    }
                    ui.label(RichText::new(t!("transitions.stop_asking_where")).weak().small());
                });
            });
        if let Some(a) = answer {
            self.choose(state, &s, a);
            // The settings are saved by a frame a moment later: make sure one comes, also in an idle editor.
            ctx.request_repaint_after(std::time::Duration::from_millis(2200));
        }
    }

    /// A click in the prompt: the answer for the pair on screen, or "Don't ask again" for every pair.
    pub(crate) fn choose(&mut self, state: &mut AppState, s: &Suggestion, choice: PromptChoice) {
        match choice {
            PromptChoice::Answer(a) => {
                ts::answer(state, &s.first, &s.second, a);
                state.runtime.health.recheck = true;
                if !self.pending.is_empty() {
                    self.pending.remove(0);
                }
            }
            PromptChoice::StopAsking => {
                ts::stop_suggesting(state);
                state.notify(hp_app::Severity::Info, t!("transitions.stopped"));
                self.clear();
            }
        }
        self.showing = false;
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;

    #[test]
    fn tab_compares_copies_and_prompt_remembers() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let dir = std::env::temp_dir().join(format!("hp_trans_ui_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let mut other = Document::new_empty();
        other.create_point_entity("info_landmark", DVec3::new(500.0, 0.0, 0.0), &[kv("targetname", "lm")]).expect("lm");
        other
            .create_point_entity("prop_static", DVec3::new(532.0, 0.0, 0.0), &[kv("model", "models/a.mdl")])
            .expect("prop");
        other.save(&dir.join("hill02.vmf")).expect("save");
        let mut state = hp_app::testing::test_state();
        // The temp folder is one of the default `mods.ignore_paths`: nothing would be suggested there.
        state.settings.mods.ignore_paths.clear();
        state.doc = Document::new_empty();
        state.doc.create_point_entity("info_landmark", DVec3::ZERO, &[kv("targetname", "lm")]).expect("lm");
        state
            .doc
            .create_point_entity("trigger_changelevel", DVec3::ZERO, &[kv("map", "hill02"), kv("landmark", "lm")])
            .expect("cl");
        state.doc.save(&dir.join("hill01.vmf")).expect("save");
        let mut prompt = TransitionPrompt::default();
        prompt.wait(&state);
        assert_eq!(prompt.pending.len(), 1);
        hp_app::testing::run_ctx(&mut state, |ctx, state| prompt.show(ctx, state));
        ts::answer(&mut state, "hill01", "hill02", PairAnswer::Yes);
        let mut again = TransitionPrompt::default();
        again.wait(&state);
        assert!(again.pending.is_empty(), "answered pairs are not offered again");
        let mut tab = TransitionsTab::default();
        tab.refresh(&state);
        assert_eq!(tab.issues.len(), 1, "{:?}", tab.issues);
        tab.start_compare(&state, "hill02", "lm");
        tab.wait(&state);
        let (_, _, cmp) = tab.compared.as_ref().expect("compared");
        assert_eq!(cmp.count(DiffStatus::OnlyOther), 1);
        hp_app::testing::run_ui(&mut state, |ui, state| tab.ui(ui, state));
        let (_, other, cmp) = tab.compared.take().expect("compared");
        let r = state.doc.copy_from_other(&other, &cmp, &[0]).expect("copy");
        assert_eq!(r.added, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn save_map(dir: &std::path::Path, name: &str, target: &str) -> Document {
        let kv = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        let mut doc = Document::new_empty();
        doc.create_point_entity("info_landmark", DVec3::ZERO, &[kv("targetname", "lm")]).expect("lm");
        doc.create_point_entity("trigger_changelevel", DVec3::ZERO, &[kv("map", target), kv("landmark", "lm")])
            .expect("cl");
        doc.save(&dir.join(format!("{name}.vmf"))).expect("save");
        doc
    }

    #[test]
    fn prompt_stops_asking_and_never_offers_working_copies() {
        use hp_app::i18n::{Lang, has_translation, set_lang};
        let _lang = crate::lang_lock();
        crate::register_translations();
        let dir = std::env::temp_dir().join(format!("hp_trans_prompt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        save_map(&dir, "hill02", "hill01");
        save_map(&dir, "hill02_review", "hill01");
        save_map(&dir, "hill02.acoustic_probes-review", "hill01");
        let mut state = hp_app::testing::test_state();
        state.settings.mods.ignore_paths.clear();
        state.doc = save_map(&dir, "hill01", "hill02");
        let mut prompt = TransitionPrompt::default();
        prompt.wait(&state);
        let pairs: Vec<(&str, &str)> = prompt.pending.iter().map(|s| (s.first.as_str(), s.second.as_str())).collect();
        assert_eq!(pairs, [("hill01", "hill02")], "the review copies beside the map are not offered");
        let s = prompt.pending[0].clone();
        hp_app::testing::run_ctx(&mut state, |ctx, state| prompt.show(ctx, state));
        assert!(prompt.showing);
        for lang in [Lang::Fr, Lang::Ru, Lang::En] {
            set_lang(lang);
            hp_app::testing::run_ctx(&mut state, |ctx, state| prompt.show(ctx, state));
        }
        for key in
            ["transitions.stop_asking", "transitions.stop_asking_tip", "transitions.stop_asking_where", "transitions.stopped"]
        {
            assert!(crate::tr::transitions::TR.iter().any(|(k, _, _)| *k == key), "missing English/French text {key}");
            assert!(has_translation(key, Lang::Ru), "missing Russian text {key}");
        }
        assert!(t!("transitions.stop_asking_tip").contains("Settings > Transitions"));
        assert!(t!("transitions.stopped").contains("Settings > Transitions"));

        // Quiet mode or the task set to Off takes the prompt off the screen at once.
        hp_app::automation::apply_command(&mut state, "global quiet on").expect("quiet");
        hp_app::testing::run_ctx(&mut state, |ctx, state| prompt.show(ctx, state));
        assert!(!prompt.showing, "Quiet mode hides a prompt that is on screen");
        hp_app::automation::apply_command(&mut state, "global quiet off").expect("quiet");
        prompt.showing = true;
        hp_app::automation::apply_command(&mut state, "transition_sync interval off").expect("off");
        hp_app::testing::run_ctx(&mut state, |ctx, state| prompt.show(ctx, state));
        assert!(!prompt.showing, "the task set to Off hides a prompt that is on screen");
        hp_app::automation::apply_command(&mut state, "transition_sync interval 5").expect("on");

        // "Don't ask again": the setting goes off, is marked for saving, and no pair is answered.
        state.settings_dirty = false;
        prompt.choose(&mut state, &s, PromptChoice::StopAsking);
        assert!(!state.settings.transitions.suggest_pairs);
        assert!(state.settings_dirty);
        assert!(prompt.pending.is_empty() && !prompt.showing);
        assert!(ts::order(&state).is_none_or(|o| o.answers.is_empty()), "no pair was answered");
        let mut again = TransitionPrompt::default();
        again.wait(&state);
        hp_app::testing::run_ctx(&mut state, |ctx, state| again.show(ctx, state));
        assert!(again.pending.is_empty() && !again.showing, "nothing is offered while the setting is off");

        // Settings > Transitions turns it back on: the same map is looked at again.
        state.settings.transitions.suggest_pairs = true;
        prompt.wait(&state);
        assert_eq!(prompt.pending.len(), 1);
        // The answers for one pair still work.
        prompt.choose(&mut state, &s, PromptChoice::Answer(PairAnswer::No));
        assert_eq!(ts::order(&state).and_then(|o| o.answer("hill01", "hill02")), Some(PairAnswer::No));
        assert!(prompt.pending.is_empty());

        // A working copy open in the editor is never offered a pair.
        state.doc = save_map(&dir, "hill01_review", "hill02");
        prompt.wait(&state);
        assert!(prompt.pending.is_empty(), "{:?}", prompt.pending);
        state.doc = save_map(&dir, "hill03.acoustic_probes-review", "hill02");
        prompt.wait(&state);
        assert!(prompt.pending.is_empty(), "{:?}", prompt.pending);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
