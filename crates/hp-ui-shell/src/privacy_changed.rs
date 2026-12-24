//! CSEET: the start-up warning "privacy settings changed outside this window" (see
//! `hp_app::settings_sync::privacy_seen`). A dialog, not a toast, and not an automatic prompt in the sense of
//! Quiet mode: it shows whenever the settings file does not say what the user last set or confirmed.

use egui::RichText;
use hp_app::i18n::TrTable;
use hp_app::settings::{AiChoice, AiLevel, AiMode};
use hp_app::settings_sync::privacy_seen::{Change, Value};
use hp_app::{AppState, t, tf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// "Keep the new values".
    Keep,
    /// "Put the old values back".
    PutBack,
}

fn window_id() -> egui::Id {
    egui::Id::unique("hp_privacy_changed")
}

/// The name of a watched setting as Settings shows it.
fn label(key: &str) -> String {
    if let Some(level) = key.strip_prefix("privacy.ai_levels.") {
        let name = match Value::String(level.to_owned()).try_into::<AiLevel>() {
            Ok(l) => crate::settings_dialog::ai_level_label(l).to_owned(),
            Err(_) => level.to_owned(),
        };
        return tf!("shell.privacy_changed.level", name);
    }
    match key {
        "privacy.offline_only" => t!("shell.privacy.offline"),
        "privacy.allow_lan_collab" => t!("shell.privacy.lan"),
        "privacy.ai_mode" => t!("shell.privacy_changed.ai_mode"),
        "privacy.ai_extra_roots" => t!("shell.privacy.roots"),
        "privacy.ai_auto_read_outside" => t!("shell.privacy.auto_read_outside"),
        "privacy.ai_allow_unc" => t!("shell.privacy.allow_unc"),
        "privacy.ai_prompt_timeout_secs" => t!("shell.privacy_changed.timeout"),
        "mcp.start_with_app" => t!("shell.mcp_page.start_with_app"),
        other => other,
    }
    .to_owned()
}

/// A value in plain words: on / off, the names Settings uses, folders one after the other.
fn value_text(key: &str, v: &Value) -> String {
    match v {
        Value::Boolean(true) => t!("shell.privacy_changed.on").to_owned(),
        Value::Boolean(false) => t!("shell.privacy_changed.off").to_owned(),
        Value::Integer(n) if key == "privacy.ai_prompt_timeout_secs" => format!("{n} s"),
        Value::Array(items) if items.is_empty() => t!("shell.privacy_changed.none").to_owned(),
        Value::Array(items) => items
            .iter()
            .map(|i| i.as_str().map_or_else(|| i.to_string(), str::to_owned))
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(s) if key == "privacy.ai_mode" => match v.clone().try_into::<AiMode>() {
            Ok(m) => crate::settings_dialog::ai_mode_label(m).to_owned(),
            Err(_) => s.clone(),
        },
        Value::String(s) if key.starts_with("privacy.ai_levels.") => match v.clone().try_into::<AiChoice>() {
            Ok(AiChoice::Allow) => t!("shell.privacy.choice.allow").to_owned(),
            Ok(AiChoice::Ask) => t!("shell.privacy.choice.ask").to_owned(),
            Ok(AiChoice::Deny) => t!("shell.privacy.choice.deny").to_owned(),
            Err(_) => s.clone(),
        },
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// One line per changed setting: "Offline only: was off, is now on".
pub fn lines(changes: &[Change]) -> Vec<String> {
    changes
        .iter()
        .map(|c| tf!("shell.privacy_changed.line", label(&c.key), value_text(&c.key, &c.was), value_text(&c.key, &c.now)))
        .collect()
}

/// What one frame of the warning did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// The dialog was on screen this frame.
    pub drawn: bool,
    pub answer: Option<Answer>,
}

/// The warning, once per frame. It has no "never show again", and Quiet mode does not hide it. While an AI app
/// drives the window (ui_click and friends) the buttons do not answer: only a person can.
pub fn show(ctx: &egui::Context, state: &mut AppState) -> Shown {
    let seen = &state.runtime.settings_sync.seen;
    if !seen.asks() {
        return Shown::default();
    }
    let lines = lines(seen.pending());
    let ai = seen.ai_driving();
    let mut answer = None;
    let drawn = egui::Window::new(t!("shell.privacy_changed.title"))
        .id(window_id())
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 90.0))
        .show(ctx, |ui| {
            ui.set_max_width(540.0);
            ui.label(t!("shell.privacy_changed.intro"));
            ui.add_space(6.0);
            for line in &lines {
                ui.label(RichText::new(format!("\u{2022} {line}")).strong());
            }
            ui.add_space(6.0);
            ui.label(RichText::new(t!("shell.privacy_changed.in_use")).small().weak());
            if ai {
                ui.colored_label(hp_app::theme::warning(), t!("shell.privacy_changed.ai_wait"));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!ai, egui::Button::new(t!("shell.privacy_changed.keep")))
                    .on_hover_text(t!("shell.privacy_changed.keep_tip"))
                    .clicked()
                {
                    answer = Some(Answer::Keep);
                }
                if ui
                    .add_enabled(!ai, egui::Button::new(t!("shell.privacy_changed.put_back")))
                    .on_hover_text(t!("shell.privacy_changed.put_back_tip"))
                    .clicked()
                {
                    answer = Some(Answer::PutBack);
                }
            });
        })
        .is_some();
    // A click that arrived in the same frame as AI input is not an answer.
    Shown { drawn, answer: answer.filter(|_| !ai) }
}

