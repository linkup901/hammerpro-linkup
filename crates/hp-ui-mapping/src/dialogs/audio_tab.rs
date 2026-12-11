//! CSEET: the Audio tab of Map information: runs the audio audit (QA, footsteps, acoustic probes, occlusion,
//! zoning, ambient suggestions) and the loudness report in the background, lists what they found (click to
//! select) and offers the fixes, each one undo step: add the suggested ambient sounds, remove them, lower the
//! radii of sounds heard through walls. The map's audio audit settings are edited here too.

use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{RichText, Ui};
use hp_app::audio_content::{self as ac, AudioIndex, AudioSummary, LoudRow};
use hp_app::{AppState, t, tf, theme};
use hp_editor::audio_audit::{self as aa, OcclusionFix};
use hp_editor::limits::snapshot::MapSnapshot;
use hp_editor::{ObjRef, Severity};

use crate::util::request_center;

const LIST: usize = 200;

#[derive(Default)]
pub(crate) struct AudioTab {
    job: Option<Receiver<AudioSummary>>,
    pub(crate) summary: Option<AudioSummary>,
    loud_job: Option<Receiver<(Vec<LoudRow>, usize)>>,
    pub(crate) loud: Option<(Vec<LoudRow>, usize)>,
    pub(crate) status: Option<String>,
    settings: Option<aa::AudioAuditSettings>,
}

impl AudioTab {
    pub(crate) fn running(&self) -> bool {
        self.job.is_some() || self.loud_job.is_some()
    }

    /// Starts the audit of the open map in the background.
    pub(crate) fn start(&mut self, state: &mut AppState) {
        let snap = MapSnapshot::capture(&state.doc);
        let k = ac::material_knowledge(state, &snap);
        let content = AudioIndex::of_state(state);
        let settings = state.doc.audio_audit_settings();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("hp-audio-audit".into()).spawn(move || {
            hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
            let _ = tx.send(ac::audio_summary(&snap, &k, &content, &settings));
        });
        if spawned.is_ok() {
            self.job = Some(rx);
            self.status = None;
        }
    }

    /// Measures the map's sound files in the background.
    pub(crate) fn start_loudness(&mut self, state: &AppState) {
        let content = AudioIndex::of_state(state);
        let Some(fs) = content.fs().cloned() else {
            self.status = Some(t!("audio.no_content").to_owned());
            return;
        };
        let used: Vec<String> = content.used_sounds(state.doc.scene().entities().values().map(|n| &n.entity)).into_iter().collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("hp-audio-loudness".into()).spawn(move || {
            hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
            let (rows, failed) = ac::loudness(&fs, &used);
            let _ = tx.send((rows, failed.len()));
        });
        if spawned.is_ok() {
            self.loud_job = Some(rx);
        }
    }

    /// Waits for the running jobs (tests).
    #[cfg(test)]
    pub(crate) fn wait(&mut self) {
        if let Some(rx) = self.job.take() {
            self.summary = rx.recv().ok();
        }
        if let Some(rx) = self.loud_job.take() {
            self.loud = rx.recv().ok();
        }
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(s) => {
                    self.summary = Some(s);
                    self.job = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.job = None,
            }
        }
        if let Some(rx) = &self.loud_job {
            match rx.try_recv() {
                Ok(s) => {
                    self.loud = Some(s);
                    self.loud_job = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.loud_job = None,
            }
        }
    }

    /// Adds the suggested ambient sounds (one undo step). Returns how many entities were added.
    pub(crate) fn add_ambient(&mut self, state: &mut AppState) -> usize {
        let Some(s) = &self.summary else { return 0 };
        let st = state.doc.audio_audit_settings();
        let staged = hp_app::review::staging_on(state)
            && hp_app::review::begin(state, hp_app::review::Source::Audio, "ambient_suggest");
        let r = state.doc.add_ambient_sounds(&s.ambient, &s.quiet, &st.quiet_soundscape, &st.ambient_tag, &st.ambient_visgroup);
        if staged {
            hp_app::review::finish(state, "Add ambient sounds");
        }
        match r {
            Ok(ids) => {
                self.status = Some(tf!("audio.added", ids.len()));
                ids.len()
            }
            Err(e) => {
                self.status = Some(e.to_string());
                0
            }
        }
    }

