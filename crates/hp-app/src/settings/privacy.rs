//! CSEET: Settings > Privacy and network.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// How AI tool calls (MCP) are approved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMode {
    /// Ask before every call that does more than read.
    Ask,
    /// Use the per-level choices below (the default).
    #[default]
    Levels,
    /// Allow every tool without asking. Calls are still logged and file
    /// writes stay inside the allowed folders.
    Auto,
}

impl AiMode {
    pub const ALL: [AiMode; 3] = [AiMode::Ask, AiMode::Levels, AiMode::Auto];
}

/// What an AI tool may do, from least to most powerful.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiLevel {
    /// Reads the map, the content and the editor state.
    ReadOnly,
    /// Changes the open map (undoable) and saves it.
    EditMap,
    /// Runs the map compilers (VBSP, VVIS, VRAD, cubemaps, nav).
    Compile,
    /// Writes other files: exports, materials, settings, configs.
    WriteFiles,
    /// Starts programs, drives the editor UI or uses the network.
    RunPrograms,
}

impl AiLevel {
    pub const ALL: [AiLevel; 5] =
        [AiLevel::ReadOnly, AiLevel::EditMap, AiLevel::Compile, AiLevel::WriteFiles, AiLevel::RunPrograms];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiChoice {
    Allow,
    Ask,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiLevels {
    pub read_only: AiChoice,
    pub edit_map: AiChoice,
    pub compile: AiChoice,
    pub write_files: AiChoice,
    pub run_programs: AiChoice,
}

impl Default for AiLevels {
    fn default() -> Self {
        Self {
            read_only: AiChoice::Allow,
            edit_map: AiChoice::Allow,
            compile: AiChoice::Allow,
            write_files: AiChoice::Ask,
            run_programs: AiChoice::Ask,
        }
    }
}

impl AiLevels {
    pub fn get(&self, level: AiLevel) -> AiChoice {
        match level {
            AiLevel::ReadOnly => self.read_only,
            AiLevel::EditMap => self.edit_map,
            AiLevel::Compile => self.compile,
            AiLevel::WriteFiles => self.write_files,
            AiLevel::RunPrograms => self.run_programs,
        }
    }

    pub fn get_mut(&mut self, level: AiLevel) -> &mut AiChoice {
        match level {
            AiLevel::ReadOnly => &mut self.read_only,
            AiLevel::EditMap => &mut self.edit_map,
            AiLevel::Compile => &mut self.compile,
            AiLevel::WriteFiles => &mut self.write_files,
            AiLevel::RunPrograms => &mut self.run_programs,
        }
    }
}

/// CSEET: seconds an AI call waits for the user's answer before it gives up.
pub const DEFAULT_PROMPT_TIMEOUT_SECS: u32 = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacySettings {
    /// Turns off every network feature: MCP, Team Mapping, update checks,
    /// Workshop and Discord. Overrides every other choice.
    pub offline_only: bool,
    /// Team Mapping Direct mode listens on every interface instead of 127.0.0.1.
    pub allow_lan_collab: bool,
    /// How AI tool calls are approved (Settings value; a session can override it).
    pub ai_mode: AiMode,
    pub ai_levels: AiLevels,
    /// Extra folders AI tools may write to, besides the map folder, the game
    /// folders and the Hammer Pro data folders.
    pub ai_extra_roots: Vec<PathBuf>,
    /// CSEET: in Auto mode, tools that only read a file (open_map) may open
    /// files outside the allowed folders without the folder prompt. Off by
    /// default; writes always prompt.
    pub ai_auto_read_outside: bool,
    /// CSEET: network (UNC) paths are prompted instead of refused.
    pub ai_allow_unc: bool,
    /// CSEET: how long an AI call waits for the approval dialog (10 to 600 s).
    pub ai_prompt_timeout_secs: u32,
}

impl Default for PrivacySettings {
    fn default() -> Self {
        Self {
            offline_only: false,
            allow_lan_collab: false,
            ai_mode: AiMode::default(),
            ai_levels: AiLevels::default(),
            ai_extra_roots: Vec::new(),
            ai_auto_read_outside: false,
            ai_allow_unc: false,
            ai_prompt_timeout_secs: DEFAULT_PROMPT_TIMEOUT_SECS,
        }
    }
}

impl PrivacySettings {
    /// The approval timeout, clamped to 10..=600 seconds.
    pub fn prompt_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(u64::from(self.ai_prompt_timeout_secs.clamp(10, 600)))
    }

    /// What a call at `level` needs under `mode`.
    pub fn decide(&self, mode: AiMode, level: AiLevel) -> AiChoice {
        match mode {
            AiMode::Auto => AiChoice::Allow,
            AiMode::Ask if level == AiLevel::ReadOnly => AiChoice::Allow,
            AiMode::Ask => match self.ai_levels.get(level) {
                AiChoice::Deny => AiChoice::Deny,
                _ => AiChoice::Ask,
            },
            AiMode::Levels => self.ai_levels.get(level),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_allow_editing_and_compiling_and_ask_for_the_rest() {
        let s = PrivacySettings::default();
        assert!(!s.offline_only && !s.allow_lan_collab);
        assert!(!s.ai_auto_read_outside && !s.ai_allow_unc, "folder widening is opt-in");
        assert_eq!(s.prompt_timeout().as_secs(), 50);
        assert_eq!(s.ai_mode, AiMode::Levels);
        let m = AiMode::Levels;
        assert_eq!(s.decide(m, AiLevel::ReadOnly), AiChoice::Allow);
        assert_eq!(s.decide(m, AiLevel::EditMap), AiChoice::Allow);
        assert_eq!(s.decide(m, AiLevel::Compile), AiChoice::Allow);
        assert_eq!(s.decide(m, AiLevel::WriteFiles), AiChoice::Ask);
        assert_eq!(s.decide(m, AiLevel::RunPrograms), AiChoice::Ask);
    }

    #[test]
    fn ask_mode_asks_beyond_reading_and_auto_allows_everything() {
        let mut s = PrivacySettings::default();
        for l in AiLevel::ALL {
            let ask = s.decide(AiMode::Ask, l);
            assert_eq!(ask, if l == AiLevel::ReadOnly { AiChoice::Allow } else { AiChoice::Ask });
            assert_eq!(s.decide(AiMode::Auto, l), AiChoice::Allow);
        }
        s.ai_levels.run_programs = AiChoice::Deny;
        assert_eq!(s.decide(AiMode::Ask, AiLevel::RunPrograms), AiChoice::Deny);
    }

    #[test]
    fn round_trips_and_old_files_get_defaults() {
        let mut s = PrivacySettings::default();
        s.offline_only = true;
        s.ai_mode = AiMode::Auto;
        s.ai_levels.compile = AiChoice::Deny;
        let text = toml::to_string(&s).unwrap();
        assert_eq!(toml::from_str::<PrivacySettings>(&text).unwrap(), s);
        assert_eq!(toml::from_str::<PrivacySettings>("").unwrap(), PrivacySettings::default());
    }
}