pub(crate) const TR: TrTable = &[
    (
        "shell.privacy_changed.title",
        "Privacy settings were changed outside this window",
        "Paramètres de confidentialité modifiés hors de cette fenêtre",
    ),
    (
        "shell.privacy_changed.intro",
        "These privacy and AI permission settings are not what you last set or confirmed in Settings. They were changed outside this window: in another Hammer Pro window, in the settings file, or by another program.",
        "Ces paramètres de confidentialité et de permissions de l'IA ne sont pas ceux que vous avez réglés ou confirmés en dernier dans les Paramètres. Ils ont été modifiés hors de cette fenêtre : dans une autre fenêtre de Hammer Pro, dans le fichier de paramètres ou par un autre programme.",
    ),
    ("shell.privacy_changed.line", "{0}: was {1}, is now {2}", "{0} : était {1}, est maintenant {2}"),
    (
        "shell.privacy_changed.in_use",
        "The new values are in use now. Choose which ones to keep.",
        "Les nouvelles valeurs sont utilisées en ce moment. Choisissez lesquelles garder.",
    ),
    ("shell.privacy_changed.keep", "Keep the new values", "Garder les nouvelles valeurs"),
    (
        "shell.privacy_changed.keep_tip",
        "Hammer Pro remembers the new values as your choice and does not ask about them again",
        "Hammer Pro retient les nouvelles valeurs comme votre choix et ne pose plus la question",
    ),
    ("shell.privacy_changed.put_back", "Put the old values back", "Remettre les anciennes valeurs"),
    (
        "shell.privacy_changed.put_back_tip",
        "Restores the values you last set or confirmed and saves them to the settings file",
        "Rétablit les valeurs que vous avez réglées ou confirmées en dernier et les enregistre dans le fichier de paramètres",
    ),
    (
        "shell.privacy_changed.ai_wait",
        "An AI app is driving this window right now, so the buttons are off until it stops. Only you can answer this.",
        "Une application d'IA pilote cette fenêtre en ce moment : les boutons sont désactivés jusqu'à ce qu'elle s'arrête. Vous seul pouvez répondre.",
    ),
    ("shell.privacy_changed.on", "on", "activé"),
    ("shell.privacy_changed.off", "off", "désactivé"),
    ("shell.privacy_changed.none", "none", "aucun"),
    ("shell.privacy_changed.ai_mode", "AI permission mode", "Mode de permission de l'IA"),
    ("shell.privacy_changed.level", "AI permission level \"{0}\"", "Niveau de permission de l'IA « {0} »"),
    ("shell.privacy_changed.timeout", "Approval prompt timeout", "Délai des demandes d'autorisation"),
    (
        "shell.privacy_changed.kept",
        "Privacy settings: the new values were kept.",
        "Paramètres de confidentialité : les nouvelles valeurs ont été gardées.",
    ),
    (
        "shell.privacy_changed.restored",
        "Privacy settings: the old values were put back and saved.",
        "Paramètres de confidentialité : les anciennes valeurs ont été remises et enregistrées.",
    ),
    (
        "shell.privacy_changed.restore_failed",
        "Privacy settings: the old values could not be put back ({0}). Nothing was changed.",
        "Paramètres de confidentialité : impossible de remettre les anciennes valeurs ({0}). Rien n'a été modifié.",
    ),
];

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hp_app::settings::Settings;
    use hp_app::settings_sync::privacy_seen::{Mode, SeenRuntime};

    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("hp_privchanged_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("settings.toml")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A state whose (temporary) settings file was edited behind the user's back.
    fn changed_state(dir: &Dir) -> AppState {
        let mut state = hp_app::testing::test_state();
        crate::register_translations();
        let path = dir.file();
        let mut s = Settings { language_chosen: true, ..Settings::default() };
        s.save(&path).unwrap();
        assert!(!SeenRuntime::start(&path, &s, Mode::Window).asks(), "the first run is silent");
        s.privacy.offline_only = true;
        s.privacy.ai_mode = AiMode::Auto;
        s.privacy.ai_levels.write_files = AiChoice::Allow;
        s.privacy.ai_extra_roots = vec![PathBuf::from("C:/"), PathBuf::from("D:/maps")];
        s.privacy.ai_allow_unc = true;
        s.privacy.ai_prompt_timeout_secs = 600;
        s.mcp.start_with_app = true;
        s.save(&path).unwrap();
        state.settings = Settings::load_or_default(&path);
        state.runtime.settings_sync.seen = SeenRuntime::start(&path, &state.settings, Mode::Window);
        state
    }

    /// The Offline only box of Settings and of the first-run wizard, clicked by a person and by an AI app.
    #[test]
    fn a_click_in_settings_is_recorded_but_not_one_an_ai_app_made() {
        let _lang = hp_app::testing::lang_lock();
        let dir = Dir::new("uiclick");
        let mut state = hp_app::testing::test_state();
        crate::register_translations();
        let s = Settings { language_chosen: true, ..Settings::default() };
        s.save(&dir.file()).unwrap();
        state.settings = Settings::load_or_default(&dir.file());
        state.runtime.settings_sync.seen = SeenRuntime::start(&dir.file(), &state.settings, Mode::Window);
        let record = dir.0.join("settings.privacy-seen.toml");
        let first = std::fs::read_to_string(&record).unwrap();
        assert!(first.contains("offline_only = false"), "{first}");

        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let run = |state: &mut AppState, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
            ctx.run_ui(input, |ui| crate::settings_dialog::offline_checkbox(ui, state)).textures_delta.clear();
        };
        let click = |state: &mut AppState, pos: egui::Pos2, ai: bool| {
            let button = egui::PointerButton::Primary;
            let modifiers = egui::Modifiers::NONE;
            for events in [
                vec![egui::Event::PointerMoved(pos)],
                vec![egui::Event::PointerButton { pos, button, pressed: true, modifiers }],
                vec![egui::Event::PointerButton { pos, button, pressed: false, modifiers }],
                Vec::new(),
            ] {
                if ai {
                    // What the editor does in every frame in which an AI app's input is waiting or settling.
                    state.runtime.settings_sync.seen.ai_drives();
                }
                run(state, events);
            }
        };
        run(&mut state, Vec::new());
        // A frame without a click records nothing.
        assert!(!state.runtime.settings_sync.seen.tick(&state.settings));

        // An AI app (ui_click) ticks the box: the setting changes in this window, but not the record.
        let spot = (0..12)
            .flat_map(|dy| (0..24).map(move |dx| egui::pos2(6.0 + dx as f32 * 8.0, 6.0 + dy as f32 * 4.0)))
            .find(|pos| {
                click(&mut state, *pos, true);
                state.settings.privacy.offline_only
            })
            .expect("the box is somewhere near the top left");
        assert!(state.settings_dirty, "the window saves it as always");
        assert!(!state.runtime.settings_sync.seen.tick(&state.settings), "not the user's own choice");
        assert_eq!(std::fs::read_to_string(&record).unwrap(), first);
        // So the next start would ask about it.
        let mut next = Settings::load_or_default(&dir.file());
        next.privacy.offline_only = true;
        assert_eq!(SeenRuntime::start(&dir.file(), &Settings::default(), Mode::ReadOnly).pending().len(), 0);
        next.save(&dir.file()).unwrap();
        let asked = SeenRuntime::start(&dir.file(), &next, Mode::ReadOnly);
        assert_eq!(asked.pending().len(), 1);
        assert_eq!(asked.pending()[0].key, "privacy.offline_only");

        // The user clicks the same box (off, then on again): recorded each time.
        std::thread::sleep(std::time::Duration::from_millis(650));
        click(&mut state, spot, false);
        assert!(!state.settings.privacy.offline_only);
        assert!(state.runtime.settings_sync.seen.tick(&state.settings), "saved and recorded at once");
        click(&mut state, spot, false);
        assert!(state.settings.privacy.offline_only);
        assert!(state.runtime.settings_sync.seen.tick(&state.settings));
        let now = std::fs::read_to_string(&record).unwrap();
        assert!(now.contains("offline_only = true"), "{now}");
        assert!(!SeenRuntime::start(&dir.file(), &next, Mode::Window).asks(), "the user's own choice: nothing to ask");
    }

    fn frame(ctx: &egui::Context, state: &mut AppState) -> Shown {
        let mut shown = Shown::default();
        ctx.run_ui(egui::RawInput::default(), |ui| shown = show(ui.ctx(), state)).textures_delta.clear();
        shown
    }

    #[test]
    fn the_dialog_lists_was_and_now_in_plain_words() {
        assert!(hp_app::i18n::lint_table(TR).is_empty(), "{:?}", hp_app::i18n::lint_table(TR));
        let _lang = hp_app::testing::lang_lock();
        let dir = Dir::new("lines");
        let state = changed_state(&dir);
        let lines = lines(state.runtime.settings_sync.seen.pending());
        assert_eq!(
            lines,
            [
                "Start the MCP server when Hammer Pro starts: was off, is now on",
                "Ask about network paths (\\\\server\\share) instead of refusing them: was off, is now on",
                "Folders AI tools may write to: was none, is now C:/, D:/maps",
                "AI permission level \"Write files\": was Ask, is now Allow",
                "AI permission mode: was Per-tool levels, is now Auto",
                "Approval prompt timeout: was 50 s, is now 600 s",
                "Offline only: was off, is now on",
            ]
        );
        assert!(t!("shell.privacy_changed.intro").contains("outside this window"));
        assert!(t!("shell.privacy_changed.intro").contains("another program"));
        assert_eq!(t!("shell.privacy_changed.keep"), "Keep the new values");
        assert_eq!(t!("shell.privacy_changed.put_back"), "Put the old values back");
        // A key this build has no name for is shown as it is written in the file.
        let odd = Change { key: "mcp.some_new_key".into(), was: Value::Integer(1), now: Value::Integer(2) };
        assert_eq!(super::lines(&[odd]), ["mcp.some_new_key: was 1, is now 2"]);
    }

    #[test]
    fn it_shows_in_quiet_mode_waits_for_a_click_and_has_no_never_again() {
        let _lang = hp_app::testing::lang_lock();
        let dir = Dir::new("quiet");
        let mut state = changed_state(&dir);
        hp_app::automation::apply_command(&mut state, "quiet on").unwrap();
        assert!(hp_app::automation::quiet(&state), "Quiet mode is on");
        let ctx = egui::Context::default();
        let record = std::fs::read(dir.0.join("settings.privacy-seen.toml")).unwrap();
        for _ in 0..3 {
            let shown = frame(&ctx, &mut state);
            assert!(shown.drawn, "the warning is on screen in Quiet mode too");
            assert_eq!(shown.answer, None, "and waits for a click");
        }
        assert_eq!(state.runtime.settings_sync.seen.pending().len(), 7, "showing it answers nothing");
        assert_eq!(std::fs::read(dir.0.join("settings.privacy-seen.toml")).unwrap(), record);
        assert!(state.settings.privacy.offline_only, "and changes nothing");
        // No translation of this dialog offers to hide it for good.
        for (key, en, fr) in TR {
            for text in [en, fr] {
                let text = text.to_lowercase();
                assert!(!text.contains("never") && !text.contains("jamais") && !text.contains("don't ask"), "{key}");
            }
        }
        // Nothing to ask: nothing drawn.
        let mut calm = hp_app::testing::test_state();
        assert_eq!(frame(&ctx, &mut calm), Shown::default());
    }

    #[test]
    fn the_buttons_do_not_answer_while_an_ai_app_drives_the_window() {
        let _lang = hp_app::testing::lang_lock();
        let dir = Dir::new("aiclick");
        let mut state = changed_state(&dir);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let input = |events: Vec<egui::Event>| egui::RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let run = |state: &mut AppState, events: Vec<egui::Event>| {
            let mut shown = Shown::default();
            ctx.run_ui(input(events), |ui| shown = show(ui.ctx(), state)).textures_delta.clear();
            shown
        };
        // Lay the dialog out, then find the first button by clicking through the window from the outside in.
        for _ in 0..3 {
            assert!(run(&mut state, Vec::new()).drawn);
        }
        let area = ctx.memory(|m| m.area_rect(window_id())).expect("the dialog has a place on screen");
        let click = |state: &mut AppState, pos: egui::Pos2| {
            run(state, vec![egui::Event::PointerMoved(pos)]);
            run(
                state,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                }],
            );
            run(
                state,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
            )
        };
        // The buttons sit in the last row, at the left.
        let spots: Vec<egui::Pos2> = (0..40)
            .flat_map(|dy| (0..12).map(move |dx| (dx, dy)))
            .map(|(dx, dy)| egui::pos2(area.left() + 14.0 + dx as f32 * 12.0, area.bottom() - 6.0 - dy as f32 * 3.0))
            .collect();
        // With an AI app driving, no spot of the dialog answers.
        for pos in &spots {
            state.runtime.settings_sync.seen.ai_drives();
            assert_eq!(click(&mut state, *pos).answer, None, "{pos:?}");
        }
        assert_eq!(state.runtime.settings_sync.seen.pending().len(), 7);
        // A person's click on the same spots does.
        std::thread::sleep(std::time::Duration::from_millis(650));
        let answered = spots.iter().find_map(|pos| click(&mut state, *pos).answer);
        assert_eq!(answered, Some(Answer::Keep), "the left button is Keep the new values");
    }
}