    pub(crate) fn strip_ambient(&mut self, state: &mut AppState) -> usize {
        let tag = state.doc.audio_audit_settings().ambient_tag;
        let staged = hp_app::review::staging_on(state)
            && hp_app::review::begin(state, hp_app::review::Source::Audio, "ambient_suggest");
        let r = state.doc.strip_ambient_sounds(&tag);
        if staged {
            hp_app::review::finish(state, "Remove ambient sounds");
        }
        match r {
            Ok(n) => {
                self.status = Some(tf!("audio.removed", n));
                n
            }
            Err(e) => {
                self.status = Some(e.to_string());
                0
            }
        }
    }

    pub(crate) fn lower_radii(&mut self, state: &mut AppState) -> usize {
        let Some(s) = &self.summary else { return 0 };
        let list: Vec<(u32, f64)> = s
            .leaks
            .iter()
            .filter_map(|l| if let OcclusionFix::LowerRadius(r) = l.fix { Some((l.source, r)) } else { None })
            .collect();
        let staged = hp_app::review::staging_on(state)
            && hp_app::review::begin(state, hp_app::review::Source::Audio, "sound_occlusion");
        let r = state.doc.set_ambient_radii(&list);
        if staged {
            hp_app::review::finish(state, "Lower sound radii");
        }
        match r {
            Ok(n) => {
                self.status = Some(tf!("audio.lowered", n));
                n
            }
            Err(e) => {
                self.status = Some(e.to_string());
                0
            }
        }
    }

