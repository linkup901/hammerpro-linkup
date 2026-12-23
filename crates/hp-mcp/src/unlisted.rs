//! CSEET: tool names that stay callable but are left out of `tools/list` (retired names kept as aliases, and
//! tools hidden behind a better one). The editor sets the list once; both hosts (the in-app server and the
//! `--mcp` bridge) filter their listing with [`is_unlisted`] and keep accepting calls.

use std::sync::OnceLock;

static UNLISTED: OnceLock<Vec<&'static str>> = OnceLock::new();

/// Sets the names once per process; later calls are ignored.
pub fn set(names: Vec<&'static str>) {
    let _ = UNLISTED.set(names);
}

pub fn is_unlisted(name: &str) -> bool {
    UNLISTED.get().is_some_and(|l| l.iter().any(|n| *n == name))
}

#[cfg(test)]
mod tests {
    #[test]
    fn nothing_is_unlisted_until_the_editor_says_so() {
        assert!(!super::is_unlisted("create_brush"));
    }
}