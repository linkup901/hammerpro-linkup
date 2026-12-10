//! CSEET: Settings > Privacy and network, the AI approval dialog and the
//! Recent AI actions window.

use egui::RichText;
use hp_app::extend::{SettingsPage, page_order};
use hp_app::i18n::TrTable;
use hp_app::runtime::AiAnswer;
use hp_app::settings::{AiChoice, AiLevel, AiMode, PrivacySettings};
use hp_app::{AppState, t, tf};

use crate::common::heading;

pub(super) fn pages() -> Vec<Box<dyn SettingsPage>> {
    vec![Box::new(PrivacyPage { new_root: String::new() })]
}

struct PrivacyPage {
    new_root: String,
}

pub fn level_label(level: AiLevel) -> &'static str {
    match level {
        AiLevel::ReadOnly => t!("shell.privacy.level.read_only"),
        AiLevel::EditMap => t!("shell.privacy.level.edit_map"),
        AiLevel::Compile => t!("shell.privacy.level.compile"),
        AiLevel::WriteFiles => t!("shell.privacy.level.write_files"),
        AiLevel::RunPrograms => t!("shell.privacy.level.run_programs"),
    }
}

pub fn mode_label(mode: AiMode) -> &'static str {
    match mode {
        AiMode::Ask => t!("shell.privacy.mode.ask"),
        AiMode::Levels => t!("shell.privacy.mode.levels"),
        AiMode::Auto => t!("shell.privacy.mode.auto"),
    }
}

fn choice_label(c: AiChoice) -> &'static str {
    match c {
        AiChoice::Allow => t!("shell.privacy.choice.allow"),
        AiChoice::Ask => t!("shell.privacy.choice.ask"),
        AiChoice::Deny => t!("shell.privacy.choice.deny"),
    }
}

/// The offline switch, shared by this page and the first-run wizard.
pub fn offline_checkbox(ui: &mut egui::Ui, state: &mut AppState) {
    if ui
        .checkbox(&mut state.settings.privacy.offline_only, RichText::new(t!("shell.privacy.offline")).strong())
        .on_hover_text(t!("shell.privacy.offline_tip"))
        .changed()
    {
        state.settings_dirty = true;
    }
}

