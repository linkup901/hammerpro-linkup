//! CSEET: Settings > Checks and automation : every problem check, background task and tool level of
//! the `hp_app::automation` registry in one searchable table, globally or for the open map.

use hp_app::automation::{
    self as auto, AutomationSettings, Entry, EntryKind, Interval, Layers, Scope, SeverityChoice, Timing,
};
use hp_app::extend::{SettingsPage, page_order};
use hp_app::i18n::{TrTable, tr};
use hp_app::{AppState, t, tf};

use crate::common::heading;

pub(super) fn pages() -> Vec<Box<dyn SettingsPage>> {
    vec![Box::new(AutomationPage::default())]
}

#[derive(Default)]
struct AutomationPage {
    search: String,
    this_map: bool,
}

type Edit = (String, &'static str, String);

fn matches(needle: &str, id: &str, label: &str) -> bool {
    needle.is_empty() || crate::fuzzy::fold(label).contains(needle) || id.contains(needle)
}

fn interval_text(i: Interval) -> String {
    match i.minutes() {
        None => t!("shell.automation.off").to_owned(),
        Some(m) => tf!("shell.automation.minutes", m),
    }
}

impl AutomationPage {
    fn scope(&self) -> Scope {
        if self.this_map { Scope::Map } else { Scope::Global }
    }

    fn layer<'a>(&self, state: &'a AppState) -> &'a AutomationSettings {
        if self.this_map { &state.runtime.health.automation.map } else { &state.settings.automation }
    }

    fn checks_ui(&self, ui: &mut egui::Ui, l: Layers<'_>, layer: &AutomationSettings, needle: &str, edits: &mut Vec<Edit>) {
        let list: Vec<Entry> = auto::entries()
            .into_iter()
            .filter(|e| e.kind == EntryKind::Check && matches(needle, e.id, tr(&e.label_key())))
            .collect();
        if list.is_empty() {
            return;
        }
        heading(ui, t!("shell.automation.checks"));
        egui::Grid::new("hp_automation_checks").striped(true).num_columns(6).show(ui, |ui| {
            ui.strong(t!("shell.automation.col_name"));
            ui.strong(t!("shell.automation.col_on"));
            ui.strong(t!("shell.automation.col_severity"));
            ui.strong(t!("shell.automation.col_when"));
            ui.strong(t!("shell.automation.col_every"));
            ui.label("");
            ui.end_row();
            for e in list {
                let c = l.check(e.id);
                ui.label(tr(&e.label_key())).on_hover_text(e.id);
                let mut on = c.enabled;
                match e.safety {
                    Some(reason) => {
                        ui.add_enabled(false, egui::Checkbox::without_text(&mut on)).on_disabled_hover_text(tr(reason));
                    }
                    None => {
                        if ui.checkbox(&mut on, "").changed() {
                            edits.push((e.id.to_owned(), "enabled", if on { "on" } else { "off" }.to_owned()));
                        }
                    }
                }
                ui.add_enabled_ui(c.enabled, |ui| {
                    egui::ComboBox::from_id_salt(("hp_automation_sev", e.id))
                        .selected_text(tr(c.severity.label_key()))
                        .width(90.0)
                        .show_ui(ui, |ui| {
                            for s in SeverityChoice::ALL {
                                if ui.selectable_label(s == c.severity, tr(s.label_key())).clicked() && s != c.severity {
                                    edits.push((e.id.to_owned(), "severity", s.id().to_owned()));
                                }
                            }
                        });
                });
                ui.add_enabled_ui(c.enabled, |ui| {
                    egui::ComboBox::from_id_salt(("hp_automation_when", e.id))
                        .selected_text(tr(c.timing.label_key()))
                        .width(130.0)
                        .show_ui(ui, |ui| {
                            for tm in Timing::ALL {
                                let allowed = !(e.safety.is_some() && tm == Timing::Manual);
                                let label = if tm == e.timing {
                                    format!("{} {}", tr(tm.label_key()), t!("shell.automation.recommended"))
                                } else {
                                    tr(tm.label_key()).to_owned()
                                };
                                let r = ui.add_enabled(allowed, egui::Button::selectable(tm == c.timing, label));
                                if r.clicked() && tm != c.timing {
                                    edits.push((e.id.to_owned(), "timing", tm.id().to_owned()));
                                }
                            }
                        });
                });
                if c.enabled && c.timing == Timing::Timer {
                    egui::ComboBox::from_id_salt(("hp_automation_every", e.id))
                        .selected_text(interval_text(c.every))
                        .width(70.0)
                        .show_ui(ui, |ui| {
                            for i in Interval::ALL.into_iter().filter(|i| *i != Interval::Off) {
                                if ui.selectable_label(i == c.every, interval_text(i)).clicked() && i != c.every {
                                    edits.push((e.id.to_owned(), "every", i.id().to_owned()));
                                }
                            }
                        });
                } else {
                    ui.label("");
                }
                ui.horizontal(|ui| {
                    if let Some(reason) = e.safety {
                        ui.weak(tr(reason));
                    }
                    if layer.checks.contains_key(e.id) {
                        ui.small(t!("shell.automation.changed_here"));
                    }
                });
                ui.end_row();
            }
        });
    }

    fn tasks_ui(&self, ui: &mut egui::Ui, l: Layers<'_>, layer: &AutomationSettings, needle: &str, edits: &mut Vec<Edit>) {
        let list: Vec<Entry> = auto::entries()
            .into_iter()
            .filter(|e| e.kind == EntryKind::Task && matches(needle, e.id, tr(&e.label_key())))
            .collect();
        if list.is_empty() {
            return;
        }
        heading(ui, t!("shell.automation.tasks"));
        egui::Grid::new("hp_automation_tasks").striped(true).num_columns(3).show(ui, |ui| {
            ui.strong(t!("shell.automation.col_task"));
            ui.strong(t!("shell.automation.col_interval"));
            ui.label("");
            ui.end_row();
            for e in list {
                let cur = l.task(e.id);
                ui.label(tr(&e.label_key())).on_hover_text(e.id);
                egui::ComboBox::from_id_salt(("hp_automation_task", e.id))
                    .selected_text(interval_text(cur))
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for i in Interval::ALL {
                            let label = if i == e.interval {
                                format!("{} {}", interval_text(i), t!("shell.automation.recommended"))
                            } else {
                                interval_text(i)
                            };
                            if ui.selectable_label(i == cur, label).clicked() && i != cur {
                                edits.push((e.id.to_owned(), "interval", i.id().to_owned()));
                            }
                        }
                    });
                ui.horizontal(|ui| {
                    if e.placeholder {
                        ui.weak(t!("shell.automation.placeholder"));
                    }
                    if layer.tasks.contains_key(e.id) {
                        ui.small(t!("shell.automation.changed_here"));
                    }
                });
                ui.end_row();
            }
        });
    }

    fn toggles_ui(&self, ui: &mut egui::Ui, l: Layers<'_>, needle: &str, edits: &mut Vec<Edit>) {
        let list: Vec<_> = auto::TOGGLES.iter().filter(|t| matches(needle, t.id, tr(&t.label_key()))).collect();
        if list.is_empty() {
            return;
        }
        heading(ui, t!("shell.automation.toggles"));
        for toggle in list {
            let mut on = l.toggle(toggle.id);
            let mut text = tr(&toggle.label_key()).to_owned();
            if on == toggle.recommended {
                text = format!("{text} {}", t!("shell.automation.recommended"));
            }
            if ui.checkbox(&mut on, text).on_hover_text(tr(&toggle.tip_key())).changed() {
                edits.push((toggle.id.to_owned(), "enabled", if on { "on" } else { "off" }.to_owned()));
            }
        }
    }

    fn levels_ui(&self, ui: &mut egui::Ui, l: Layers<'_>, needle: &str, edits: &mut Vec<Edit>) {
        let list: Vec<_> = auto::LEVEL_TOOLS.iter().filter(|t| matches(needle, t.id, tr(&t.label_key()))).collect();
        if list.is_empty() {
            return;
        }
        heading(ui, t!("shell.automation.levels"));
        egui::Grid::new("hp_automation_levels").striped(true).num_columns(2).show(ui, |ui| {
            ui.strong(t!("shell.automation.col_tool"));
            ui.strong(t!("shell.automation.col_level"));
            ui.end_row();
            for tool in list {
                let cur = l.level(tool.id);
                ui.label(tr(&tool.label_key()));
                let text = |lv: &str| {
                    let name = tr(&tool.level_key(lv));
                    if lv == tool.recommended { format!("{name} {}", t!("shell.automation.recommended")) } else { name.to_owned() }
                };
                egui::ComboBox::from_id_salt(("hp_automation_level", tool.id)).selected_text(text(cur)).show_ui(
                    ui,
                    |ui| {
                        for lv in tool.levels {
                            if ui.selectable_label(*lv == cur, text(lv)).clicked() && *lv != cur {
                                edits.push((tool.id.to_owned(), "level", (*lv).to_owned()));
                            }
                        }
                    },
                );
                ui.end_row();
            }
        });
    }
}

