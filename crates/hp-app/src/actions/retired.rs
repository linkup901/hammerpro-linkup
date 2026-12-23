//! CSEET: actions folded into another one. The old id keeps working everywhere an id is read (`run_action`,
//! scripts, key bindings in settings.toml), and the action that took over can carry the retired one's label.
//! Generic: add a row to `RETIRED` when two commands become one.

use std::collections::BTreeMap;

use super::Action;

/// `(retired id, the action that does its job now)`.
pub const RETIRED: &[(&str, Action)] = &[
    // "Drop to ground" and "Settle floating objects" were the same scan: one command, labelled Drop to ground.
    ("drop_to_ground", Action::SettleFloating),
];

/// The action a retired id now means.
pub fn action_for(id: &str) -> Option<Action> {
    RETIRED.iter().find(|(old, _)| *old == id).map(|(_, a)| *a)
}

/// The id whose label (`action.<id>`) the action shows: its own, or the retired one it took over from.
pub fn label_id(action: Action) -> &'static str {
    match action {
        Action::SettleFloating => "drop_to_ground",
        other => other.id(),
    }
}

/// Settings migration: a shortcut the user gave a retired action moves to the action that took over (unless
/// that one has its own custom shortcut already). Runs on every load; a second run changes nothing.
pub fn migrate_keybindings(keys: &mut BTreeMap<String, String>) {
    for (old, new) in RETIRED {
        if let Some(shortcut) = keys.remove(*old) {
            keys.entry(new.id().to_owned()).or_insert(shortcut);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_ids_resolve_and_are_not_declared_twice() {
        for (old, new) in RETIRED {
            assert!(Action::DECLARED.iter().all(|a| a.id() != *old), "{old} is still a declared action");
            assert_eq!(Action::from_id(old), Some(*new));
            assert_eq!(action_for(old), Some(*new));
        }
        assert_eq!(Action::from_id("settle_floating"), Some(Action::SettleFloating));
        assert_eq!(Action::from_id("no_such_action"), None);
    }

    #[test]
    fn the_one_ground_command_is_labelled_drop_to_ground() {
        use crate::i18n::{Lang, tr_in};
        assert_eq!(Action::SettleFloating.label_key(), "action.drop_to_ground");
        assert_eq!(tr_in(&Action::SettleFloating.label_key(), Lang::En), "Drop to ground");
        assert_eq!(Action::FitToGround.label_key(), "action.fit_to_ground");
        let ground: Vec<&Action> =
            Action::DECLARED.iter().filter(|a| tr_in(&a.label_key(), Lang::En) == "Drop to ground").collect();
        assert_eq!(ground.len(), 1, "one menu entry");
    }

    #[test]
    fn a_custom_shortcut_of_a_retired_action_moves_over() {
        let mut keys = BTreeMap::new();
        keys.insert("drop_to_ground".to_owned(), "Ctrl+Shift+G".to_owned());
        keys.insert("undo".to_owned(), "Ctrl+Alt+Z".to_owned());
        migrate_keybindings(&mut keys);
        assert_eq!(keys.get("settle_floating").map(String::as_str), Some("Ctrl+Shift+G"));
        assert!(!keys.contains_key("drop_to_ground"));
        assert_eq!(keys.len(), 2);
        let once = keys.clone();
        migrate_keybindings(&mut keys);
        assert_eq!(keys, once, "idempotent");
        // The surviving action's own custom shortcut wins.
        let mut keys = BTreeMap::new();
        keys.insert("drop_to_ground".to_owned(), "Ctrl+Shift+G".to_owned());
        keys.insert("settle_floating".to_owned(), "F9".to_owned());
        migrate_keybindings(&mut keys);
        assert_eq!(keys.get("settle_floating").map(String::as_str), Some("F9"));
        assert_eq!(keys.len(), 1);
    }

    #[test]
    fn settings_files_with_a_retired_shortcut_load_migrated() {
        let mut s: crate::settings::Settings =
            toml::from_str("[keybindings]\ndrop_to_ground = \"Ctrl+Shift+G\"\n").expect("parse");
        s.migrate();
        assert_eq!(s.keybindings.get("settle_floating").map(String::as_str), Some("Ctrl+Shift+G"));
        assert!(!s.keybindings.contains_key("drop_to_ground"));
    }
}