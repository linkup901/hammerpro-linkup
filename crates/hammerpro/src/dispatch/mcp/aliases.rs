//! CSEET: retired and hidden MCP tool names. See ALIASES.md at the repository root.
//!
//! - [`RETIRED`]: an old tool name that now runs another tool. The call is forwarded with the row's default
//!   arguments under the caller's own (the caller wins), and a JSON answer gains `"renamed_to"`. A retired name
//!   has no spec of its own: it borrows the target's (kind, schema), so permissions are those of the target.
//! - [`HIDDEN`]: a tool that still exists and still answers, but is left out of `tools/list`, of
//!   `get_capabilities` and of `docs/MCP.md`, because another tool does the same and more.
//!
//! Add rows at the END of a table, one per line, so branches merge cleanly.

use hp_app::AppState;
use hp_mcp::protocol::ToolResult;
use hp_mcp::tools::ToolSpec;
use serde_json::Value;

use super::tools::Outcome;

pub(crate) struct Retired {
    pub old: &'static str,
    pub new: &'static str,
    /// A JSON object of default arguments; the caller's arguments override them.
    pub defaults: &'static str,
    /// Answer keys the old tool had: `(old_key, new_key)` copies `new_key` of the answer to `old_key`.
    pub result_keys: &'static [(&'static str, &'static str)],
}

pub(crate) const RETIRED: &[Retired] = &[
    Retired { old: "drop_to_ground", new: "smart_ground", defaults: r#"{"mode":"flat","visgroup":false}"#, result_keys: &[("lowered", "flat_lowered"), ("lifted", "flat_lifted")] },
];

pub(crate) const HIDDEN: &[&str] = &[
    "list_used_models",
    "show_workshop",
];

pub(crate) fn retired(name: &str) -> Option<&'static Retired> {
    RETIRED.iter().find(|r| r.old == name)
}

/// The tool that really runs for `name` (itself unless it is retired).
pub(crate) fn canonical(name: &str) -> &str {
    retired(name).map_or(name, |r| r.new)
}

/// False for retired and hidden names: they are not shown in lists and documents.
pub(crate) fn listed(name: &str) -> bool {
    retired(name).is_none() && !HIDDEN.contains(&name)
}

fn unlisted_names() -> Vec<&'static str> {
    RETIRED.iter().map(|r| r.old).chain(HIDDEN.iter().copied()).collect()
}

/// Every name a client may call: the real tools plus a stub per retired name (the target's spec under the old
/// name). Also tells the MCP hosts which of them not to list.
pub(crate) fn callable_specs() -> Vec<ToolSpec> {
    hp_mcp::unlisted::set(unlisted_names());
    let mut out: Vec<ToolSpec> = super::tools::all_specs().copied().collect();
    for r in RETIRED {
        if let Some(target) = super::tools::all_specs().find(|s| s.name == r.new) {
            out.push(ToolSpec { name: r.old, ..*target });
        }
    }
    out
}

pub(crate) fn callable_definitions() -> Vec<Value> {
    callable_specs().iter().map(ToolSpec::definition).collect()
}

fn merged(defaults: &str, args: &Value) -> Value {
    let mut out = serde_json::from_str::<Value>(defaults).ok().filter(Value::is_object).unwrap_or_else(|| serde_json::json!({}));
    if let (Some(o), Some(a)) = (out.as_object_mut(), args.as_object()) {
        for (k, v) in a {
            o.insert(k.clone(), v.clone());
        }
    }
    out
}

fn renamed(r: &Retired, result: ToolResult) -> ToolResult {
    if result.is_error {
        return result;
    }
    let Some(Value::Object(mut o)) = result.structured.clone() else { return result };
    for (old_key, new_key) in r.result_keys {
        if !o.contains_key(*old_key)
            && let Some(v) = o.get(*new_key).cloned()
        {
            o.insert((*old_key).to_owned(), v);
        }
    }
    o.entry("renamed_to").or_insert_with(|| Value::String(r.new.to_owned()));
    ToolResult::json(Value::Object(o))
}

/// The hook of `tools::run`: a retired name runs its target. `None`: not retired, run as usual.
pub(crate) fn run_retired(state: &mut AppState, name: &str, args: &Value) -> Option<Outcome> {
    let r = retired(name)?;
    Some(match super::tools::run(state, r.new, &merged(r.defaults, args)) {
        Outcome::Done(result) => Outcome::Done(renamed(r, result)),
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_retired_or_hidden_name_still_resolves() {
        let real: Vec<&str> = super::super::tools::all_specs().map(|s| s.name).collect();
        for r in RETIRED {
            assert!(!real.contains(&r.old), "{}: a retired name must not keep its own spec", r.old);
            assert!(real.contains(&r.new), "{} points at the unknown tool {}", r.old, r.new);
            assert!(retired(r.new).is_none(), "{} -> {}: aliases do not chain", r.old, r.new);
            let d: Value = serde_json::from_str(r.defaults).unwrap_or_else(|e| panic!("{}: defaults: {e}", r.old));
            assert!(d.is_object(), "{}: defaults must be a JSON object", r.old);
        }
        for h in HIDDEN {
            assert!(real.contains(h), "hidden tool {h} does not exist");
        }
        let callable = callable_specs();
        for n in unlisted_names() {
            assert!(callable.iter().any(|s| s.name == n), "{n} is not callable");
            assert!(!listed(n));
            assert!(hp_mcp::unlisted::is_unlisted(n), "{n} would be listed by the MCP hosts");
        }
        let mut names: Vec<&str> = callable.iter().map(|s| s.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len(), "a name is callable twice");
        assert!(listed("create_brush") && canonical("create_brush") == "create_brush");
    }

    #[test]
    fn defaults_go_under_the_callers_arguments_and_answers_say_the_new_name() {
        assert_eq!(merged(r#"{"mode":"flat","visgroup":false}"#, &json!({ "mode": "lean", "ids": [1] })), json!({ "mode": "lean", "visgroup": false, "ids": [1] }));
        assert_eq!(merged("", &json!({ "a": 1 })), json!({ "a": 1 }));
        let r = Retired { old: "old_tool", new: "new_tool", defaults: "{}", result_keys: &[("lowered", "flat_lowered")] };
        let out = renamed(&r, ToolResult::json(json!({ "flat_lowered": 3 })));
        assert_eq!(out.structured, Some(json!({ "flat_lowered": 3, "lowered": 3, "renamed_to": "new_tool" })));
        assert!(renamed(&r, ToolResult::error("no")).is_error);
        let text = renamed(&r, ToolResult::text("plain"));
        assert_eq!(text.first_text(), "plain");
    }
}