impl SettingsPage for AutomationPage {
    fn id(&self) -> &'static str {
        "automation"
    }

    fn label(&self) -> String {
        t!("shell.automation.page").to_owned()
    }

    fn icon(&self) -> &'static str {
        "\u{23f1}"
    }

    fn order(&self) -> i32 {
        page_order::COMPILE + 11
    }

    fn ui(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        let mut edits: Vec<Edit> = Vec::new();
        let mut quiet_to: Option<bool> = None;
        let mut reset = false;
        ui.horizontal(|ui| {
            ui.label(t!("shell.automation.scope"));
            ui.radio_value(&mut self.this_map, false, t!("shell.automation.scope_global"));
            ui.radio_value(&mut self.this_map, true, t!("shell.automation.scope_map"))
                .on_hover_text(t!("shell.automation.scope_map_tip"));
        });
        {
            let l = auto::layers(state);
            let mut quiet = l.quiet();
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut quiet, egui::RichText::new(t!("shell.automation.quiet")).strong())
                    .on_hover_text(t!("shell.automation.quiet_tip"))
                    .changed()
                {
                    quiet_to = Some(quiet);
                }
                reset = ui.button(t!("shell.automation.reset")).on_hover_text(t!("shell.automation.reset_tip")).clicked();
            });
            if quiet {
                ui.weak(t!("shell.automation.quiet_on"));
            }
            ui.horizontal(|ui| {
                ui.label(t!("shell.automation.search"));
                ui.add(egui::TextEdit::singleline(&mut self.search).desired_width(220.0));
            });
            let needle = crate::fuzzy::fold(self.search.trim());
            let layer = self.layer(state);
            self.checks_ui(ui, l, layer, &needle, &mut edits);
            self.tasks_ui(ui, l, layer, &needle, &mut edits);
            self.toggles_ui(ui, l, &needle, &mut edits);
            self.levels_ui(ui, l, &needle, &mut edits);
        }
        let scope = self.scope();
        if reset {
            auto::edit(state, scope, auto::reset);
        }
        if let Some(q) = quiet_to {
            auto::edit(state, scope, |l| l.quiet = Some(q));
        }
        for (id, key, value) in edits {
            if let Err(e) = auto::edit(state, scope, |l| auto::set(l, &id, key, &value)) {
                log::warn!("checks and automation: {e}");
            }
        }
    }

    fn reset(&mut self, state: &mut AppState) {
        auto::edit(state, Scope::Global, auto::reset);
    }
}

