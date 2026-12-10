use std::path::PathBuf;

use hp_app::extend::{SettingsPage, page_order};
use hp_app::i18n::TrTable;
use hp_app::settings::{PlacementSettings, Settings};
use hp_app::{AppState, t};

use crate::common::heading;
use crate::jobs::{Job, Poll};

pub(super) fn pages() -> Vec<Box<dyn SettingsPage>> {
    vec![Box::new(PlacementPage::default())]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Library,
    PrefabDir,
    SprinkleDir,
}

#[derive(Default)]
struct PlacementPage {
    picking: Option<(Pick, Job<Option<PathBuf>>)>,
}

fn pick_folder(ctx: &egui::Context, title: String, start: Option<PathBuf>) -> Job<Option<PathBuf>> {
    let run = move || {
        let mut d = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            d = d.set_directory(dir);
        }
        d.pick_folder()
    };
    if cfg!(target_os = "macos") { Job::ready(run()) } else { Job::spawn(ctx, "prefab-folder", run) }
}

fn folder_list(ui: &mut egui::Ui, id: &str, dirs: &mut Vec<PathBuf>) -> bool {
    let mut remove = None;
    egui::Grid::new(id).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        for (i, d) in dirs.iter().enumerate() {
            ui.label(d.display().to_string());
            if ui.small_button("✖").on_hover_text(t!("shell.placement.remove")).clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if dirs.is_empty() {
        ui.weak(t!("shell.placement.none"));
    }
    match remove {
        Some(i) if i < dirs.len() => {
            dirs.remove(i);
            true
        }
        _ => false,
    }
}

impl PlacementPage {
    fn poll_pick(&mut self, state: &mut AppState) {
        let Some((pick, job)) = &self.picking else { return };
        let path = match job.poll() {
            Poll::Pending => return,
            Poll::Ready(p) => p,
            Poll::Failed => None,
        };
        let pick = *pick;
        self.picking = None;
        let Some(path) = path else { return };
        let s = &mut state.settings.placement;
        match pick {
            Pick::Library => s.prefab_library = Some(path),
            Pick::PrefabDir if !s.prefab_dirs.contains(&path) => s.prefab_dirs.push(path),
            Pick::SprinkleDir if !s.sprinkle.extra_dirs.contains(&path) => s.sprinkle.extra_dirs.push(path),
            _ => return,
        }
        state.settings_dirty = true;
        state.runtime.placement.library_serial = state.runtime.placement.library_serial.wrapping_add(1);
        state.runtime.placement.sprinkle_refresh = true;
    }

    fn browse(&mut self, ui: &egui::Ui, pick: Pick, start: Option<PathBuf>) {
        if self.picking.is_none() {
            self.picking = Some((pick, pick_folder(ui.ctx(), t!("shell.placement.pick_title").to_owned(), start)));
        }
    }
}

impl SettingsPage for PlacementPage {
    fn id(&self) -> &'static str {
        "placement"
    }

    fn label(&self) -> String {
        t!("shell.placement.page").to_owned()
    }

    fn icon(&self) -> &'static str {
        "⊞"
    }

    fn order(&self) -> i32 {
        page_order::EDITING + 60
    }

    fn ui(&mut self, ui: &mut egui::Ui, state: &mut AppState) {
        self.poll_pick(state);
        let mut changed = false;
        let mut rescan = false;
        heading(ui, t!("shell.placement.prefabs"));
        let library = state.settings.placement.library_dir();
        ui.horizontal(|ui| {
            ui.label(t!("shell.placement.library"));
            ui.label(egui::RichText::new(library.display().to_string()).monospace())
                .on_hover_text(t!("shell.placement.library_tip"));
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(self.picking.is_none(), egui::Button::new(t!("shell.placement.browse"))).clicked() {
                self.browse(ui, Pick::Library, Some(library.clone()));
            }
            if state.settings.placement.prefab_library.is_some() && ui.button(t!("shell.placement.default")).clicked() {
                state.settings.placement.prefab_library = None;
                changed = true;
                rescan = true;
            }
        });
        ui.add_space(4.0);
        ui.label(t!("shell.placement.extra_dirs"));
        if folder_list(ui, "hp_shell_placement_dirs", &mut state.settings.placement.prefab_dirs) {
            changed = true;
            rescan = true;
        }
        if ui.add_enabled(self.picking.is_none(), egui::Button::new(t!("shell.placement.add"))).clicked() {
            self.browse(ui, Pick::PrefabDir, None);
        }
        let s = &mut state.settings.placement;
        if ui
            .checkbox(&mut s.game_prefabs, t!("shell.placement.game_prefabs"))
            .on_hover_text(t!("shell.placement.game_prefabs_tip"))
            .changed()
        {
            changed = true;
            rescan = true;
        }
        changed |= ui
            .checkbox(&mut s.group_prefabs, t!("shell.placement.group"))
            .on_hover_text(t!("shell.placement.group_tip"))
            .changed();
        changed |= ui.checkbox(&mut s.show_prefabs, t!("shell.placement.show_tab")).changed();

        heading(ui, t!("shell.placement.real"));
        changed |= ui
            .checkbox(&mut s.auto_settle_on_create, t!("shell.placement.auto_settle"))
            .on_hover_text(t!("shell.placement.auto_settle_tip"))
            .changed();
        changed |= ui
            .checkbox(&mut s.show_real_dimensions, t!("shell.placement.real_dims"))
            .on_hover_text(t!("shell.placement.real_dims_tip"))
            .changed();
        changed |= ui
            .checkbox(&mut s.problem_checks, t!("shell.placement.problem_checks"))
            .on_hover_text(t!("shell.placement.problem_checks_tip"))
            .changed();
        ui.add_enabled_ui(s.problem_checks, |ui| {
            ui.indent("hp_overlap_check", |ui| {
                changed |= ui
                    .checkbox(&mut s.overlap_check, t!("shell.placement.overlap_check"))
                    .on_hover_text(t!("shell.placement.overlap_check_tip"))
                    .changed();
                ui.horizontal(|ui| {
                    ui.label(t!("shell.placement.ground_tolerance"));
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut s.ground_tolerance)
                                .range(hp_app::settings::PlacementSettings::GROUND_TOLERANCE_RANGE)
                                .speed(0.1)
                                .max_decimals(2),
                        )
                        .on_hover_text(t!("shell.placement.ground_tolerance_tip"))
                        .changed();
                });
                ui.horizontal(|ui| {
                    use hp_editor::smart_ground::SmartMode;
                    ui.label(t!("shell.placement.drop_mode"));
                    let mut mode = s.drop_mode();
                    let name = |m: SmartMode| match m {
                        SmartMode::Flat => t!("shell.placement.drop_mode_flat"),
                        SmartMode::Upright => t!("shell.placement.drop_mode_upright"),
                        SmartMode::Lean => t!("shell.placement.drop_mode_lean"),
                    };
                    egui::ComboBox::from_id_salt("hp_drop_mode").selected_text(name(mode)).show_ui(ui, |ui| {
                        for m in SmartMode::ALL {
                            ui.selectable_value(&mut mode, m, name(m));
                        }
                    });
                    if mode != s.drop_mode() {
                        s.set_drop_mode(mode);
                        changed = true;
                    }
                })
                .response
                .on_hover_text(t!("shell.placement.drop_mode_tip"));
                changed |= ui
                    .checkbox(&mut s.smart_ground_visgroup, t!("shell.placement.smart_visgroup"))
                    .on_hover_text(t!("shell.placement.smart_visgroup_tip"))
                    .changed();
                ui.horizontal(|ui| {
                    ui.label(t!("shell.placement.smart_interval"));
                    let label = |m: u32| {
                        if m == 0 {
                            t!("shell.placement.smart_interval_off").to_owned()
                        } else {
                            hp_app::tf!("shell.placement.smart_interval_min", m)
                        }
                    };
                    let mut v = s.smart_ground_interval;
                    egui::ComboBox::from_id_salt("hp_smart_interval").selected_text(label(v)).show_ui(ui, |ui| {
                        for m in hp_app::settings::PlacementSettings::SMART_INTERVALS {
                            ui.selectable_value(&mut v, m, label(m));
                        }
                    });
                    if v != s.smart_ground_interval {
                        s.smart_ground_interval = v;
                        changed = true;
                    }
                })
                .response
                .on_hover_text(t!("shell.placement.smart_interval_tip"));
                ui.horizontal(|ui| {
                    ui.label(t!("shell.placement.smart_tall_ratio"));
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut s.smart_tall_ratio)
                                .range(hp_app::settings::PlacementSettings::TALL_RATIO_RANGE)
                                .speed(0.05)
                                .max_decimals(2),
                        )
                        .on_hover_text(t!("shell.placement.smart_tall_ratio_tip"))
                        .changed();
                });
            });
        });

        heading(ui, t!("shell.placement.sprinkle"));
        ui.label(t!("shell.placement.sprinkle_dirs"));
        ui.weak(Settings::config_dir().join("sprinkle").display().to_string());
        if folder_list(ui, "hp_shell_placement_sprinkle", &mut state.settings.placement.sprinkle.extra_dirs) {
            changed = true;
            state.runtime.placement.sprinkle_refresh = true;
        }
        if ui.add_enabled(self.picking.is_none(), egui::Button::new(t!("shell.placement.add"))).clicked() {
            self.browse(ui, Pick::SprinkleDir, None);
        }
        if changed {
            state.settings_dirty = true;
        }
        if rescan {
            state.runtime.placement.library_serial = state.runtime.placement.library_serial.wrapping_add(1);
        }
    }

    fn reset(&mut self, state: &mut AppState) {
        let sprinkle = state.settings.placement.sprinkle.clone();
        state.settings.placement = PlacementSettings { sprinkle, ..PlacementSettings::default() };
        state.settings.placement.sprinkle.extra_dirs.clear();
        state.settings_dirty = true;
        state.runtime.placement.library_serial = state.runtime.placement.library_serial.wrapping_add(1);
        state.runtime.placement.sprinkle_refresh = true;
    }
}

