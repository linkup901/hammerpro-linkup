//! CSEET: the editor side of `hp_app::settings_sync` (several windows, one settings.toml): loading with the sync,
//! saving through it, taking in the other windows' changes at the next frame and making them show.

use std::path::Path;
use std::sync::OnceLock;

use hp_app::settings::Settings;
use hp_app::settings_sync::{NoSave, SettingsSync};
use hp_app::{AppState, Severity, t};

static CTX: OnceLock<egui::Context> = OnceLock::new();
static NOTED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// The settings of the file. The sync is kept for [`install`], except with `--no-save-settings`: that run is a
/// copy of the settings that never writes and takes nothing in.
pub(crate) fn load(path: &Path, no_save: bool, sync: &mut Option<SettingsSync>) -> Settings {
    let (settings, s) = SettingsSync::load(path);
    if !no_save {
        *sync = Some(s);
    }
    settings
}

pub(crate) fn install(
    state: &mut AppState,
    sync: Option<SettingsSync>,
    automated: bool,
    no_save: bool,
    ctx: &egui::Context,
) {
    let rt = &mut state.runtime.settings_sync;
    rt.no_save = match (automated, no_save) {
        (true, _) => Some(NoSave::Automated),
        (false, true) => Some(NoSave::NoSaveSettings),
        (false, false) => None,
    };
    rt.sync = sync.filter(|_| rt.no_save.is_none());
    if let Some(sync) = &mut rt.sync {
        let _ = CTX.set(ctx.clone());
        let wake = ctx.clone();
        // An idle editor draws no frame: the watcher asks for one when the file changed.
        sync.watch(move || wake.request_repaint());
    }
}

/// Every frame: when the watcher saw the file change, take the other windows' changes in.
pub(crate) fn tick(state: &mut AppState, ctx: &egui::Context) {
    if !state.runtime.settings_sync.sync.as_ref().is_some_and(SettingsSync::changed) {
        return;
    }
    let Some(mut sync) = state.runtime.settings_sync.sync.take() else { return };
    // The key bindings live in `state.keys` between saves.
    state.settings.keybindings = state.keys.to_settings();
    let old = state.settings.clone();
    let taken_in = sync.poll(&mut state.settings);
    state.runtime.settings_sync.sync = Some(sync);
    if taken_in {
        applied(state, Some(ctx), &old);
    }
}

/// Save what this window changed (the caller has put the key bindings into the settings).
pub(crate) fn save(state: &mut AppState) -> std::io::Result<()> {
    let Some(mut sync) = state.runtime.settings_sync.sync.take() else {
        return state.settings.save(&Settings::default_path());
    };
    let old = state.settings.clone();
    let saved = sync.save(&mut state.settings);
    state.runtime.settings_sync.sync = Some(sync);
    if saved?.taken_in {
        applied(state, CTX.get(), &old);
    }
    Ok(())
}

/// What `set_setting` does after a change, for settings that came from another window.
fn applied(state: &mut AppState, ctx: Option<&egui::Context>, old: &Settings) {
    let s = &state.settings;
    if s.language != old.language {
        hp_app::i18n::set_lang(s.language);
    }
    if let Some(ctx) = ctx
        && (s.ui.theme != old.ui.theme
            || s.ui.ui_scale != old.ui.ui_scale
            || s.ui.accent_color != old.ui.accent_color
            || s.ui.monochrome != old.ui.monochrome
            || s.layout.hammer_grey != old.layout.hammer_grey)
    {
        hp_app::theme::set_accent(s.ui.accent_color);
        hp_app::theme::set_monochrome(s.ui.monochrome);
        hp_app::theme::set_hammer_grey(s.layout.hammer_grey);
        hp_app::theme::apply(ctx, s.ui.theme, s.ui.ui_scale);
    }
    let preset = s.workflow.keymap_preset;
    if preset != old.workflow.keymap_preset {
        state.keys = hp_app::actions::KeyBindings::from_preset(preset, &s.keybindings);
    } else if s.keybindings != old.keybindings {
        state.keys = hp_app::actions::KeyBindings::from_preset(state.keys.preset(), &s.keybindings);
    }
    state.apply_selection_undo_setting();
    crate::files::apply_doc_options(state);
    // One line a minute at most: another window may be saving every two seconds while a slider is dragged.
    let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    if noted.is_none_or(|at| at.elapsed().as_secs() >= 60) {
        *noted = Some(std::time::Instant::now());
        state.log(Severity::Info, t!("settings_sync.taken_in"));
    }
    drop(noted);
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
}