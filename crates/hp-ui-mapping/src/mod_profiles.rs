//! CSEET: the mod profile windows. "New mod found" (non-blocking, corner of the editor), the one-screen Add mod
//! confirmation, "Which mod is this map for?" and the mod health page with a fix button per problem. The logic
//! is in hp_app::mod_profiles; MCP drives the same functions.

use hp_app::mod_profiles::{self as mp, discover, health};
use hp_app::{AppState, Severity};

use crate::dialogs::MapDialog;

pub(crate) fn dialogs() -> Vec<Box<dyn MapDialog>> {
    vec![Box::new(FoundPrompt), Box::new(Confirm), Box::new(AskMap), Box::new(HealthPage::default())]
}

fn report(state: &mut AppState, r: Result<impl Sized, String>) {
    if let Err(e) = r {
        state.notify(Severity::Warning, e);
    }
}

pub(crate) struct FoundPrompt;

impl MapDialog for FoundPrompt {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let Some(first) = state.runtime.mod_profiles.offer.first().cloned() else { return };
        if state.runtime.mod_profiles.confirm.is_some() {
            return;
        }
        let more = state.runtime.mod_profiles.offer.len() - 1;
        let mut answer = None;
        egui::Window::new(hp_app::i18n::tr("modprof.found_title"))
            .id(egui::Id::new("hp_mod_found_prompt"))
            .collapsible(true)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -48.0))
            .show(ctx, |ui| {
                ui.label(hp_app::i18n::tf("modprof.found", &[&first.name]));
                ui.label(egui::RichText::new(first.game_dir.display().to_string()).small().weak());
                if more > 0 {
                    ui.label(egui::RichText::new(format!("+{more}")).small());
                }
                ui.horizontal(|ui| {
                    if ui.button(hp_app::i18n::tr("modprof.set_up")).clicked() {
                        answer = Some(0);
                    }
                    if ui.button(hp_app::i18n::tr("modprof.not_now")).clicked() {
                        answer = Some(1);
                    }
                    if ui.button(hp_app::i18n::tr("modprof.ignore")).clicked() {
                        answer = Some(2);
                    }
                });
            });
        match answer {
            Some(0) => {
                let r = discover::set_up(state, &first.game_dir);
                report(state, r);
            }
            Some(1) => {
                discover::not_now(state, Some(&first.game_dir));
            }
            Some(2) => {
                let r = discover::ignore(state, &first.game_dir);
                report(state, r);
            }
            _ => {}
        }
    }
}

pub(crate) struct Confirm;