pub(crate) const TR: TrTable = &[
    ("shell.placement.page", "Prefabs", "Prefabs"),
    ("shell.placement.real", "Placement on real shapes", "Placement sur les formes réelles"),
    (
        "shell.placement.auto_settle",
        "Drop new props onto the surface below",
        "Poser les nouveaux props sur la surface en dessous",
    ),
    (
        "shell.placement.auto_settle_tip",
        "A prop created with the entity tool, dropped from the model browser or created by an AI through MCP falls onto what is under it, measured on its real mesh (same undo step)",
        "Un prop créé avec l'outil entité, déposé depuis le navigateur de modèles ou créé par une IA via MCP tombe sur ce qui est en dessous, mesuré sur son maillage réel (même étape d'annulation)",
    ),
    (
        "shell.placement.real_dims",
        "Show the real dimensions of the selection",
        "Afficher les dimensions réelles de la sélection",
    ),
    (
        "shell.placement.real_dims_tip",
        "Size, gap to the floor, overlap, footprint and lowest contact measured on the real mesh (View > Real dimensions)",
        "Taille, écart au sol, chevauchement, empreinte et point de contact le plus bas mesurés sur le maillage réel (Affichage > Dimensions réelles)",
    ),
    ("shell.placement.problem_checks", "Check for floating and sunk props", "Vérifier les props flottants et enfoncés"),
    ("shell.placement.ground_tolerance", "Grounding tolerance (units)", "Tolérance de pose au sol (unités)"),
    ("shell.placement.drop_mode", "Drop to ground mode", "Mode de Poser au sol"),
    ("shell.placement.drop_mode_flat", "Flat", "À plat"),
    ("shell.placement.drop_mode_upright", "Upright (sunk, no lean)", "Droit (enfoncé, sans inclinaison)"),
    ("shell.placement.drop_mode_lean", "Lean (Smart ground)", "Incliné (pose intelligente)"),
    (
        "shell.placement.drop_mode_tip",
        "Smart ground seats tall props (trees, posts, poles) and wide-based props on slopes: Upright sinks them by the drop of the ground across their base; Lean sinks them less and tilts them downhill by a third of the slope (at most 6°). Small props always get the flat drop.",
        "La pose intelligente cale dans les pentes les props hauts (arbres, poteaux) et à base large : Droit les enfonce de la dénivellation sous leur base ; Incliné les enfonce moins et les penche vers l'aval d'un tiers de la pente (6° au plus). Les petits props sont toujours posés à plat.",
    ),
    ("shell.placement.smart_visgroup", "Put smart grounded props in a visgroup", "Mettre les props posés intelligemment dans un visgroup"),
    (
        "shell.placement.smart_visgroup_tip",
        "The props Smart ground moves go into the visgroup \"Smart grounded\", in the same undo step",
        "Les props déplacés par la pose intelligente vont dans le visgroup \"Smart grounded\", dans la même étape d'annulation",
    ),
    ("shell.placement.smart_interval", "Suggest Smart ground", "Proposer la pose intelligente"),
    ("shell.placement.smart_interval_off", "Off", "Désactivé"),
    ("shell.placement.smart_interval_min", "Every {0} min", "Toutes les {0} min"),
    (
        "shell.placement.smart_interval_tip",
        "Checks the map in the background, only after edits, and asks when props could be smart grounded",
        "Vérifie la carte en arrière-plan, seulement après des modifications, et propose la pose intelligente quand des props en ont besoin",
    ),
    ("shell.placement.smart_tall_ratio", "Tall prop ratio (height / base diameter)", "Rapport des props hauts (hauteur / diamètre de base)"),
    (
        "shell.placement.smart_tall_ratio_tip",
        "A prop at least this many base diameters tall is treated as a tree, post or pole",
        "Un prop au moins aussi haut que ce nombre de diamètres de base est traité comme un arbre ou un poteau",
    ),
    (
        "shell.placement.ground_tolerance_tip",
        "A prop that floats above, or sinks into, the surface below it by more than this is reported; Drop to ground leaves props within it alone",
        "Un prop qui flotte au-dessus de la surface en dessous, ou s'y enfonce, de plus que cette valeur est signalé ; Poser au sol laisse les props en deçà",
    ),
    (
        "shell.placement.overlap_check",
        "Also list props that overlap other objects",
        "Lister aussi les props qui chevauchent d'autres objets",
    ),
    (
        "shell.placement.overlap_check_tip",
        "Off by default: props are often clipped into each other on purpose, and this check is slower on big maps",
        "Désactivé par défaut : les props sont souvent enfoncés les uns dans les autres exprès, et cette vérification est plus lente sur les grandes maps",
    ),
    (
        "shell.placement.problem_checks_tip",
        "Check for problems lists props that float above the floor or sink into it (measured on the real meshes, in the background; props in the 3D skybox and hanging props are left out)",
        "Vérifier les problèmes liste les props qui flottent au-dessus du sol ou s'y enfoncent (mesuré sur les maillages réels, en arrière-plan ; les props du skybox 3D et les props suspendus sont exclus)",
    ),
    ("shell.placement.prefabs", "Prefab library", "Bibliothèque de prefabs"),
    ("shell.placement.library", "Library folder:", "Dossier de la bibliothèque :"),
    (
        "shell.placement.library_tip",
        "New prefabs are saved here (Tools > Placement and props > Create prefab)",
        "Les nouveaux prefabs sont enregistrés ici (Outils > Placement et props > Créer un prefab)",
    ),
    ("shell.placement.browse", "Browse...", "Parcourir..."),
    ("shell.placement.default", "Use the default folder", "Utiliser le dossier par défaut"),
    ("shell.placement.extra_dirs", "More prefab folders (read only):", "Autres dossiers de prefabs (lecture seule) :"),
    ("shell.placement.add", "Add a folder...", "Ajouter un dossier..."),
    ("shell.placement.remove", "Remove this folder from the list", "Retirer ce dossier de la liste"),
    ("shell.placement.none", "No folder", "Aucun dossier"),
    ("shell.placement.pick_title", "Choose a folder", "Choisir un dossier"),
    ("shell.placement.game_prefabs", "List the prefabs of Garry's Mod", "Lister les prefabs de Garry's Mod"),
    (
        "shell.placement.game_prefabs_tip",
        "The Hammer prefab folders of the game install (bin/prefabs), read only",
        "Les dossiers de prefabs de Hammer dans l'installation du jeu (bin/prefabs), en lecture seule",
    ),
    ("shell.placement.group", "Group inserted prefabs", "Grouper les prefabs insérés"),
    (
        "shell.placement.group_tip",
        "The objects of each inserted prefab form a group",
        "Les objets de chaque prefab inséré forment un groupe",
    ),
    ("shell.placement.show_tab", "Show the Prefabs tab", "Afficher l'onglet Prefabs"),
    ("shell.placement.sprinkle", "Sprinkle", "Sprinkle"),
    (
        "shell.placement.sprinkle_dirs",
        "Definitions are read from the game (scripts/hammer/sprinkle), the Hammer++ folder, this folder and the folders below:",
        "Les définitions sont lues dans le jeu (scripts/hammer/sprinkle), le dossier de Hammer++, ce dossier et les dossiers ci-dessous :",
    ),
];
