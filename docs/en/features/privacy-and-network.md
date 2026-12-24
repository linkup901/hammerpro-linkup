[Documentation](../README.md) > Features > Privacy and network

# Privacy and network

**Settings > Privacy and network** (CSEET) gathers everything that lets Hammer Pro talk to other programs or the internet, and the permissions AI apps get through MCP. Settings are stored as `[privacy]` in settings.toml. AI apps cannot change this section (`set_setting` treats it as read-only).

## Offline only

One switch, also offered on the first page of the first-run setup. When it is on:

| Feature | With Offline only |
| --- | --- |
| MCP server and AI tools | The server stops and cannot start; every AI tool call is refused; the MCP menu, the Team Mapping menu and the AI menu entries are hidden. |
| Team Mapping | Hosting and joining are refused; a running session ends at once. |
| Update checks | No check at startup; **Check now** reports that Offline only is on. |
| Workshop publishing | gmpublish is not started. |
| Discord Rich Presence | The presence is cleared and not sent. |
| Game server query (sniffer) | Refused. |

For one run only, start Hammer Pro with `--offline` (with `--no-save-settings` the choice is not saved). An **Offline** badge shows in the status bar and in place of the MCP pill. Hammer Pro has no telemetry and no crash upload: crash reports stay on disk.

It is enforced in one place: the `hp-net` crate holds a process-wide switch, and every network entry point calls `hp_net::guard(...)` before it opens a socket. A test (`crates/hp-net/tests/guard_coverage.rs`) scans the sources and fails when a file uses a network primitive (TCP, UDP, QUIC endpoints, WinHTTP, Discord IPC, HTTP client crates) without the guard.

## Team Mapping from other computers

**Allow Team Mapping Direct mode from other computers** (key `allow_lan_collab`, default **off**). Off: a Direct mode host listens on `127.0.0.1` only, so only this computer, or an SSH/VPN tunnel to it, can join. On: it listens on every interface (`0.0.0.0`), as upstream Hammer Pro does. The session password and the end-to-end QUIC encryption protect the session either way. Relay mode does not listen on any local port.

## AI permissions

Every MCP tool has a level:

| Level | Examples |
| --- | --- |
| Read only | `get_map_info`, `list_entities`, `screenshot_view` |
| Edit the map | `create_brush`, `set_keyvalue`, `save_map` (undoable map changes and saving the map) |
| Compile | `compile_map`, `bake_lighting`, `check_leaks`, `nav_mesh` |
| Write files | `export_obj`, `edit_material`, `set_setting`, `create_prefab` |
| Run programs and network | `launch_game`, `send_to_blender`, `ui_click`, `run_action`, `team_mapping_host`, `check_for_updates` |

UI automation tools (`ui_click`, `ui_type`...) are in the last level because they can press any button of the editor.

Three modes, chosen in Settings (saved) or **for this session only**:

| Mode | What happens |
| --- | --- |
| **Ask** | Read-only calls run; anything else asks first. |
| **Per-tool levels** (default) | Each level is **Allow**, **Ask** or **Deny**. Default: read, edit the map and compile are allowed; write files and run programs ask. |
| **Auto** | Every tool runs without asking. An **AI Auto** badge shows in the status bar while it is on. |

A call that asks shows a dialog: **Allow once**, **Allow (level) for this session** or **Deny**. Offline only overrides every mode.

### Allowed folders

