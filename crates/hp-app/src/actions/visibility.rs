use crate::actions::{Action, Check};
use crate::i18n::TrTable;
use crate::state::AppState;

action_list! { visibility_actions {
    ToolCordon => "tool_cordon", Tools, ToolsSwitch, None, Ready;
    ToolMeasure => "tool_measure", Tools, ToolsOrigin, None, Ready;
    ToggleCordon => "toggle_cordon", View, ViewHide, None, Ready;
    MoveToVisgroup => "move_to_visgroup", View, ViewHide, None, Ready;
    RemoveFromAllVisgroups => "remove_from_all_visgroups", View, ViewHide, None, Ready;
    HiddenToVisgroup => "hidden_to_visgroup", View, ViewHide, None, Ready;
}}

pub(super) const REPEATS: &[Action] = &[];

fn any_hidden(state: &AppState) -> bool {
    let revision = state.doc.revision();
    let cache = &state.runtime.visibility.hidden_cache;
    if let Some((r, hidden)) = cache.get()
        && r == revision
    {
        return hidden;
    }
    let scene = state.doc.scene();
    let hidden = scene.solids().values().any(|n| n.solid.hidden) || scene.entities().values().any(|n| n.entity.hidden);
    cache.set(Some((revision, hidden)));
    hidden
}

pub(super) fn enabled(state: &AppState, action: Action) -> Option<bool> {
    match action {
        Action::MoveToVisgroup | Action::RemoveFromAllVisgroups => Some(!state.doc.selection().objects.is_empty()),
        Action::HiddenToVisgroup => Some(any_hidden(state)),
        _ => None,
    }
}

pub(super) fn check(state: &AppState, action: Action) -> Option<Check> {
    match action {
        Action::ToggleCordon => Some(Check::Toggle(state.doc.scene().cordons().active)),
        _ => None,
    }
}

pub(super) fn icon(action: Action) -> Option<&'static str> {
    match action {
        Action::ToggleCordon => Some("▣"),
        Action::MoveToVisgroup => Some("📂"),
        Action::HiddenToVisgroup => Some("👁"),
        _ => None,
    }
}

pub(super) const TR: TrTable = &[
    ("action.tool_cordon", "Cordon tool", "Outil cordon"),
    ("action.tool_measure", "Measure tool", "Outil mesure"),
    ("tool.measure", "Measure", "Mesure"),
    ("action.toggle_cordon", "Use cordons", "Utiliser les cordons"),
    ("action.move_to_visgroup", "Move to visgroup...", "Déplacer vers un visgroup..."),
    ("action.remove_from_all_visgroups", "Remove from all visgroups", "Retirer de tous les visgroups"),
    ("shell.undo.remove_from_all_visgroups", "Remove from all visgroups", "Retrait de tous les visgroups"),
    ("action.hidden_to_visgroup", "Make a visgroup of hidden objects", "Créer un visgroup des objets masqués"),
    ("tool.cordon", "Cordon", "Cordon"),
    ("shell.undo.toggle_cordons", "Toggle cordons", "Activation des cordons"),
    ("shell.undo.new_cordon", "New cordon", "Nouveau cordon"),
    ("shell.undo.delete_cordon", "Delete cordon", "Suppression du cordon"),
    ("shell.undo.rename_cordon", "Rename cordon", "Renommage du cordon"),
    ("shell.undo.toggle_cordon", "Toggle cordon", "Activation du cordon"),
    ("shell.undo.cordon_mode", "Cordon mode", "Mode du cordon"),
    ("shell.undo.resize_cordon", "Resize cordon", "Redimensionnement du cordon"),
    ("shell.undo.set_visgroups", "Set visgroups", "Affectation des visgroups"),
    ("shell.undo.move_to_visgroup", "Move to visgroup", "Déplacement vers un visgroup"),
    ("shell.undo.visgroup_from_hidden_objects", "Visgroup from hidden objects", "Visgroup des objets masqués"),
    ("shell.undo.review_visgroup", "Review visgroup", "Visgroup de vérification"),
    ("shell.undo.reorder_visgroup", "Reorder visgroup", "Changement d'ordre du visgroup"),
    ("shell.undo.add_glow_sprites", "Add glow sprites", "Ajout de sprites de halo"),
    ("shell.undo.add_ambient_sounds", "Add ambient sounds", "Ajout de sons d'ambiance"),
    ("shell.undo.remove_ambient_sounds", "Remove ambient sounds", "Suppression des sons d'ambiance"),
    ("shell.undo.lower_sound_radii", "Lower sound radii", "Réduction des rayons de son"),
    ("shell.undo.edit_audio_audit_settings", "Edit audio audit settings", "Modification des réglages de l'audit audio"),
    ("shell.undo.remove_glow_sprites", "Remove glow sprites", "Suppression des sprites de halo"),
    ("shell.undo.put_into_visgroups", "Put into visgroups", "Placement dans des visgroups"),
    ("shell.undo.edit_lighting_audit_settings", "Edit lighting audit settings", "Modification des réglages de l'audit d'éclairage"),
    ("shell.undo.set_lightmap_scales", "Set lightmap scales", "Échelles de lightmap"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_objects_enable_the_conversion() {
        let mut state = crate::testing::test_state();
        assert_eq!(enabled(&state, Action::HiddenToVisgroup), Some(false));
        state.doc.set_hidden(&[hp_editor::ObjRef::Solid(2)], true);
        assert_eq!(enabled(&state, Action::HiddenToVisgroup), Some(true));
        assert_eq!(enabled(&state, Action::MoveToVisgroup), Some(false));
        state.doc.set_selection(&[hp_editor::ObjRef::Solid(3)]);
        assert_eq!(enabled(&state, Action::MoveToVisgroup), Some(true));
        assert_eq!(enabled(&state, Action::RemoveFromAllVisgroups), Some(true));
        assert_eq!(check(&state, Action::ToggleCordon), Some(Check::Toggle(false)));
        state.doc.set_cordons_enabled(true).expect("on");
        assert_eq!(check(&state, Action::ToggleCordon), Some(Check::Toggle(true)));
        assert!(Action::ToggleCordon.is_ready() && Action::ToolCordon.is_ready());
    }
}
