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

In every mode, Auto included, a tool that writes may only use paths inside: the folder of the open map, the game folders (`game_dirs`, the Garry's Mod folder, extra game folders, the map folder setting), the Hammer Pro settings, cache and autosave folders, and the extra folders listed on the page. Paths with `..` and network (UNC) paths are refused.

## Recent AI actions

Every AI call (allowed, asked, denied, refused, failed) is logged with the time, tool, level, outcome and arguments (passwords, tokens and invitations are hidden) to `%APPDATA%\HammerPro\logs\ai-actions.log` (one JSON object per line). **Recent AI actions** on the page (or a click on the AI Auto badge) shows the latest 200 of this session.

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