pub(crate) const TR: TrTable = &[
    ("shell.automation.page", "Checks and automation", "Vérifications et automatisation"),
    ("shell.automation.scope", "Settings for:", "Réglages pour :"),
    ("shell.automation.scope_global", "All maps", "Toutes les maps"),
    ("shell.automation.scope_map", "This map", "Cette map"),
    (
        "shell.automation.scope_map_tip",
        "Choices made for this map are kept beside it (in its sidecar) and win over the ones for all maps",
        "Les choix faits pour cette map sont gardés à côté d'elle (dans son fichier annexe) et l'emportent sur ceux de toutes les maps",
    ),
    ("shell.automation.quiet", "Quiet mode", "Mode silencieux"),
    (
        "shell.automation.quiet_tip",
        "Pauses every background check, timer and automatic prompt; Check for problems still checks everything by hand",
        "Met en pause toutes les vérifications en arrière-plan, minuteries et propositions automatiques ; Vérifier les problèmes vérifie toujours tout à la main",
    ),
    (
        "shell.automation.quiet_on",
        "Quiet mode is on: background checks and prompts are paused.",
        "Le mode silencieux est actif : vérifications en arrière-plan et propositions sont en pause.",
    ),
    ("shell.automation.reset", "Reset to recommended", "Rétablir les réglages recommandés"),
    (
        "shell.automation.reset_tip",
        "Every check on, live, with its own severity; every task and tool level back to its recommended choice",
        "Toutes les vérifications actives, en direct, avec leur propre gravité ; chaque tâche et niveau d'outil revient à son choix recommandé",
    ),
    ("shell.automation.search", "Search:", "Rechercher :"),
    ("shell.automation.checks", "Problem checks", "Vérifications des problèmes"),
    ("shell.automation.col_name", "Check", "Vérification"),
    ("shell.automation.col_on", "On", "Active"),
    ("shell.automation.col_severity", "Severity", "Gravité"),
    ("shell.automation.col_when", "When", "Quand"),
    ("shell.automation.col_every", "Every", "Toutes les"),
    ("shell.automation.tasks", "Background tasks and prompts", "Tâches en arrière-plan et propositions"),
    ("shell.automation.col_task", "Task", "Tâche"),
    ("shell.automation.col_interval", "Interval", "Intervalle"),
    ("shell.automation.off", "Off", "Désactivé"),
    ("shell.automation.minutes", "{0} min", "{0} min"),
    (
        "shell.automation.placeholder",
        "Not in this build yet: the choice is kept for when it is",
        "Pas encore dans cette version : le choix est gardé pour plus tard",
    ),
    ("shell.automation.changed_here", "(changed here)", "(modifié ici)"),
    ("shell.automation.levels", "Default levels of tools", "Niveaux par défaut des outils"),
    ("shell.automation.toggles", "Review", "Revue"),
    ("shell.automation.toggle.stage_for_review", "Stage automatic fixes for review", "Mettre les corrections automatiques en revue"),
    (
        "shell.automation.toggle.stage_for_review_tip",
        "Smart ground, Smart Seamless, auto nodraw, the model fixer and edict optimizer, Repair ids, lighting fixes and (in the Ask AI permission mode) AI map edits become proposals in Map > Review and approvals instead of changing the map at once",
        "Pose intelligente, Smart Seamless, nodraw automatique, le correcteur de modèles et l'optimiseur d'edicts, Réparer les ids, les corrections d'éclairage et (en mode d'autorisation IA Demander) les modifications de l'IA deviennent des propositions dans Map > Revue et approbations au lieu de modifier la map tout de suite",
    ),
    ("shell.automation.col_tool", "Tool", "Outil"),
    ("shell.automation.col_level", "Level", "Niveau"),
    ("shell.automation.recommended", "(recommended)", "(recommandé)"),
    ("shell.automation.timing.live", "Live while editing", "En direct pendant l'édition"),
    ("shell.automation.timing.on_save", "On save", "À l'enregistrement"),
    ("shell.automation.timing.timer", "On a timer", "Avec une minuterie"),
    ("shell.automation.timing.manual", "Manual only", "Seulement à la main"),
    ("shell.automation.severity.default", "As found", "Telle que trouvée"),
    ("shell.automation.severity.error", "Error", "Erreur"),
    ("shell.automation.severity.warning", "Warning", "Avertissement"),
    ("shell.automation.severity.info", "Info", "Information"),
    ("shell.automation.severity.hidden", "Hidden", "Masquée"),
    (
        "shell.automation.safety.ids",
        "Safety check: duplicate ids break the map in Hammer and the compiler. It can be hidden, not turned off.",
        "Vérification de sécurité : des identifiants en double cassent la map dans Hammer et le compilateur. Elle peut être masquée, pas désactivée.",
    ),
    (
        "shell.automation.safety.solids",
        "Safety check: invalid solids are dropped by the compiler or crash it. It can be hidden, not turned off.",
        "Vérification de sécurité : les solides invalides sont ignorés par le compilateur ou le font planter. Elle peut être masquée, pas désactivée.",
    ),
    (
        "shell.automation.safety.limits",
        "Safety check: a map over an engine limit fails to compile. It can be hidden, not turned off.",
        "Vérification de sécurité : une map qui dépasse une limite du moteur ne compile pas. Elle peut être masquée, pas désactivée.",
    ),
    ("shell.automation.item.check_solids", "Solids (invalid, tiny, broken)", "Solides (invalides, minuscules, cassés)"),
    ("shell.automation.item.check_ids", "Duplicate ids", "Identifiants en double"),
    ("shell.automation.item.check_classes", "Entity classes and keys", "Classes et clés des entités"),
    ("shell.automation.item.check_outputs", "Outputs and their targets", "Sorties et leurs cibles"),
    ("shell.automation.item.check_placement", "Entities inside solids or outside the world", "Entités dans les solides ou hors du monde"),
    ("shell.automation.item.check_editor_refs", "Groups and visgroups references", "Références des groupes et visgroups"),
    ("shell.automation.item.check_target_keys", "Target keys", "Clés de cible"),
    ("shell.automation.item.check_side_lists", "Overlay and cubemap face lists", "Listes de faces des overlays et cubemaps"),
    ("shell.automation.item.check_assets", "Missing models, materials and sounds", "Modèles, matériaux et sons manquants"),
    ("shell.automation.item.check_entity_rules", "Entity rules (lights, areaportals, one-of-a-kind)", "Règles des entités (lumières, areaportals, uniques)"),
    ("shell.automation.item.check_breakable_surfs", "Breakable glass surfaces", "Surfaces de verre cassables"),
    ("shell.automation.item.check_sky_cameras", "3D skybox cameras", "Caméras de skybox 3D"),
    ("shell.automation.item.check_redundant", "Redundant brushes and entities", "Brushes et entités redondants"),
    ("shell.automation.item.check_water_rules", "Water", "Eau"),
    ("shell.automation.item.check_fades_and_fog", "Fade distances and fog", "Distances de fondu et brouillard"),
    ("shell.automation.item.check_nodraw_slivers", "Nodraw gaps", "Fentes de nodraw"),
    ("shell.automation.item.check_lightmap_scales", "Lightmap scales", "Échelles de lightmap"),
    ("shell.automation.item.check_texture_seams", "Texture seams", "Raccords de texture"),
    ("shell.automation.item.check_disp_power_seams", "Displacement power seams", "Raccords de puissance des déplacements"),
    ("shell.automation.item.check_buried_terrain", "Terrain inside brushes", "Terrain dans les brushes"),
    ("shell.automation.item.check_changelevels", "Level changes", "Changements de niveau"),
    ("shell.automation.item.check_changelevel_pairs", "Changelevel pairs with the next map", "Paires de changelevel avec la map suivante"),
    ("shell.automation.item.check_auto_nodraw", "Faces that could be nodraw", "Faces qui pourraient être en nodraw"),
    ("shell.automation.item.check_integrity", "Map integrity", "Intégrité de la map"),
    ("shell.automation.item.check_lights", "Light consistency", "Cohérence des lumières"),
    ("shell.automation.item.check_audio", "Sounds and soundscapes", "Sons et soundscapes"),
    ("shell.automation.item.check_footsteps", "Footstep surfaceprops", "Surfaceprops des bruits de pas"),
    ("shell.automation.item.check_models", "Model fixer", "Correcteur de modèles"),
    ("shell.automation.item.check_edict_savings", "Edict optimizer", "Optimiseur d'edicts"),
    ("shell.automation.item.engine_limits", "Engine limits exceeded at compile", "Limites du moteur dépassées à la compilation"),
    ("shell.automation.item.edicts", "Entity (edict) budget", "Budget d'entités (edicts)"),
    ("shell.automation.item.sky_alignment", "3D skybox alignment", "Alignement de la skybox 3D"),
    ("shell.automation.item.leak", "Leaks", "Fuites"),
    ("shell.automation.item.budget_popup", "Budget near-limit popup", "Fenêtre de budget proche de la limite"),
    ("shell.automation.item.smart_ground", "Smart ground", "Sol intelligent"),
    ("shell.automation.item.mod_scan", "Look for new mods at start-up", "Chercher de nouveaux mods au d\u{e9}marrage"),
    ("shell.automation.item.fgd_scan", "Look for new FGDs at start-up", "Chercher de nouveaux FGD au d\u{e9}marrage"),
    ("shell.automation.item.transition_sync", "Transition sync prompt", "Proposition de synchronisation des transitions"),
    ("shell.automation.level.auto_nodraw", "Auto nodraw", "Nodraw automatique"),
    ("shell.automation.level.auto_nodraw.safe", "Safe", "Sûr"),
    ("shell.automation.level.auto_nodraw.smart", "Smart", "Intelligent"),
    ("shell.automation.level.auto_nodraw.aggressive", "Aggressive", "Agressif"),
    ("shell.automation.level.smart_ground", "Smart ground", "Sol intelligent"),
    ("shell.automation.level.smart_ground.flat", "Flat", "À plat"),
    ("shell.automation.level.smart_ground.upright", "Upright", "Droit"),
    ("shell.automation.level.smart_ground.lean", "Lean", "Incliné"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_draws_edits_and_resets() {
        let _g = crate::tests::lang_guard();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        let mut page = AutomationPage::default();
        hp_app::testing::run_ui(&mut state, |ui, state| page.ui(ui, state));
        hp_app::i18n::set_lang(hp_app::i18n::Lang::Fr);
        hp_app::testing::run_ui(&mut state, |ui, state| page.ui(ui, state));
        hp_app::i18n::set_lang(hp_app::i18n::Lang::Ru);
        hp_app::testing::run_ui(&mut state, |ui, state| page.ui(ui, state));
        hp_app::i18n::set_lang(hp_app::i18n::Lang::En);
        page.search = "seam".into();
        page.this_map = true;
        hp_app::testing::run_ui(&mut state, |ui, state| page.ui(ui, state));
        auto::apply_command(&mut state, "check_texture_seams timing timer").unwrap();
        hp_app::testing::run_ui(&mut state, |ui, state| page.ui(ui, state));
        page.reset(&mut state);
        assert_eq!(state.settings.automation, AutomationSettings::default());
        assert!(state.settings_dirty);
    }

    #[test]
    fn every_registry_text_is_translated() {
        let _g = crate::tests::lang_guard();
        crate::register_translations();
        for key in auto::text_keys() {
            assert!(TR.iter().any(|(k, _, _)| *k == key), "missing English/French text {key}");
            assert!(hp_app::i18n::has_translation(&key, hp_app::i18n::Lang::Ru), "missing Russian text {key}");
        }
        for (key, _, _) in TR {
            assert!(hp_app::i18n::has_translation(key, hp_app::i18n::Lang::Ru), "missing Russian text {key}");
        }
    }
}
