//! CSEET: the Models tab of Map information: the model inventory (counts, missing models, static props).

use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{RichText, Ui};
use hp_app::model_inventory::{self as mi, Inventory, ModelStatus};
use hp_app::runtime::HealthRuntime;
use hp_app::{AppState, t, tf, theme};
use hp_editor::{ObjRef, SelectOp};

use crate::util::{DocKey, contains_ci};

type Key = (DocKey, u64, u64);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Show {
    #[default]
    All,
    Missing,
    Static,
}

#[derive(Default)]
pub(crate) struct ModelsTab {
    key: Option<Key>,
    job: Option<(Key, Receiver<Inventory>)>,
    pub(crate) inventory: Option<Inventory>,
    pub(crate) filter: String,
    pub(crate) show: Show,
}

impl ModelsTab {
    fn key_of(state: &AppState) -> Key {
        let limit = HealthRuntime::profile_for(state).max_static_props();
        (DocKey::of(&state.doc), state.assets.fs().map_or(0, |f| f.generation().wrapping_add(1)), limit)
    }

    /// Starts a new inventory when the map, the mounted content or the limit changed.
    pub(crate) fn refresh(&mut self, state: &AppState) {
        let key = Self::key_of(state);
        if self.key == Some(key) || self.job.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let uses = state.doc.model_inventory();
        let fs = state.assets.fs().cloned();
        let limit = key.2;
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("hp-model-inventory".into()).spawn(move || {
            hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
            let _ = tx.send(mi::resolve(uses, fs.as_ref(), limit));
        });
        match spawned {
            Ok(_) => self.job = Some((key, rx)),
            Err(_) => {
                self.inventory = Some(mi::inventory(&state.doc, state.assets.fs(), limit));
                self.key = Some(key);
            }
        }
    }

    pub(crate) fn poll(&mut self) -> bool {
        let Some((key, rx)) = &self.job else { return false };
        match rx.try_recv() {
            Ok(inv) => {
                self.key = Some(*key);
                self.inventory = Some(inv);
                self.job = None;
            }
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => self.job = None,
        }
        false
    }

    /// Waits for the running inventory (tests).
    #[cfg(test)]
    pub(crate) fn wait(&mut self) {
        while let Some((key, rx)) = self.job.take() {
            if let Ok(inv) = rx.recv() {
                self.key = Some(key);
                self.inventory = Some(inv);
            }
        }
    }