In every mode, Auto included, a tool that writes (or opens a map) may use paths inside: the folder of the open map, the game folders (`game_dirs`, the Garry's Mod folder, extra game folders, the map folder setting), the Hammer Pro settings, cache and autosave folders, and the extra folders listed on the page.

### Folder prompt

A call whose only problem is a path outside those folders is not refused: Hammer Pro asks, on the same approval dialog, **"Codex wants to open C:\new folder\a.vmf."** (the AI app's own name, then open, read, write or create, then the full path). The choices are:

| Choice | What happens |
| --- | --- |
| **Allow once** | This call runs (it also counts as the answer to a level that would ask). The next call to that folder asks again. |
| **Always allow this folder** | The folder (a file's parent folder) is added to the extra folders on this page, then the call runs. |
| **Deny** | The AI app gets "denied by the user". |

Opening or creating a map in a new folder is a normal folder prompt. Only a click adds a folder: AI apps cannot change any `privacy.*` setting, and cannot write the settings file.

**Auto mode still asks about folders.** It never widens folder access silently. The opt-in **Auto mode may open files outside allowed folders (read only)** (key `ai_auto_read_outside`, default off) lets Auto open (read) maps outside the folders without the prompt; writes always ask.

**Approval prompt timeout** (key `ai_prompt_timeout_secs`, default 50 s, 10 to 600): a call that waits longer on any approval prompt (folder or level) gets "still waiting for the user's approval", nothing is done and the prompt closes, so AI apps never hang (Codex stops waiting on a tool after 60 s by default). Call again after telling the user.

### Always refused

These stay hard refusals, with no prompt, in every mode:

- paths with `..`, device paths (`\\?\`, `\\.\`) and drive-relative paths (`C:file`);
- network (UNC) paths, unless **Ask about network paths instead of refusing them** (key `ai_allow_unc`, default off) is on, then they ask;
- system and credential places, even inside an allowed folder: the Windows folder, writes in Program Files and ProgramData (except inside a game folder), `%USERPROFILE%\.ssh`, `.gnupg`, `.aws`, `.azure`, `.kube`, `.docker`, `.git-credentials`, `.netrc`, `.config\gh`, Windows credential stores, web browser profiles (Chrome, Edge, Brave, Vivaldi, Chromium, Firefox, Opera), AI app configuration (`.claude`, `.claude.json`, `.codex`, `.cursor`, `.gemini`, `.continue`, `%APPDATA%\Claude`, VS Code and Cursor user settings), Hammer Pro's settings file and the AI actions log, and the MCP instance records;
- a level set to **Deny** (no folder prompt is shown for it);
- everything while Offline only is on.

## Changed outside Hammer Pro

Hammer Pro remembers the privacy and AI permission settings you last set or confirmed in a window (and whether the MCP server starts with Hammer Pro). When the settings file says something else at start-up, because it was edited by hand or by another program, a dialog lists each setting as "was X, is now Y" with two buttons: **Keep the new values** and **Put the old values back**. It has no "never show again" and shows in Quiet mode too. AI apps cannot answer it, cannot write the record behind it and can only read that it is waiting (`get_ai_permissions`, `changed_outside_settings_ui`).

This is a tripwire, not a lock: a program that can change both the settings file and that record can hide a change. Details: [Privacy settings changed outside Hammer Pro](../reference/settings.md#privacy-settings-changed-outside-hammer-pro).

## Recent AI actions

Every AI call (allowed, asked, folder prompt, folder allowed once, folder always allowed, denied, timed out, refused, failed) is logged with the time, tool, level, outcome and arguments (passwords, tokens and invitations are hidden) to `%APPDATA%\HammerPro\logs\ai-actions.log` (one JSON object per line). **Recent AI actions** on the page (or a click on the AI Auto badge) shows the latest 200 of this session.

## Network endpoints of Hammer Pro

| Endpoint | When | Default | Listens on / connects to |
| --- | --- | --- | --- |
| MCP server | Switched on in the MCP menu or `start_with_app` | off | TCP `127.0.0.1:<random>`; first message must be a 256-bit token stored in the per-user instance record |
| `--mcp` bridge | Started by an AI app | n/a | stdio, then TCP to `127.0.0.1` with the token |
| Team Mapping, Relay mode | Host or join | off | outgoing QUIC to n0 relay servers; password-authenticated, end-to-end encrypted |
| Team Mapping, Direct mode | Host or join | off | UDP (QUIC) `127.0.0.1:<port>` (or `0.0.0.0` with the LAN option) |
| Update check | At startup (`check_on_startup`) and **Check now** | on | HTTPS GET `api.github.com/repos/oracleidt/hammerpro/releases/latest` via WinHTTP |
| Update download | **Install** in the update dialog | user action | HTTPS GitHub hosts only; SHA-256 from the GitHub release digest checked when published |
| Workshop publish | **Publish** in the release window | user action | gmpublish.exe (Steam) |
| Discord presence | While Discord runs | on | local named pipe `\\.\pipe\discord-ipc-N` (Discord sends it online) |
| Game server query | Sniffer | user action | UDP A2S_INFO to the chosen server |
| Links (docs, issues, releases) | When clicked | n/a | opened in the web browser |