impl SettingsPage for PrivacyPage {
    fn id(&self) -> &'static str {
        "privacy"
    }

    fn label(&self) -> String {
        t!("shell.privacy.title").to_owned()
    }

    fn icon(&self) -> &'static str {
        "\u{1F512}"
    }

    fn order(&self) -> i32 {
        page_order::GENERAL + 55
    }

    fn ui(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        heading(ui, t!("shell.privacy.network"));
        offline_checkbox(ui, state);
        ui.label(RichText::new(t!("shell.privacy.offline_detail")).small().weak());
        ui.add_space(4.0);
        let offline = state.settings.privacy.offline_only;
        ui.add_enabled_ui(!offline, |ui| {
            if ui
                .checkbox(&mut state.settings.privacy.allow_lan_collab, t!("shell.privacy.lan"))
                .on_hover_text(t!("shell.privacy.lan_tip"))
                .changed()
            {
                state.settings_dirty = true;
            }
        });
        if hp_net::blocked_count() > 0 {
            ui.label(RichText::new(tf!("shell.privacy.blocked", hp_net::blocked_count())).small().weak());
        }
        heading(ui, t!("shell.privacy.ai"));
        ui.add_enabled_ui(!offline, |ui| self.ai_section(ui, state));
    }

    fn reset(&mut self, state: &mut AppState) {
        state.settings.privacy = PrivacySettings::default();
        state.runtime.mcp.session_mode = None;
        state.runtime.mcp.session_allowed.clear();
    }
}
impl PrivacyPage {
    fn ai_section(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        ui.label(t!("shell.privacy.mode_intro"));
        ui.horizontal(|ui| {
            ui.label(t!("shell.privacy.mode_saved"));
            for mode in AiMode::ALL {
                if ui.selectable_label(state.settings.privacy.ai_mode == mode, mode_label(mode)).clicked() {
                    state.settings.privacy.ai_mode = mode;
                    state.settings_dirty = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(t!("shell.privacy.mode_session"));
            let current = state.runtime.mcp.session_mode;
            if ui.selectable_label(current.is_none(), t!("shell.privacy.mode_same")).clicked() {
                state.runtime.mcp.session_mode = None;
            }
            for mode in AiMode::ALL {
                if ui.selectable_label(current == Some(mode), mode_label(mode)).clicked() {
                    state.runtime.mcp.session_mode = Some(mode);
                }
            }
        });
        if state.runtime.mcp.mode(&state.settings.privacy) == AiMode::Auto {
            ui.colored_label(hp_app::theme::warning(), t!("shell.privacy.auto_warning"));
        }
        ui.add_space(6.0);
        ui.label(RichText::new(t!("shell.privacy.levels")).strong());
        egui::Grid::new("hp_privacy_levels").num_columns(2).spacing([16.0, 3.0]).show(ui, |ui| {
            for level in AiLevel::ALL {
                ui.label(level_label(level));
                ui.horizontal(|ui| {
                    for c in [AiChoice::Allow, AiChoice::Ask, AiChoice::Deny] {
                        let slot = state.settings.privacy.ai_levels.get_mut(level);
                        if ui.selectable_label(*slot == c, choice_label(c)).clicked() {
                            *slot = c;
                            state.settings_dirty = true;
                        }
                    }
                });
                ui.end_row();
            }
        });
        if !state.runtime.mcp.session_allowed.is_empty() {
            ui.horizontal(|ui| {
                let names: Vec<&str> = state.runtime.mcp.session_allowed.iter().map(|l| level_label(*l)).collect();
                ui.label(RichText::new(tf!("shell.privacy.session_allowed", names.join(", "))).small());
                if ui.small_button(t!("shell.privacy.forget")).clicked() {
                    state.runtime.mcp.session_allowed.clear();
                }
            });
        }
        ui.add_space(6.0);
        ui.label(RichText::new(t!("shell.privacy.roots")).strong());
        ui.label(RichText::new(t!("shell.privacy.roots_intro")).small().weak());
        let mut remove = None;
        for (i, root) in state.settings.privacy.ai_extra_roots.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.monospace(root.display().to_string());
                if ui.small_button("x").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            state.settings.privacy.ai_extra_roots.remove(i);
            state.settings_dirty = true;
        }
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.new_root);
            let path = std::path::PathBuf::from(self.new_root.trim());
            if ui.add_enabled(path.is_absolute(), egui::Button::new(t!("shell.privacy.add_root"))).clicked() {
                state.settings.privacy.ai_extra_roots.push(path);
                self.new_root.clear();
                state.settings_dirty = true;
            }
        });
        ui.add_space(6.0);
        if ui.button(t!("shell.privacy.recent")).clicked() {
            state.runtime.mcp.show_actions = true;
        }
    }
}
/// The approval dialog for AI calls waiting on the user, and the Recent AI
/// actions window. Called once per frame.
pub fn ai_dialogs(ctx: &egui::Context, state: &mut AppState) {
    if let Some(call) = state.runtime.mcp.pending.first().cloned() {
        let mut answer = None;
        egui::Window::new(t!("shell.privacy.ask_title"))
            .id(egui::Id::unique("hp_ai_approval"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(tf!("shell.privacy.ask_body", call.tool, level_label(call.level)));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    ui.monospace(&call.arguments);
                });
                let more = state.runtime.mcp.pending.len() - 1;
                if more > 0 {
                    ui.label(RichText::new(tf!("shell.privacy.ask_more", more)).small().weak());
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(t!("shell.privacy.ask_allow")).clicked() {
                        answer = Some(AiAnswer::Allow);
                    }
                    if ui.button(tf!("shell.privacy.ask_allow_level", level_label(call.level))).clicked() {
                        answer = Some(AiAnswer::AllowLevelForSession);
                    }
                    if ui.button(t!("shell.privacy.ask_deny")).clicked() {
                        answer = Some(AiAnswer::Deny);
                    }
                });
            });
        if let Some(a) = answer {
            state.runtime.mcp.answers.push((call.id, a));
            state.runtime.mcp.pending.retain(|p| p.id != call.id);
        }
    }
    if !state.runtime.mcp.show_actions {
        return;
    }
    let mut open = true;
    egui::Window::new(t!("shell.privacy.recent"))
        .id(egui::Id::unique("hp_ai_actions"))
        .open(&mut open)
        .default_size([620.0, 360.0])
        .show(ctx, |ui| {
            let path = state.runtime.mcp.actions_log.clone().unwrap_or_else(default_log_path);
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf!("shell.privacy.log_file", path.display())).small());
                if ui.small_button(t!("shell.privacy.open_folder")).clicked()
                    && let Some(dir) = path.parent()
                {
                    let _ = std::fs::create_dir_all(dir);
                    ui.ctx().open_url(egui::OpenUrl::new_tab(format!("file:///{}", dir.display())));
                }
            });
            ui.separator();
            if state.runtime.mcp.recent.is_empty() {
                ui.weak(t!("shell.privacy.no_actions"));
                return;
            }
            egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                egui::Grid::new("hp_ai_actions_grid").num_columns(4).striped(true).show(ui, |ui| {
                    for e in &state.runtime.mcp.recent {
                        let secs = e.time % 86_400;
                        ui.monospace(format!("{:02}:{:02}:{:02} UTC", secs / 3600, secs / 60 % 60, secs % 60));
                        ui.monospace(&e.tool);
                        ui.label(&e.outcome).on_hover_text(level_label(e.level));
                        ui.label(RichText::new(&e.detail).small());
                        ui.end_row();
                    }
                });
            });
        });
    state.runtime.mcp.show_actions = open;
}

