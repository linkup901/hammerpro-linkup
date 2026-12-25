//! CSEET Precision Placement: its menu entries.

use crate::actions::{Action, Check};
use crate::i18n::TrTable;
use crate::state::AppState;

action_list! { precision_actions {
    ShowPrecision => "show_precision", Tools, ToolsPlaceObjects, None, Ready;
    PreciseMakeContact => "precise_make_contact", Tools, ToolsPrecision, None, Ready;
    PreciseRemoveIntersection => "precise_remove_intersection", Tools, ToolsPrecision, None, Ready;
    PreciseSeat => "precise_seat", Tools, ToolsPrecision, None, Ready;
    ExtendToMeet => "extend_to_meet", Tools, ToolsPrecision, None, Ready;
    ToggleContactAssist => "toggle_contact_assist", Tools, ToolsContactAssist, None, Ready;
    ToggleContactCamera => "toggle_contact_camera", Tools, ToolsContactAssist, None, Ready;
    ToggleContactXray => "toggle_contact_xray", Tools, ToolsContactAssist, None, Ready;
    ToggleContactProjection => "toggle_contact_projection", Tools, ToolsContactAssist, None, Ready;
    ToggleSurfaceFollowing => "toggle_surface_following", Tools, ToolsContactAssist, None, Ready;
}}

pub(super) const REPEATS: &[Action] = &[];

pub(super) fn enabled(state: &AppState, action: Action) -> Option<bool> {
    match action {
        Action::PreciseMakeContact
        | Action::PreciseRemoveIntersection
        | Action::PreciseSeat
        | Action::ExtendToMeet => Some(!state.doc.selection().objects.is_empty()),
        _ => None,
    }
}

pub(super) fn check(state: &AppState, action: Action) -> Option<Check> {
    match action {
        Action::ShowPrecision => Some(Check::Toggle(state.runtime.precision.open)),
        Action::ToggleContactAssist => Some(Check::Toggle(state.settings.placement.contact.enabled)),
        Action::ToggleContactCamera => Some(Check::Toggle(state.settings.placement.contact.camera)),
        Action::ToggleContactXray => Some(Check::Toggle(state.settings.placement.contact.xray)),
        Action::ToggleContactProjection => Some(Check::Toggle(state.settings.placement.contact.projection)),
        Action::ToggleSurfaceFollowing => Some(Check::Toggle(state.settings.placement.contact.follow)),
        _ => None,
    }
}

pub(super) fn icon(action: Action) -> Option<&'static str> {
    match action {
        Action::ShowPrecision => Some("⌖"),
        Action::PreciseMakeContact => Some("⬇"),
        Action::PreciseRemoveIntersection => Some("⬆"),
        Action::PreciseSeat => Some("⚖"),
        Action::ExtendToMeet => Some("▶"),
        _ => None,
    }
}

pub(super) const TR: TrTable = &[
    ("menu.precision", "Precision placement", "Placement de précision"),
    ("action.show_precision", "Precision Placement...", "Placement de précision..."),
    ("action.precise_make_contact", "Make contact", "Mettre en contact"),
    ("action.precise_remove_intersection", "Remove intersection", "Supprimer l'intersection"),
    ("action.precise_seat", "Best seat on the surface below", "Meilleure assise sur la surface du dessous"),
    ("action.extend_to_meet", "Extend beam to meet surface", "Prolonger la poutre jusqu'à la surface"),
    ("action.toggle_contact_assist", "Contact Assist while dragging", "Assistance de contact en déplaçant"),
    ("action.toggle_contact_camera", "Contact camera", "Caméra de contact"),
    ("action.toggle_contact_xray", "Contact X-ray", "Rayons X des contacts"),
    ("action.toggle_contact_projection", "Show where it would land", "Montrer où il se poserait"),
    ("action.toggle_surface_following", "Lock contact (follow the surface)", "Verrouiller le contact (suivre la surface)"),
    ("shell.undo.make_contact", "Make contact", "Mise en contact"),
    ("shell.undo.remove_intersection", "Remove intersection", "Suppression de l'intersection"),
    ("shell.undo.align_to_surface", "Align to surface", "Alignement sur la surface"),
    ("shell.undo.offset_from_surface", "Offset from surface", "Écart avec la surface"),
    ("shell.undo.embed_in_surface", "Embed in surface", "Enfoncement dans la surface"),
    ("shell.undo.centre_on_surface", "Centre on surface", "Centrage sur la surface"),
    ("shell.undo.settle", "Settle", "Pose"),
    ("shell.undo.balance", "Balance", "Équilibrage"),
    ("shell.undo.conform_to_ground", "Conform to ground", "Ajustement au terrain"),
    ("shell.undo.best_seat", "Best seat", "Meilleure assise"),
    ("shell.undo.precise_step", "Precise step", "Pas précis"),
    ("shell.undo.flush_faces", "Flush faces", "Faces alignées"),
    ("shell.undo.extend_to_meet", "Extend to meet", "Prolongement jusqu'à la surface"),
    ("shell.undo.correct_contact", "Correct contact", "Correction du contact"),
    ("shell.undo.mcp_contact_inspector_fix", "MCP: correct contacts", "MCP : correction des contacts"),
    ("shell.undo.mcp_precise_place", "MCP: precise placement", "MCP : placement de précision"),
    ("shell.undo.mcp_flush_faces", "MCP: flush faces", "MCP : faces alignées"),
    ("shell.undo.mcp_extend_to_meet", "MCP: extend to meet", "MCP : prolongement jusqu'à la surface"),
];