impl MapDialog for Confirm {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let Some(a) = state.runtime.mod_profiles.confirm.as_deref().cloned() else { return };
        let mut gen_main = state.runtime.mod_profiles.confirm_main_fgd;
        let mut choice = None;
        let p = &a.profile;
        egui::Window::new(hp_app::i18n::tr("modprof.confirm_title"))
            .id(egui::Id::new("hp_mod_confirm"))
            .collapsible(false)
            .resizable(true)
            .default_width(560.0)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.heading(p.name.as_str());
                egui::Grid::new("hp_mod_confirm_grid").num_columns(2).striped(true).show(ui, |ui| {
                    ui.label(hp_app::i18n::tr("modprof.confirm_game"));
                    ui.label(p.game_dir.display().to_string());
                    ui.end_row();
                    ui.label(hp_app::i18n::tr("modprof.confirm_base"));
                    ui.label(format!("{} ({})", if p.base_game.is_empty() { "?" } else { &p.base_game }, p.base_app_id));
                    ui.end_row();
                    ui.label(hp_app::i18n::tr("modprof.confirm_format"));
                    ui.label(format!(
                        "BSP {} \u{b7} sprp {} \u{b7} {}",
                        a.gameinfo.bsp_version.map_or_else(|| "?".to_owned(), |v| v.to_string()),
                        a.gameinfo.static_props.clone().unwrap_or_else(|| "?".into()),
                        a.gameinfo.limits.clone().unwrap_or_else(|| "?".into())
                    ));
                    ui.end_row();
                    ui.label(hp_app::i18n::tr("modprof.confirm_compilers"));
                    ui.label(p.compilers.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", "));
                    ui.end_row();
                    ui.label(hp_app::i18n::tr("modprof.confirm_exe"));
                    ui.label(p.game_exe.as_ref().map(|e| e.display().to_string()).unwrap_or_else(|| "-".into()));
                    ui.end_row();
                    ui.label(hp_app::i18n::tr("modprof.confirm_maps"));
                    ui.label(p.map_dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join("\n"));
                    ui.end_row();
                });
                ui.separator();
                ui.strong(hp_app::i18n::tr("modprof.confirm_fgds"));
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for f in &a.fgds.files {
                        ui.label(format!("{:?}  {}", f.role, f.path.display())).on_hover_text(f.classes.join(", "));
                    }
                });
                if !a.fgds.clashes.is_empty() {
                    ui.label(egui::RichText::new(hp_app::i18n::tf("modprof.clashes", &[&a.fgds.clashes.len()])).small());
                }
                ui.checkbox(&mut gen_main, hp_app::i18n::tr("modprof.confirm_main_fgd"));
                let warn: Vec<String> = a
                    .gameinfo
                    .warnings
                    .iter()
                    .cloned()
                    .chain(a.fgds.missing_includes.iter().map(|m| format!("{}: @include \"{}\"", m.file.display(), m.include)))
                    .collect();
                if !warn.is_empty() {
                    ui.separator();
                    ui.strong(hp_app::i18n::tr("modprof.confirm_warnings"));
                    for w in warn.iter().take(12) {
                        ui.colored_label(ui.visuals().warn_fg_color, w.as_str());
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(hp_app::i18n::tr("modprof.confirm_add")).clicked() {
                        choice = Some(true);
                    }
                    if ui.button(hp_app::i18n::tr("modprof.cancel")).clicked() {
                        choice = Some(false);
                    }
                });
            });
        state.runtime.mod_profiles.confirm_main_fgd = gen_main;
        match choice {
            Some(true) => match discover::confirm_add(state, true) {
                Ok(id) => state.notify(Severity::Info, hp_app::i18n::tf("modprof.added", &[&id])),
                Err(e) => state.notify(Severity::Warning, e),
            },
            Some(false) => state.runtime.mod_profiles.confirm = None,
            None => {}
        }
    }
}

pub(crate) struct AskMap;

impl MapDialog for AskMap {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let Some((map, ids)) = state.runtime.mod_profiles.ask_map.clone() else { return };
        let mut chosen = None;
        let mut never = false;
        egui::Window::new(hp_app::i18n::tr("modprof.ask_title"))
            .id(egui::Id::new("hp_mod_ask_map"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(hp_app::i18n::tf("modprof.ask_text", &[&map.display()]));
                for id in &ids {
                    let name = state.settings.mod_profiles.find(id).map_or_else(|| id.clone(), |p| p.name.clone());
                    if ui.button(name).clicked() {
                        chosen = Some(id.clone());
                    }
                }
                ui.separator();
                if ui.button(hp_app::i18n::tr("modprof.ask_never")).clicked() {
                    never = true;
                }
            });
        if never {
            state.settings.mod_profiles.never_ask = true;
            state.settings_dirty = true;
            state.runtime.mod_profiles.ask_map = None;
        }
        if let Some(id) = chosen {
            let r = mp::choose_for_map(state, &id);
            report(state, r);
        }
    }
}

#[derive(Default)]
pub(crate) struct HealthPage {
    cache: Option<(String, health::HealthReport)>,
}

