//! CSEET: the new FGD prompt. A small non-blocking window in the corner of the editor, shown when the start-up
//! scan (hp_app::fgd_scan, on a background thread) found FGD files that are new or changed: each with where it
//! was found, the entity classes it adds or overrides and the @include / base classes it misses, and Use,
//! Not now and Ignore this file.

use std::path::PathBuf;

use hp_app::fgd_scan::{self, DetectedFgd, FgdStatus};
use hp_app::AppState;

// The strings live in hp_app::fgd_scan::TR (registered by hp-app itself, used by the MCP tools too).
macro_rules! lt {
    ($k:literal) => {
        hp_app::i18n::tr($k)
    };
}
macro_rules! ltf {
    ($k:literal, $($a:expr),+) => {
        hp_app::i18n::tf($k, &[$(&$a as &dyn std::fmt::Display),+])
    };
}

use crate::dialogs::MapDialog;

pub(crate) fn dialogs() -> Vec<Box<dyn MapDialog>> {
    vec![Box::new(FgdScanPrompt)]
}

pub(crate) struct FgdScanPrompt;

enum Choice {
    Use(Vec<PathBuf>),
    NotNow(Vec<PathBuf>),
    Ignore(Vec<PathBuf>),
}

/// The line under a file name: status, sources, classes.
pub fn summary(d: &DetectedFgd) -> String {
    let status = match d.status {
        FgdStatus::New => lt!("fgdscan.status.new"),
        FgdStatus::Updated => lt!("fgdscan.status.updated"),
    };
    let sources: Vec<&str> = d.sources.iter().map(|s| hp_app::i18n::tr(&s.label_key())).collect();
    format!("{status} \u{b7} {} \u{b7} {}", sources.join(", "), ltf!("fgdscan.classes", d.classes_added, d.classes_overridden))
}

impl MapDialog for FgdScanPrompt {
    fn show(&mut self, ctx: &egui::Context, state: &mut AppState) {
        let rt = &state.runtime.fgd_scan;
        if !rt.prompt_open || rt.offer.is_empty() {
            return;
        }
        let offer = rt.offer.clone();
        let mut choice = None;
        egui::Window::new(lt!("fgdscan.title"))
            .id(egui::Id::new("hp_fgd_scan_prompt"))
            .collapsible(true)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -48.0))
            .show(ctx, |ui| {
                ui.label(lt!("fgdscan.intro"));
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for d in &offer {
                        ui.separator();
                        ui.label(egui::RichText::new(d.file_name()).strong()).on_hover_text(d.path.display().to_string());
                        ui.label(egui::RichText::new(summary(d)).small());
                        if !d.missing_includes.is_empty() {
                            ui.colored_label(
                                ui.visuals().warn_fg_color,
                                ltf!("fgdscan.missing_includes", d.missing_includes.join(", ")),
                            );
                        }
                        if !d.missing_bases.is_empty() {
                            ui.colored_label(ui.visuals().warn_fg_color, ltf!("fgdscan.missing_bases", d.missing_bases.join(", ")));
                        }
                        ui.horizontal(|ui| {
                            let one = vec![d.path.clone()];
                            if ui.button(lt!("fgdscan.use")).on_hover_text(lt!("fgdscan.use_tip")).clicked() {
                                choice = Some(Choice::Use(one.clone()));
                            }
                            if ui.button(lt!("fgdscan.not_now")).on_hover_text(lt!("fgdscan.not_now_tip")).clicked() {
                                choice = Some(Choice::NotNow(one.clone()));
                            }
                            if ui.button(lt!("fgdscan.ignore")).on_hover_text(lt!("fgdscan.ignore_tip")).clicked() {
                                choice = Some(Choice::Ignore(one));
                            }
                        });
                    }
                });
                if offer.len() > 1 {
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button(lt!("fgdscan.use_all")).on_hover_text(lt!("fgdscan.use_tip")).clicked() {
                            choice = Some(Choice::Use(offer.iter().map(|d| d.path.clone()).collect()));
                        }
                        if ui.button(lt!("fgdscan.not_now_all")).on_hover_text(lt!("fgdscan.not_now_tip")).clicked() {
                            choice = Some(Choice::NotNow(Vec::new()));
                        }
                    });
                }
            });
        let result = match choice {
            Some(Choice::Use(p)) => fgd_scan::use_fgds(state, &p).map(|_| ()),
            Some(Choice::NotNow(p)) => fgd_scan::not_now(state, &p).map(|_| ()),
            Some(Choice::Ignore(p)) => fgd_scan::ignore_fgds(state, &p).map(|_| ()),
            None => Ok(()),
        };
        if let Err(e) = result {
            log::warn!("FGD prompt: {e}");
        }
    }
}