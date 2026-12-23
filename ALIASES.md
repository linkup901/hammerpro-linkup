# MCP tool aliases (CSEET)

CSEET never breaks a tool name an AI app or a script may already use. When two tools are merged, the old
name stays callable. The tables are in `crates/hammerpro/src/dispatch/mcp/aliases.rs`.

## RETIRED: an old name that runs another tool

```rust
Retired { old: "drop_to_ground", new: "smart_ground", defaults: r#"{"mode":"flat","visgroup":false}"#, result_keys: &[("lowered", "flat_lowered")] },
```

- `old`: the retired name. Delete its spec and its function; it must NOT stay in a `DOMAIN`.
- `new`: the tool that runs instead. Aliases do not chain.
- `defaults`: a JSON object. The caller's arguments are laid over it (the caller wins).
- `result_keys`: `(old_key, new_key)` pairs. When the answer is a JSON object, `new_key` is copied to `old_key`
  so callers reading the old key keep working. Use `&[]` when the answer did not change.
- A JSON answer gains `"renamed_to": "<new>"`. Errors and non-JSON answers pass through unchanged.
- The retired name borrows the target's kind and argument schema, so AI permissions, Offline only and the
  folder prompts treat it exactly as the target.

## HIDDEN: a tool that still works but is no longer advertised

```rust
"list_used_models",
```

The tool keeps its spec, its function and its tests. It only disappears from `tools/list`, from
`get_capabilities` and from `docs/MCP.md`.

## Rules

- Append rows at the END of a table, one per line (other branches append too).
- If the old tool had behaviour an alias cannot express (for example an argument the target lacks), keep it
  as a real tool that forwards in code and put it in `HIDDEN` instead.
- After a change: `HP_UPDATE_MCP_DOCS=1 cargo test -p hammerpro docs_list_every_tool` regenerates
  `docs/MCP.md`, and `cargo test -p hammerpro aliases` checks that every retired or hidden name still resolves.
- Action ids (menu commands, `run_action`, key bindings) have their own table:
  `crates/hp-app/src/actions/retired.rs`.

## How it is wired (thin hooks)

- `tools.rs` `run`: one line, `aliases::run_retired`.
- `mcp.rs`: the in-app server and the `--mcp` bridge take `aliases::callable_definitions()` /
  `callable_specs()` (real tools plus a stub per retired name).
- `hp-mcp/src/unlisted.rs`: the names the two hosts leave out of `tools/list` (set by `callable_specs`).
- `netsec.rs` `level_of` and `gate_with`: the name is made canonical first.
- `tools_help.rs` `catalog`: hidden tools are filtered out of the help and the docs.