impl MapDialog for HealthPage {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let Some(id) = state.runtime.mod_profiles.health_open.clone() else {
            self.cache = None;
            return;
        };
        if self.cache.as_ref().is_none_or(|c| c.0 != id) {
            mp::sync_active(&mut state.settings);
            let Some(p) = state.settings.mod_profiles.find(&id).cloned() else {
                state.runtime.mod_profiles.health_open = None;
                return;
            };
            self.cache = Some((id.clone(), health::check(&p, &hp_fs::detect_steam_libraries())));
        }
        let Some((_, r)) = self.cache.clone() else { return };
        let mut open = true;
        let mut fix = None;
        let mut recheck = false;
        let mut switch_to = None;
        egui::Window::new(hp_app::i18n::tr("modprof.health_title"))
            .id(egui::Id::new("hp_mod_health"))
            .open(&mut open)
            .resizable(true)
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("hp_mod_health_pick").selected_text(r.name.as_str()).show_ui(ui, |ui| {
                        for p in &state.settings.mod_profiles.profiles {
                            if ui.selectable_label(p.id == id, p.name.as_str()).clicked() {
                                switch_to = Some(p.id.clone());
                            }
                        }
                    });
                    if ui.button(hp_app::i18n::tr("modprof.recheck")).clicked() {
                        recheck = true;
                    }
                });
                egui::Grid::new("hp_mod_health_grid").num_columns(2).striped(true).show(ui, |ui| {
                    ui.label(hp_app::i18n::tr("modprof.gameinfo"));
                    ui.label(if r.gameinfo_ok { "OK".to_owned() } else { "!".to_owned() });
                    ui.end_row();
                    ui.label("FGD");
                    ui.label(format!("{} / main: {}", r.fgds.len(), r.main_fgd.as_ref().map_or("-".into(), |m| m.display().to_string())));
                    ui.end_row();
                    ui.label(hp_app::i18n::tr("modprof.confirm_compilers"));
                    ui.label(r.compilers.iter().map(|(n, ok)| format!("{n} {}", if *ok { "\u{2714}" } else { "\u{2718}" })).collect::<Vec<_>>().join(", "));
                    ui.end_row();
                    ui.label(hp_app::i18n::tr("modprof.sprp"));
                    ui.label(format!("{} ({})", r.static_props.clone().unwrap_or_else(|| "?".into()), r.expected_static_props.clone().unwrap_or_else(|| "-".into())));
                    ui.end_row();
                });
                ui.separator();
                if r.problems.is_empty() {
                    ui.label(hp_app::i18n::tr("modprof.health_ok"));
                }
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (i, p) in r.problems.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let color = match p.level {
                                health::Level::Error => ui.visuals().error_fg_color,
                                health::Level::Warning => ui.visuals().warn_fg_color,
                                health::Level::Info => ui.visuals().text_color(),
                            };
                            if ui.button(hp_app::i18n::tr("modprof.fix")).on_hover_text(p.fix.id()).clicked() {
                                fix = Some(i);
                            }
                            ui.colored_label(color, p.text.as_str());
                        });
                    }
                });
            });
        if let Some(next) = switch_to {
            state.runtime.mod_profiles.health_open = Some(next);
            self.cache = None;
            return;
        }
        if let Some(i) = fix {
            let kind = r.problems[i].fix;
            let arg = if kind == health::FixKind::PickGameDir { rfd::FileDialog::new().pick_folder() } else { None };
            if kind != health::FixKind::PickGameDir || arg.is_some() {
                let mut p = state.settings.mod_profiles.find(&id).cloned().unwrap_or_default();
                match health::fix(&mut p, kind, arg.as_deref(), &hp_fs::detect_steam_libraries(), &discover::profiles_dir()) {
                    Ok(done) => {
                        if let Some(t) = state.settings.mod_profiles.find_mut(&id) {
                            *t = p.clone();
                        }
                        state.settings_dirty = true;
                        if id == state.settings.mod_profiles.active {
                            mp::apply(&mut state.settings, &p);
                            state.assets.remount(&state.settings);
                            state.assets.reload_fgd(&state.settings);
                        }
                        state.notify(Severity::Info, done);
                    }
                    Err(e) => state.notify(Severity::Warning, e),
                }
            }
            recheck = true;
        }
        if recheck {
            self.cache = None;
        }
        if !open {
            state.runtime.mod_profiles.health_open = None;
        }
    }
}
