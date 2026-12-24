//! CSEET: AI calls waiting on the approval dialog: the level prompt ("Allow
//! once / Allow this level for the session / Deny") and the folder prompt
//! ("<app> wants to open <path>": Allow once / Always allow this folder /
//! Deny). Every call waits at most Settings > Privacy and network > approval
//! timeout, so AI apps never hang. Only the user's click (an answer in
//! `runtime.mcp.answers`, written by the dialog) can allow a folder.

use std::path::PathBuf;
use std::time::Instant;

use hp_app::AppState;
use hp_app::runtime::{AiAnswer, FolderAsk, PendingAiCall};
use hp_app::settings::AiLevel;
use hp_mcp::protocol::ToolResult;
use hp_mcp::server::ToolRequest;

use super::netsec::{self, Gate};

/// How an admitted call runs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Go {
    Run(&'static str),
    Stage,
}

pub(crate) struct Waiting {
    pub(crate) id: u64,
    pub(crate) level: AiLevel,
    pub(crate) request: ToolRequest,
    pub(crate) asked: Instant,
    pub(crate) folder: Option<FolderAsk>,
}

#[derive(Default)]
pub(crate) struct Approvals {
    pub(crate) waiting: Vec<Waiting>,
    next: u64,
}

pub(crate) type Admitted = (ToolRequest, AiLevel, Go);

fn folder_text(client: &str, ask: &FolderAsk) -> String {
    let paths: Vec<String> = ask.paths.iter().map(|p| p.display().to_string()).collect();
    format!("{client} wants to {} {}", ask.verb, paths.join(", "))
}

impl Approvals {

    /// Gates a new call. Some = run it now; None = refused (answered) or waiting.
    pub(crate) fn admit(&mut self, state: &mut AppState, request: ToolRequest) -> Option<Admitted> {
        self.admit_with(state, request, &[], false)
    }

    /// `granted`: folders the user allowed once for this call. `approved`:
    /// the user already allowed this very call on the folder prompt, so a
    /// level "Ask" does not ask a second time.
    fn admit_with(
        &mut self,
        state: &mut AppState,
        request: ToolRequest,
        granted: &[PathBuf],
        approved: bool,
    ) -> Option<Admitted> {
        let name = request.name.clone();
        let (level, gate) = netsec::gate_with(state, &name, &request.arguments, granted);
        match gate {
            Gate::Refuse(why) => {
                netsec::record(state, &name, level, "refused", &why);
                request.respond(ToolResult::error(format!("{name}: {why}")));
                None
            }
            Gate::Run => Some((request, level, Go::Run(if approved { "allowed by user" } else { "allowed" }))),
            Gate::Ask if approved => Some((request, level, Go::Run("allowed by user"))),
            Gate::Stage => Some((request, level, Go::Stage)),
            Gate::Ask => {
                self.push(state, request, level, None);
                None
            }
            Gate::AskFolder(ask) => {
                self.push(state, request, level, Some(ask));
                None
            }
        }
    }

    fn push(&mut self, state: &mut AppState, request: ToolRequest, level: AiLevel, folder: Option<FolderAsk>) {
        self.next += 1;
        let id = self.next;
        let name = request.name.clone();
        let client = netsec::client_label(request.client.as_deref());
        let arguments = netsec::args_text(&request.arguments);
        match &folder {
            Some(ask) => netsec::record(state, &name, level, "folder prompt", &folder_text(&client, ask)),
            None => netsec::record(state, &name, level, "asked", &arguments),
        }
        state.runtime.mcp.pending.push(PendingAiCall { id, tool: name, level, arguments, client, folder: folder.clone() });
        self.waiting.push(Waiting { id, level, request, asked: Instant::now(), folder });
    }