    pub(crate) fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        self.poll();
        if self.running() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(self.job.is_none(), egui::Button::new(t!("audio.analyze"))).on_hover_text(t!("audio.analyze_tip")).clicked() {
                self.start(state);
            }
            if ui
                .add_enabled(self.loud_job.is_none(), egui::Button::new(t!("audio.loudness")))
                .on_hover_text(t!("audio.loudness_tip"))
                .clicked()
            {
                self.start_loudness(state);
            }
            if self.running() {
                hp_app::widgets::spinner(ui);
            }
        });
        if let Some(s) = &self.status {
            ui.label(RichText::new(s).weak());
        }
        egui::ScrollArea::vertical().id_salt("hp_map_info_audio").auto_shrink([false, false]).show(ui, |ui| {
            self.summary_ui(ui, state);
            self.loudness_ui(ui);
            self.settings_ui(ui, state);
        });
    }

    fn summary_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        let Some(s) = &self.summary else {
            ui.label(RichText::new(t!("audio.not_run")).weak());
            return;
        };
        if !s.mounted {
            ui.label(RichText::new(t!("audio.no_content")).color(theme::warning()));
        }
        let sev = |x: Severity| s.issues.iter().filter(|i| i.severity == x).count();
        let mismatched = s.areas.iter().filter(|a| a.mismatch != aa::Mismatch::None).count();
        egui::Grid::new("hp_map_info_audio_grid").num_columns(2).spacing([24.0, 4.0]).striped(true).show(ui, |ui| {
            let row = |ui: &mut Ui, k: &str, v: String| {
                ui.label(k);
                ui.label(RichText::new(v).monospace());
                ui.end_row();
            };
            row(ui, t!("audio.content"), tf!("audio.content_counts", s.soundscripts, s.soundscapes));
            row(ui, t!("audio.qa"), tf!("audio.qa_counts", sev(Severity::Error), sev(Severity::Warning), sev(Severity::Info)));
            row(ui, t!("audio.footsteps"), tf!("audio.footstep_counts", s.footsteps.len(), s.footsteps.iter().map(|r| r.faces.len()).sum::<usize>()));
            row(ui, t!("audio.probes"), tf!("audio.probe_counts", s.probes, s.spacing, s.areas.len(), mismatched));
            row(ui, t!("audio.uncovered"), s.uncovered_probes.to_string());
            row(ui, t!("audio.leaks"), s.leaks.len().to_string());
            row(ui, t!("audio.zoning"), s.zoning.len().to_string());
            row(ui, t!("audio.ambient"), tf!("audio.ambient_counts", s.ambient.len(), s.quiet.len()));
            row(ui, t!("audio.time"), format!("{} ms", s.ms));
        });
        let mut select: Option<Vec<ObjRef>> = None;
        ui.collapsing(tf!("audio.qa_list", s.issues.len()), |ui| {
            for i in s.issues.iter().take(LIST) {
                let color = match i.severity {
                    Severity::Error => theme::error(),
                    Severity::Warning => theme::warning(),
                    _ => ui.visuals().weak_text_color(),
                };
                let text = RichText::new(&i.message).small().color(color);
                if i.objects.is_empty() {
                    ui.label(text);
                } else if ui.link(text).on_hover_text(i.code).clicked() {
                    select = Some(i.objects.iter().map(|id| ObjRef::Entity(*id)).collect());
                }
            }
        });
        ui.collapsing(tf!("audio.footstep_list", s.footsteps.len()), |ui| {
            for r in s.footsteps.iter().take(LIST) {
                let what = if r.code == "footstep_no_surfaceprop" {
                    tf!("audio.footstep_none", &r.material, r.faces.len())
                } else {
                    tf!("audio.footstep_wrong", &r.material, &r.surfaceprop, r.expected.map_or("?", aa::Family::id), r.faces.len())
                };
                if ui.link(RichText::new(what).small()).clicked() {
                    let mut objs: Vec<ObjRef> = r.faces.iter().map(|f| ObjRef::Solid(f.solid)).collect();
                    objs.dedup();
                    select = Some(objs);
                }
            }
        });
        ui.collapsing(tf!("audio.area_list", s.areas.len()), |ui| {
            let mut areas: Vec<&aa::Area> = s.areas.iter().filter(|a| a.probes.len() >= 2).collect();
            areas.sort_by(|a, b| b.probes.len().cmp(&a.probes.len()));
            for a in areas.into_iter().take(LIST) {
                let scape = a.soundscape.as_ref().map_or_else(|| t!("audio.no_soundscape").to_owned(), |x| x.1.clone());
                let text = tf!(
                    "audio.area",
                    a.index,
                    a.probes.len(),
                    aa::preset_name(a.preset),
                    a.preset,
                    format!("{:.1}", a.rt60),
                    scape,
                    a.mismatch.id()
                );
                let color = match a.mismatch {
                    aa::Mismatch::Strong => theme::error(),
                    aa::Mismatch::Weak => theme::warning(),
                    aa::Mismatch::None => ui.visuals().text_color(),
                };
                if ui.link(RichText::new(text).small().color(color)).clicked()
                    && let Some((id, _)) = &a.soundscape
                {
                    select = Some(vec![ObjRef::Entity(*id)]);
                }
            }
        });
        ui.collapsing(tf!("audio.leak_list", s.leaks.len()), |ui| {
            for l in s.leaks.iter().take(LIST) {
                let fix = match l.fix {
                    OcclusionFix::LowerRadius(r) => tf!("audio.fix_lower", format!("{r:.0}")),
                    OcclusionFix::SplitByArea => t!("audio.fix_split").to_owned(),
                    OcclusionFix::SwitchToSoundscape => t!("audio.fix_soundscape").to_owned(),
                };
                let text = tf!("audio.leak", &l.sound, l.leaks, l.in_range, format!("{:.0}", l.worst_db), fix);
                if ui.link(RichText::new(text).small()).clicked() {
                    select = Some(vec![ObjRef::Entity(l.source)]);
                }
            }
        });
        ui.collapsing(tf!("audio.zoning_list", s.zoning.len()), |ui| {
            for z in s.zoning.iter().take(LIST) {
                ui.label(RichText::new(&z.reason).small());
            }
        });
        ui.collapsing(tf!("audio.ambient_list", s.ambient.len()), |ui| {
            for a in s.ambient.iter().take(LIST) {
                let sound = a.sound.clone().unwrap_or_else(|| t!("audio.no_sound").to_owned());
                let text = tf!("audio.ambient_row", a.kind.id(), &a.why, sound);
                if ui.link(RichText::new(text).small()).clicked() {
                    select = Some(vec![a.source]);
                }
            }
            for q in &s.quiet {
                ui.label(RichText::new(tf!("audio.quiet_row", q.area, q.probes, aa::preset_name(q.dsp))).small().weak());
            }
        });
        let can_add = s.ambient.iter().any(|a| a.sound.is_some()) || (!s.quiet.is_empty() && !state.doc.audio_audit_settings().quiet_soundscape.is_empty());
        let can_lower = s.leaks.iter().any(|l| matches!(l.fix, OcclusionFix::LowerRadius(_)));
        let tag = state.doc.audio_audit_settings().ambient_tag;
        let tagged = !state.doc.tagged_entities(&tag).is_empty();
        let mut act = 0;
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(can_add, egui::Button::new(t!("audio.add_ambient"))).on_hover_text(t!("audio.add_ambient_tip")).clicked() {
                act = 1;
            }
            if ui.add_enabled(tagged, egui::Button::new(t!("audio.strip_ambient"))).on_hover_text(t!("audio.strip_ambient_tip")).clicked() {
                act = 2;
            }
            if ui.add_enabled(can_lower, egui::Button::new(t!("audio.lower_radii"))).on_hover_text(t!("audio.lower_radii_tip")).clicked() {
                act = 3;
            }
        });
        if let Some(objs) = select {
            let objs: Vec<ObjRef> = objs.into_iter().filter(|o| state.doc.scene().contains(*o)).collect();
            if !objs.is_empty() {
                state.doc.set_selection(&objs);
                request_center(state);
            }
        }
        match act {
            1 => {
                self.add_ambient(state);
            }
            2 => {
                self.strip_ambient(state);
            }
            3 => {
                self.lower_radii(state);
            }
            _ => {}
        }
    }

    fn loudness_ui(&self, ui: &mut Ui) {
        let Some((rows, failed)) = &self.loud else { return };
        ui.add_space(6.0);
        hp_app::widgets::section(ui, &tf!("audio.loudness_title", rows.len(), failed));
        let flagged: Vec<&LoudRow> = rows.iter().filter(|r| !r.flags.is_empty()).collect();
        if flagged.is_empty() {
            ui.label(RichText::new(t!("audio.loudness_ok")).weak());
        }
        for r in flagged.into_iter().take(LIST) {
            ui.label(
                RichText::new(tf!(
                    "audio.loud_row",
                    &r.path,
                    format!("{:.1}", r.peak_db),
                    format!("{:.1}", r.rms_db),
                    format!("{:+.1}", r.vs_group_db),
                    r.flags.join(", ")
                ))
                .small(),
            );
        }
    }

    fn settings_ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        ui.add_space(6.0);
        let mut st = self.settings.take().unwrap_or_else(|| state.doc.audio_audit_settings());
        let (mut save, mut revert) = (false, false);
        ui.collapsing(t!("audio.settings"), |ui| {
            egui::Grid::new("hp_audio_settings").num_columns(2).show(ui, |ui| {
                ui.label(t!("audio.tag"));
                ui.text_edit_singleline(&mut st.ambient_tag);
                ui.end_row();
                ui.label(t!("audio.visgroup"));
                ui.text_edit_singleline(&mut st.ambient_visgroup);
                ui.end_row();
                ui.label(t!("audio.quiet_soundscape")).on_hover_text(t!("audio.quiet_soundscape_tip"));
                ui.text_edit_singleline(&mut st.quiet_soundscape);
                ui.end_row();
                ui.label(t!("audio.spacing"));
                ui.add(egui::DragValue::new(&mut st.probe_spacing).range(64.0..=2048.0).speed(8.0));
                ui.end_row();
                ui.label(t!("audio.leak_db"));
                ui.add(egui::DragValue::new(&mut st.leak_db).range(3.0..=120.0).speed(0.5));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                save = ui.button(t!("audio.save_settings")).clicked();
                revert = ui.button(t!("audio.reload_settings")).clicked();
            });
        });
        if save {
            st.ambient_tag = aa::one_word(&st.ambient_tag).unwrap_or_else(|| aa::DEFAULT_AMBIENT_TAG.to_owned());
            st.quiet_soundscape = aa::one_word(&st.quiet_soundscape).unwrap_or_default();
            st.ambient_visgroup = st.ambient_visgroup.replace('"', "");
            match state.doc.set_audio_audit_settings(&st) {
                Ok(_) => self.status = Some(t!("audio.saved").to_owned()),
                Err(e) => self.status = Some(e.to_string()),
            }
        } else if !revert {
            self.settings = Some(st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_actions_and_ui() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        state.doc.create_point_entity("env_fire", glam::DVec3::new(32.0, 32.0, 16.0), &[]).unwrap();
        state.doc.create_point_entity("ambient_generic", glam::DVec3::new(64.0, 64.0, 64.0), &[]).unwrap();
        let mut st = state.doc.audio_audit_settings();
        st.sounds.insert(aa::AmbientKind::Fire, vec!["ambient/fire/fire_small_loop1.wav".into()]);
        state.doc.set_audio_audit_settings(&st).unwrap();
        let mut tab = AudioTab::default();
        tab.start(&mut state);
        tab.wait();
        let s = tab.summary.as_ref().expect("summary");
        assert!(s.issues.iter().any(|i| i.code == "ambient_no_sound"));
        assert_eq!(s.ambient.len(), 1);
        assert_eq!(tab.add_ambient(&mut state), 1);
        assert_eq!(state.doc.undo_label(), Some("Add ambient sounds"));
        assert_eq!(tab.strip_ambient(&mut state), 1);
        assert_eq!(tab.lower_radii(&mut state), 0);
        tab.start_loudness(&state);
        assert!(tab.status.is_some());

    }
}