    pub(crate) fn ui(&mut self, ui: &mut Ui, state: &mut AppState) {
        self.refresh(state);
        let busy = self.poll();
        if busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
        let Some(inv) = &self.inventory else {
            ui.horizontal(|ui| {
                hp_app::widgets::spinner(ui);
                ui.label(RichText::new(t!("mapinfo.models.working")).weak());
            });
            return;
        };
        ui.label(tf!("mapinfo.models.summary", inv.rows.len(), inv.instances()));
        let share = if inv.static_limit == 0 { 0.0 } else { inv.static_props() as f64 / inv.static_limit as f64 };
        ui.label(
            RichText::new(tf!("mapinfo.models.static_summary", inv.static_props(), inv.static_limit, inv.static_models()))
                .color(super::mapinfo::fraction_color(share)),
        );
        if !inv.checked {
            ui.label(RichText::new(t!("mapinfo.models.not_checked")).weak().italics());
        } else if inv.missing() > 0 {
            ui.label(RichText::new(tf!("mapinfo.models.missing", inv.missing())).color(theme::error()));
        }
        if inv.static_rejected() > 0 {
            ui.label(RichText::new(tf!("mapinfo.models.static_rejected", inv.static_rejected())).color(theme::warning()))
                .on_hover_text(t!("mapinfo.models.static_rejected_tip"));
        }
        let mut copy = false;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.show, Show::All, t!("mapinfo.models.show_all"));
            ui.selectable_value(&mut self.show, Show::Missing, t!("mapinfo.models.show_missing"));
            ui.selectable_value(&mut self.show, Show::Static, t!("mapinfo.models.show_static"));
            if busy {
                hp_app::widgets::spinner(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t!("mapinfo.models.copy_csv")).on_hover_text(t!("mapinfo.models.copy_csv_tip")).clicked() {
                    copy = true;
                }
                hp_app::widgets::search_box(ui, &mut self.filter, t!("common.filter"));
            });
        });
        if copy {
            ui.ctx().copy_text(inv.to_csv());
        }
        let filter = self.filter.trim().to_ascii_lowercase();
        let rows: Vec<usize> = (0..inv.rows.len())
            .filter(|&i| {
                let r = &inv.rows[i];
                let shown = match self.show {
                    Show::All => true,
                    Show::Missing => r.status == ModelStatus::Missing,
                    Show::Static => r.model.static_count > 0,
                };
                shown && (filter.is_empty() || contains_ci(&r.model.path, &filter))
            })
            .collect();
        let row_h = ui.spacing().interact_size.y;
        let mut select: Option<Vec<ObjRef>> = None;
        let mut in_assets: Option<String> = None;
        egui::ScrollArea::vertical().id_salt("hp_map_info_models").auto_shrink([false, false]).show_rows(
            ui,
            row_h,
            rows.len(),
            |ui, range| {
                for i in range {
                    let Some(r) = rows.get(i).and_then(|&k| inv.rows.get(k)) else { continue };
                    let (icon, color, tip) = match r.status {
                        ModelStatus::Found if r.static_rejected() > 0 => {
                            ("⚠", theme::warning(), t!("mapinfo.models.tip_rejected"))
                        }
                        ModelStatus::Found => ("✔", theme::success(), t!("mapinfo.models.tip_found")),
                        ModelStatus::Missing => ("❌", theme::error(), t!("mapinfo.models.tip_missing")),
                        ModelStatus::NotChecked => ("?", theme::info(), t!("mapinfo.models.tip_not_checked")),
                    };
                    let resp = ui
                        .horizontal(|ui| {
                            ui.label(RichText::new(icon).color(color)).on_hover_text(tip);
                            let label = ui.add(
                                egui::Label::new(RichText::new(r.model.path.to_ascii_lowercase()).monospace())
                                    .truncate()
                                    .sense(egui::Sense::click()),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let text = if r.model.static_count > 0 {
                                    tf!("mapinfo.models.count_static", r.model.count, r.model.static_count)
                                } else {
                                    tf!("mapinfo.models.count", r.model.count)
                                };
                                ui.label(RichText::new(text).weak().small());
                            });
                            label
                        })
                        .inner;
                    let classes: Vec<String> = r.model.classes.iter().map(|(c, n)| format!("{c} × {n}")).collect();
                    let resp = resp.on_hover_text(format!("{}\n{}", classes.join("\n"), t!("mapinfo.models.row_tip")));
                    let ids = || r.model.entities.iter().map(|id| ObjRef::Entity(*id)).collect::<Vec<_>>();
                    if resp.double_clicked() {
                        select = Some(ids());
                    }
                    resp.context_menu(|ui| {
                        if ui.button(t!("mapinfo.models.select")).clicked() {
                            select = Some(ids());
                            ui.close();
                        }
                        if ui
                            .button(t!("links.show_in_assets"))
                            .on_hover_text(t!("links.show_in_assets_tip"))
                            .clicked()
                        {
                            in_assets = Some(r.model.path.clone());
                            ui.close();
                        }
                        if ui.button(t!("common.copy_text")).clicked() {
                            ui.ctx().copy_text(r.model.path.clone());
                            ui.close();
                        }
                    });
                }
            },
        );
        if let Some(objs) = select {
            state.doc.select(&objs, SelectOp::Replace);
        }
        if let Some(model) = in_assets {
            hp_app::links::show_model_in_assets(state, &model);
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;

    #[test]
    fn models_tab_lists_and_selects() {
        let _lang = crate::lang_lock();
        crate::register_translations();
        let mut state = hp_app::testing::test_state();
        let kv = |m: &str| vec![("model".to_owned(), m.to_owned())];
        state.doc.create_point_entity("prop_static", DVec3::ZERO, &kv("models/a.mdl")).expect("a");
        state.doc.create_point_entity("prop_static", DVec3::X * 64.0, &kv("models/a.mdl")).expect("a2");
        state.doc.create_point_entity("prop_physics", DVec3::X * 128.0, &kv("models/b.mdl")).expect("b");
        let mut tab = ModelsTab::default();
        tab.refresh(&state);
        tab.wait();
        let inv = tab.inventory.as_ref().expect("inventory");
        assert_eq!(inv.rows.len(), 2);
        assert_eq!((inv.instances(), inv.static_props()), (3, 2));
        assert_eq!(inv.rows[0].model.path, "models/a.mdl");
        // Same map: no new job.
        tab.refresh(&state);
        assert!(tab.job.is_none());
        for show in [Show::All, Show::Missing, Show::Static] {
            tab.show = show;
            hp_app::testing::run_ui(&mut state, |ui, state| tab.ui(ui, state));
        }
    }
}