    /// Reads the dialog's answers. Returns the calls to run now.
    pub(crate) fn answers(&mut self, state: &mut AppState) -> Vec<Admitted> {
        let answers = std::mem::take(&mut state.runtime.mcp.answers);
        let mut run = Vec::new();
        for (id, answer) in answers {
            let Some(pos) = self.waiting.iter().position(|w| w.id == id) else { continue };
            let w = self.waiting.remove(pos);
            state.runtime.mcp.pending.retain(|p| p.id != id);
            let name = w.request.name.clone();
            match (answer, w.folder) {
                (AiAnswer::Deny, folder) => {
                    let what = folder.as_ref().map(|a| folder_text("the AI app", a)).unwrap_or_default();
                    netsec::record(state, &name, w.level, "denied by user", &what);
                    let text = match folder {
                        Some(a) => format!(
                            "{name}: denied by the user: Hammer Pro asked whether to allow {} and the user said no. Do not retry with the same path unless the user asks you to.",
                            a.paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
                        ),
                        None => format!("{name}: denied by the user (they clicked Deny on the approval prompt)"),
                    };
                    w.request.respond(ToolResult::error(text));
                }
                (AiAnswer::AllowFolderAlways, Some(ask)) => {
                    let seen_before = hp_app::settings_sync::privacy_seen::watched(&state.settings); // CSEET
                    let roots = &mut state.settings.privacy.ai_extra_roots;
                    for f in &ask.folders {
                        if !netsec::inside(f, roots) {
                            roots.push(f.clone());
                        }
                    }
                    state.settings_dirty = true;
                    // CSEET: the user's own click on the dialog, recorded as their choice for the privacy
                    // tripwire (dropped there while an AI app drives the window).
                    state.runtime.settings_sync.seen.user_edit(&seen_before, &state.settings);
                    let added: Vec<String> = ask.folders.iter().map(|p| p.display().to_string()).collect();
                    netsec::record(state, &name, w.level, "folder always allowed by user", &added.join(", "));
                    run.extend(self.admit_with(state, w.request, &[], true));
                }
                (_, Some(ask)) => {
                    let paths: Vec<String> = ask.paths.iter().map(|p| p.display().to_string()).collect();
                    netsec::record(state, &name, w.level, "folder allowed once by user", &paths.join(", "));
                    run.extend(self.admit_with(state, w.request, &ask.folders, true));
                }
                (AiAnswer::AllowLevelForSession, None) => {
                    if !state.runtime.mcp.session_allowed.contains(&w.level) {
                        state.runtime.mcp.session_allowed.push(w.level);
                    }
                    run.push((w.request, w.level, Go::Run("allowed by user")));
                }
                (_, None) => run.push((w.request, w.level, Go::Run("allowed by user"))),
            }
        }
        run
    }

    /// Answers the calls that waited longer than the approval timeout.
    pub(crate) fn expire(&mut self, state: &mut AppState, now: Instant) {
        let timeout = state.settings.privacy.prompt_timeout();
        let mut i = 0;
        while i < self.waiting.len() {
            if now.duration_since(self.waiting[i].asked) < timeout {
                i += 1;
                continue;
            }
            let w = self.waiting.remove(i);
            state.runtime.mcp.pending.retain(|p| p.id != w.id);
            let secs = timeout.as_secs();
            netsec::record(state, &w.request.name, w.level, "timed out", &format!("no answer within {secs} s"));
            let name = w.request.name.clone();
            w.request.respond(ToolResult::error(format!(
                "{name}: still waiting for the user's approval after {secs} s, so nothing was done and the prompt \
                 was closed. Tell the user that Hammer Pro shows an approval prompt, then call again."
            )));
        }
    }

    /// When the next call times out.
    pub(crate) fn next_deadline(&self, state: &AppState) -> Option<Instant> {
        let timeout = state.settings.privacy.prompt_timeout();
        self.waiting.iter().map(|w| w.asked + timeout).min()
    }

    /// Answers every waiting call (the MCP server stopped).
    pub(crate) fn drop_all(&mut self, state: &mut AppState, why: &str) {
        for w in std::mem::take(&mut self.waiting) {
            netsec::record(state, &w.request.name, w.level, "dropped", why);
            let name = w.request.name.clone();
            w.request.respond(ToolResult::error(format!("{name}: {why}")));
        }
        state.runtime.mcp.pending.clear();
    }
}