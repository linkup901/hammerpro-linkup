#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpClientRow {
    pub id: &'static str,
    pub label: &'static str,
    pub status: Option<String>,
    pub ok: bool,
    pub present: bool,
}

#[derive(Debug, Default)]
pub struct McpRuntime {
    pub running: bool,
    pub port: Option<u16>,
    pub clients: usize,
    pub calls: u64,
    pub last_tool: Option<String>,
    pub error: Option<String>,
    pub tools: Vec<(String, String)>,
    pub show_window: bool,
    pub install_running: bool,
    pub install_rows: Vec<McpClientRow>,
    /// CSEET: AI permission mode for this session only (None = the Settings value).
    pub session_mode: Option<crate::settings::AiMode>,
    /// CSEET: AI calls waiting for the user to allow or deny them.
    pub pending: Vec<PendingAiCall>,
    /// CSEET: answers from the approval dialog, read by the MCP package.
    pub answers: Vec<(u64, AiAnswer)>,
    /// CSEET: levels allowed for the rest of this session from the dialog.
    pub session_allowed: Vec<crate::settings::AiLevel>,
    /// CSEET: the latest AI actions, newest last (also written to the log file).
    pub recent: std::collections::VecDeque<AiActionEntry>,
    pub show_actions: bool,
    pub actions_log: Option<std::path::PathBuf>,
}

impl McpRuntime {
    /// The mode in force: the session override, else the Settings value.
    pub fn mode(&self, settings: &crate::settings::PrivacySettings) -> crate::settings::AiMode {
        self.session_mode.unwrap_or(settings.ai_mode)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAiCall {
    pub id: u64,
    pub tool: String,
    pub level: crate::settings::AiLevel,
    pub arguments: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiAnswer {
    Allow,
    AllowLevelForSession,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiActionEntry {
    /// Seconds since the Unix epoch.
    pub time: u64,
    pub tool: String,
    pub level: crate::settings::AiLevel,
    /// allowed, asked+allowed, denied, blocked (path), offline, error, ok
    pub outcome: String,
    pub detail: String,
}