fn default_log_path() -> std::path::PathBuf {
    hp_app::settings::Settings::config_dir().join("logs").join("ai-actions.log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_clean_and_the_dialog_answers() {
        assert!(hp_app::i18n::lint_table(TR).is_empty(), "{:?}", hp_app::i18n::lint_table(TR));
        let mut state = hp_app::testing::test_state();
        state.runtime.mcp.pending.push(hp_app::runtime::PendingAiCall {
            id: 7,
            tool: "export_obj".into(),
            level: AiLevel::WriteFiles,
            arguments: "{}".into(),
        });
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| ai_dialogs(ui.ctx(), &mut state));
        assert_eq!(state.runtime.mcp.pending.len(), 1, "waits for a click");
        assert!(state.runtime.mcp.answers.is_empty());
    }
}
pub(crate) const TR: TrTable = &[
    ("shell.privacy.title", "Privacy and network", "Confidentialité et réseau"),
    ("shell.privacy.network", "Network", "Réseau"),
    ("shell.privacy.offline", "Offline only", "Hors ligne uniquement"),
    (
        "shell.privacy.offline_tip",
        "Turns off every network feature of Hammer Pro at once",
        "Désactive d'un coup toutes les fonctions réseau de Hammer Pro",
    ),
    (
        "shell.privacy.offline_detail",
        "When on: no MCP server or AI tools, no Team Mapping, no update checks, no Workshop publishing and no Discord presence. AI menus are hidden and an Offline badge shows in the status bar.",
        "Activé : ni serveur MCP ni outils d'IA, ni Team Mapping, ni recherche de mises à jour, ni publication Workshop, ni présence Discord. Les menus d'IA sont masqués et un badge Hors ligne s'affiche dans la barre d'état.",
    ),
    (
        "shell.privacy.lan",
        "Allow Team Mapping Direct mode from other computers",
        "Autoriser le mode Direct de Team Mapping depuis d'autres ordinateurs",
    ),
    (
        "shell.privacy.lan_tip",
        "Off: a Direct mode host listens on 127.0.0.1 only. On: it listens on every network interface (0.0.0.0); the session password still protects it.",
        "Désactivé : un hôte en mode Direct n'écoute que sur 127.0.0.1. Activé : il écoute sur toutes les interfaces réseau (0.0.0.0) ; le mot de passe de session le protège toujours.",
    ),
    (
        "shell.privacy.blocked",
        "Network attempts refused this session: {0}",
        "Tentatives réseau refusées pendant cette session : {0}",
    ),
    ("shell.privacy.ai", "AI permissions", "Permissions de l'IA"),
    (
        "shell.privacy.mode_intro",
        "Choose how calls from AI apps (MCP) are approved. Every call is logged, and file writes stay inside the allowed folders in every mode.",
        "Choisissez comment les appels des applications d'IA (MCP) sont approuvés. Chaque appel est journalisé et les écritures de fichiers restent dans les dossiers autorisés, quel que soit le mode.",
    ),
    ("shell.privacy.mode_saved", "Mode (saved):", "Mode (enregistré) :"),
    ("shell.privacy.mode_session", "This session only:", "Cette session uniquement :"),
    ("shell.privacy.mode_same", "Same as saved", "Comme enregistré"),
    ("shell.privacy.mode.ask", "Ask", "Demander"),
    ("shell.privacy.mode.levels", "Per-tool levels", "Niveaux par outil"),
    ("shell.privacy.mode.auto", "Auto", "Auto"),
    (
        "shell.privacy.auto_warning",
        "Auto is on: AI apps may run every tool without asking. Calls are still logged and confined to the allowed folders.",
        "Auto est actif : les applications d'IA peuvent lancer tous les outils sans demander. Les appels restent journalisés et limités aux dossiers autorisés.",
    ),
    ("shell.privacy.levels", "Per-tool levels", "Niveaux par outil"),
    ("shell.privacy.level.read_only", "Read only", "Lecture seule"),
    ("shell.privacy.level.edit_map", "Edit the map", "Modifier la map"),
    ("shell.privacy.level.compile", "Compile", "Compiler"),
    ("shell.privacy.level.write_files", "Write files", "Écrire des fichiers"),
    ("shell.privacy.level.run_programs", "Run programs and network", "Lancer des programmes et le réseau"),
    ("shell.privacy.choice.allow", "Allow", "Autoriser"),
    ("shell.privacy.choice.ask", "Ask", "Demander"),
    ("shell.privacy.choice.deny", "Deny", "Refuser"),
    ("shell.privacy.session_allowed", "Allowed for this session: {0}", "Autorisé pour cette session : {0}"),
    ("shell.privacy.forget", "Forget", "Oublier"),
    ("shell.privacy.roots", "Folders AI tools may write to", "Dossiers où les outils d'IA peuvent écrire"),
    (
        "shell.privacy.roots_intro",
        "Always allowed: the folder of the open map, the game folders and the Hammer Pro data folders. Add more below (full paths).",
        "Toujours autorisés : le dossier de la map ouverte, les dossiers du jeu et les dossiers de données de Hammer Pro. Ajoutez-en d'autres ci-dessous (chemins complets).",
    ),
    ("shell.privacy.add_root", "Add folder", "Ajouter le dossier"),
    ("shell.privacy.recent", "Recent AI actions", "Actions récentes de l'IA"),
    ("shell.privacy.ask_title", "Allow this AI action?", "Autoriser cette action de l'IA ?"),
    ("shell.privacy.ask_body", "An AI app wants to run {0} ({1}).", "Une application d'IA veut lancer {0} ({1})."),
    ("shell.privacy.ask_more", "{0} more waiting", "{0} autre(s) en attente"),
    ("shell.privacy.ask_allow", "Allow once", "Autoriser une fois"),
    ("shell.privacy.ask_allow_level", "Allow {0} for this session", "Autoriser {0} pour cette session"),
    ("shell.privacy.ask_deny", "Deny", "Refuser"),
    ("shell.privacy.log_file", "Log file: {0}", "Fichier journal : {0}"),
    ("shell.privacy.open_folder", "Open folder", "Ouvrir le dossier"),
    ("shell.privacy.no_actions", "No AI actions yet in this session", "Aucune action de l'IA pour l'instant"),
    (
        "shell.privacy.mcp_offline",
        "The MCP server stays off: Offline only mode is on (Settings > Privacy and network)",
        "Le serveur MCP reste inactif : le mode Hors ligne uniquement est actif (Paramètres > Confidentialité et réseau)",
    ),
    ("shell.privacy.badge_offline", "Offline", "Hors ligne"),
    (
        "shell.privacy.badge_offline_tip",
        "Offline only: every network feature is off. Change it in Settings > Privacy and network.",
        "Hors ligne uniquement : toutes les fonctions réseau sont désactivées. Modifiez-le dans Paramètres > Confidentialité et réseau.",
    ),
    ("shell.privacy.badge_auto", "AI Auto", "IA Auto"),
    (
        "shell.privacy.badge_auto_tip",
        "AI permission mode Auto: AI apps run every tool without asking. Click to see the recent AI actions.",
        "Mode de permission IA Auto : les applications d'IA lancent tous les outils sans demander. Cliquez pour voir les actions récentes de l'IA.",
    ),
    (
        "shell.privacy.wizard",
        "Prefer no network at all? You can change this later in Settings > Privacy and network.",
        "Vous ne voulez aucun accès réseau ? Vous pourrez changer cela dans Paramètres > Confidentialité et réseau.",
    ),
];
