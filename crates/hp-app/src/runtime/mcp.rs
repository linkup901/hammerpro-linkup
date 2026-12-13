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
    /// CSEET: the AI app as it names itself (clientInfo), e.g. "Codex".
    pub client: String,
    /// CSEET: set when the call waits only because a path is outside the
    /// allowed folders: the dialog then asks about the folder.
    pub folder: Option<FolderAsk>,
}

/// CSEET: a path outside the allowed folders that the user is asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderAsk {
    /// read, open, write or create
    pub verb: String,
    /// The full paths from the call.
    pub paths: Vec<std::path::PathBuf>,
    /// The folders "Always allow this folder" adds (a file's parent).
    pub folders: Vec<std::path::PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiAnswer {
    Allow,
    AllowLevelForSession,
    /// CSEET: adds the folders of a [`FolderAsk`] to Settings > Privacy and
    /// network > extra folders, then runs the call.
    AllowFolderAlways,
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
