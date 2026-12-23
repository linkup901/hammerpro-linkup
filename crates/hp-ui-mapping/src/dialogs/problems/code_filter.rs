//! CSEET: the code filter of Check for problems. A link from another window (`hp_app::links`, for example
//! "Show fixes" next to the edict advice of Map information) asks for the problems of some checks only;
//! the header then shows a chip that lists every problem again when clicked.

use egui::Ui;
use hp_app::{AppState, tf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CodeFilter {
    /// Code prefixes separated by commas; empty: every problem.
    pub(crate) prefixes: String,
}

impl CodeFilter {
    /// Takes the waiting request, if any. True when one was taken.
    pub(crate) fn take(&mut self, state: &mut AppState) -> bool {
        let Some(p) = state.ui.links.problems_code.take() else { return false };
        self.prefixes = p;
        true
    }

    pub(crate) fn matches(&self, code: &str) -> bool {
        self.prefixes.is_empty()
            || self.prefixes.split(',').map(str::trim).any(|p| !p.is_empty() && code.starts_with(p))
    }

    /// Changes when the filter does (part of the dialog's row cache key).
    pub(crate) fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.prefixes.hash(&mut h);
        h.finish()
    }

    /// The chip of an active filter; a click lists every problem again.
    pub(crate) fn ui(&mut self, ui: &mut Ui) {
        if self.prefixes.is_empty() {
            return;
        }
        let shown = self.prefixes.replace(',', "*, ");
        if ui
            .add(egui::Button::selectable(true, tf!("links.code_filter", shown)))
            .on_hover_text(hp_app::t!("links.code_filter_tip"))
            .clicked()
        {
            self.prefixes.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_match_and_change_the_key() {
        let mut f = CodeFilter::default();
        assert!(f.matches("missing_model") && f.matches("edict_light_name"));
        let all = f.key();
        f.prefixes = "edict_".to_owned();
        assert!(f.matches("edict_light_name") && !f.matches("missing_model"));
        assert_ne!(f.key(), all);
        f.prefixes = "bad_skin, texture_seam,".to_owned();
        assert!(f.matches("bad_skin") && f.matches("texture_seam") && !f.matches("bad_body"));
    }
}