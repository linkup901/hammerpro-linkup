//! CSEET: the extension point of the compile log knowledge. `knowledge.rs` (upstream) stays the one rule
//! table from a compiler message to a code, an explanation and a fix. This file adds, without touching that
//! table:
//!
//! - `ALIASES`: other wordings of a message upstream already knows (older or third party tools). They give
//!   upstream's own entry.
//! - `EXTRA`: messages upstream has no entry for. Both are seen by `knowledge::explain`, so the compile
//!   window, `get_compile_log` and `compile_log_report` explain them alike.
//! - `classify`: what the compile log report needs on top: a severity for each finding, the lines known to be
//!   harmless, and the catch-all findings (an `Error!` line nothing explains, a warning...) that would be noise
//!   in the compile window. It also gives the code the report used before it read upstream's table.

use crate::knowledge::{self, Fix, Knowledge};
use crate::log::{Severity, parse_log_line};

/// Another wording of a message `knowledge.rs` knows: (words, a line upstream's table matches).
const ALIASES: &[(&str, &str)] = &[
    ("*** leaked ***", "**** leaked ****"),
    ("map has a leak", "**** leaked ****"),
    ("leak detected", "**** leaked ****"),
    ("map leaked", "**** leaked ****"),
    ("can't load model", "error loading studio model"),
    ("couldn't load model", "error loading studio model"),
    ("model not found", "error loading studio model"),
    (".mdl not found", "error loading studio model"),
    ("couldn't find material", "material not found"),
    (".vmt not found", "material not found"),
    ("missing material", "material not found"),
];

struct Extra {
    any: &'static [&'static str],
    knowledge: Knowledge,
    severity: Severity,
}

/// Messages with no entry in upstream's table.
const EXTRA: &[Extra] = &[Extra {
    any: &["too many light styles", "too many lightstyles"],
    knowledge: Knowledge {
        code: "light_styles",
        english: "More than 4 light styles reach one face: the styles over the limit are dropped there, so a switchable or flickering light does not light that face. Give lights that switch together the same name, remove the name or style of lights that never change, or move one of them away.",
        fix: Fix::OpenProblems,
    },
    severity: Severity::Warning,
}];

/// The codes of `EXTRA` (upstream's `knowledge::codes` lists only upstream's own, which are translated).
pub fn codes() -> Vec<&'static str> {
    EXTRA.iter().map(|e| e.knowledge.code).collect()
}

fn extra_rule(lower: &str) -> Option<&'static Extra> {
    EXTRA.iter().find(|e| e.any.iter().any(|w| lower.contains(w)))
}

fn alias(lower: &str) -> Option<&'static str> {
    ALIASES.iter().find(|(w, _)| lower.contains(w)).map(|(_, canonical)| *canonical)
}

/// Called by `knowledge::explain` when upstream's table has no entry for the line (lower case).
pub(crate) fn extra(
    lower: &str,
    upstream: impl Fn(&str) -> Option<&'static Knowledge>,
) -> Option<&'static Knowledge> {
    alias(lower).and_then(upstream).or_else(|| extra_rule(lower).map(|e| &e.knowledge))
}

/// Lines that look like problems but are not.
const HARMLESS: &[&str] = &[
    "loaded alpha texture",
    "0 errors",
    "no errors",
    "error log",
    "-noerror",
    "failed=0",
    "0 warnings",
    "degenerate faces",
    "triangles in bvh",
];

struct Fallback {
    code: &'static str,
    severity: Severity,
    any: &'static [&'static str],
    advice: &'static str,
}

/// Findings of the compile log report only, tried in this order after the shared table: broad words that
/// would explain too many lines of the compile window.
const FALLBACK: &[Fallback] = &[
    Fallback { code: "limit_overflow", severity: Severity::Error, any: &["exceeded max", "too many ", "overflow"], advice: "An engine limit was hit; the line names which one." },
    Fallback { code: "broken_brush", severity: Severity::Warning, any: &["coplanar", "invalid solid", "brush with no sides", "degenerate"], advice: "Broken brush geometry: run Check for problems and fix or delete it." },
    Fallback { code: "overlay", severity: Severity::Warning, any: &["overlay"], advice: "An overlay is off its faces or uses too many faces: re-place it." },
    Fallback { code: "displacement", severity: Severity::Warning, any: &["displacement", " disp "], advice: "Displacement problem (bad sewing or power): check it." },
    Fallback { code: "missing_file", severity: Severity::Warning, any: &["file not found", "not found in pak", "couldn't find"], advice: "A referenced file is missing and was not packed." },
    Fallback { code: "error_line", severity: Severity::Error, any: &["error!", "error:", "fatal", " failed", "**** error"], advice: "The tool reported an error; read the line." },
    Fallback { code: "warning_line", severity: Severity::Warning, any: &["warning"], advice: "The tool reported a warning; read the line." },
];
const NEAR_LIMIT_ADVICE: &str = "An engine limit is close to full: the map still compiles, but little room is left. Reduce what the line names before adding more.";

/// What the compile log report says about one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub code: &'static str,
    pub severity: Severity,
    pub advice: &'static str,
    /// What to do about it, for the lines the shared table explains.
    pub fix: Option<Fix>,
    /// The code `compile_log_report` gave this line before it used the shared table, when it differs.
    pub also: Option<&'static str>,
}

/// The code the report used for an upstream code before the tables were joined.
fn legacy_code(code: &'static str) -> Option<&'static str> {
    let old = match code {
        "leak_entity" | "areaportal_leak" => "leak",
        "surface_extents" => "bad_surface_extents",
        "mixed_contents" => "broken_brush",
        "disp_detail" => "displacement",
        "overlay_faces" | "overlays_limit" | "brush_models" | "switched_lights" | "leaf_brushes" | "limit" => {
            "limit_overflow"
        }
        c if c.starts_with("limit_") => "limit_overflow",
        _ => return None,
    };
    Some(old)
}

/// Problems rank as warnings at least: the shared table only holds problems.
fn at_least_warning(s: Severity) -> Severity {
    if matches!(s, Severity::Error) { Severity::Error } else { Severity::Warning }
}

/// Judges one log line for the compile log report: `None` for a line that reports no problem.
pub fn classify(line: &str) -> Option<Verdict> {
    let lower = line.trim().to_ascii_lowercase();
    if lower.is_empty() || HARMLESS.iter().any(|h| lower.contains(h)) {
        return None;
    }
    if lower.contains("of the engine limit (") {
        return Some(Verdict {
            code: "limit_near",
            severity: Severity::Warning,
            advice: NEAR_LIMIT_ADVICE,
            fix: None,
            also: Some("limit_overflow"),
        });
    }
    if let Some(k) = knowledge::explain(line) {
        let mut severity = at_least_warning(parse_log_line(line).0);
        if let Some(canonical) = alias(&lower) {
            severity = severity.max(at_least_warning(parse_log_line(canonical).0));
        }
        if let Some(e) = EXTRA.iter().find(|e| e.knowledge.code == k.code) {
            severity = e.severity;
        }
        return Some(Verdict { code: k.code, severity, advice: k.english, fix: Some(k.fix), also: legacy_code(k.code) });
    }
    FALLBACK.iter().find(|f| f.any.iter().any(|w| lower.contains(w))).map(|f| Verdict {
        code: f.code,
        severity: f.severity,
        advice: f.advice,
        fix: None,
        also: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALVE: &str = include_str!("../testdata/compile_logs/valve_vbsp_vvis_vrad.log");
    const PLUSPLUS: &str = include_str!("../testdata/compile_logs/plusplus_appended.log");
    const NEWVRAD: &str = include_str!("../testdata/compile_logs/newvrad_wrapper.log");
    const HAMMERPRO: &str = include_str!("../testdata/compile_logs/hammerpro_compiler.log");

    fn codes_of(log: &str) -> Vec<&'static str> {
        let mut v: Vec<&'static str> = log.lines().filter_map(classify).map(|x| x.code).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    fn verdict(line: &str) -> Verdict {
        classify(line).unwrap_or_else(|| panic!("no verdict for {line}"))
    }

    #[test]
    fn aliases_and_extras_reach_the_shared_table() {
        let leak = knowledge::explain("**** leaked ****").unwrap();
        assert_eq!(knowledge::explain("The map has a leak").unwrap(), leak);
        assert_eq!(knowledge::explain("*** leaked ***").unwrap(), leak);
        assert_eq!(knowledge::explain("Can't load model models/a.mdl").map(|k| k.code), Some("missing_model"));
        assert_eq!(knowledge::explain("materials/a.vmt not found").map(|k| k.code), Some("missing_material"));
        let styles = knowledge::explain("Too many light styles on a face at (1 2 3)").unwrap();
        assert_eq!((styles.code, styles.fix), ("light_styles", Fix::OpenProblems));
        assert_eq!(codes(), ["light_styles"]);
        assert!(knowledge::explain("WARNING: something odd").is_none(), "catch-alls stay out of the shared table");
        for (words, canonical) in ALIASES {
            assert_eq!(*words, words.to_ascii_lowercase());
            assert!(knowledge::explain(canonical).is_some(), "{canonical}");
        }
        for e in EXTRA {
            assert!(!knowledge::codes().contains(&e.knowledge.code), "{} is upstream's now", e.knowledge.code);
            assert!(!e.knowledge.english.is_empty() && !e.knowledge.english.contains('\u{2014}'));
        }
    }

    #[test]
    fn every_explained_line_keeps_upstreams_code() {
        for log in [VALVE, PLUSPLUS, NEWVRAD, HAMMERPRO] {
            for line in log.lines() {
                let Some(k) = knowledge::explain(line) else { continue };
                match classify(line) {
                    Some(v) if v.code == "limit_near" => assert!(line.contains("of the engine limit ("), "{line}"),
                    Some(v) => assert_eq!((v.code, v.advice, v.fix), (k.code, k.english, Some(k.fix)), "{line}"),
                    None => assert!(HARMLESS.iter().any(|h| line.to_ascii_lowercase().contains(h)), "{line}"),
                }
            }
        }
    }
    #[test]
    fn severities_and_old_codes() {
        let v = verdict("**** leaked ****");
        assert_eq!((v.code, v.severity, v.also, v.fix), ("leak", Severity::Error, None, Some(Fix::LoadLeak)));
        let v = verdict("Entity light (-12 34 56) leaked!");
        assert_eq!((v.code, v.severity, v.also), ("leak_entity", Severity::Error, Some("leak")));
        assert_eq!(verdict("The map has a leak").severity, Severity::Error);
        let v = verdict("MAX_MAP_BRUSHSIDES exceeded");
        assert_eq!((v.code, v.severity, v.also), ("limit", Severity::Error, Some("limit_overflow")));
        let v = verdict("Bad surface extents - surface is too big to have a lightmap");
        assert_eq!((v.code, v.also), ("surface_extents", Some("bad_surface_extents")));
        let v = verdict("WARNING: material not found: \"dev/x\"");
        assert_eq!((v.code, v.severity, v.also), ("missing_material", Severity::Warning, None));
        let v = verdict("Too many light styles on a face at (1 2 3)");
        assert_eq!((v.code, v.severity, v.also), ("light_styles", Severity::Warning, None));
        let v = verdict("Static prop models/a.mdl outside the map (1.00, 2.00, 3.00)");
        assert_eq!((v.code, v.severity, v.fix), ("prop_outside", Severity::Warning, Some(Fix::GoToLocation)));
        let v = verdict("Warning: brushsides uses 91.6% of the engine limit (MAX_MAP_BRUSHSIDES = 65536)");
        assert_eq!((v.code, v.severity, v.also), ("limit_near", Severity::Warning, Some("limit_overflow")));
        let v = verdict("Error! something the tables do not know");
        assert_eq!((v.code, v.severity, v.fix, v.also), ("error_line", Severity::Error, None, None));
        assert_eq!(verdict("Warning: overlay 4 has no faces").code, "overlay");
        assert_eq!(verdict("Too many widgets in map").code, "limit_overflow");
        assert!(classify("Loaded alpha texture tools/toolsblack").is_none());
        assert!(classify("33 degenerate faces").is_none());
        assert!(classify("Building Faces...done (0)").is_none());
    }

    #[test]
    fn sample_logs_give_the_expected_codes() {
        assert_eq!(
            codes_of(VALVE),
            [
                "dynamic_prop",
                "leak",
                "leak_entity",
                "light_styles",
                "limit_lighting",
                "missing_material",
                "missing_model",
                "overlay_faces"
            ]
        );
        assert_eq!(codes_of(PLUSPLUS), ["entity_in_solid", "prop_outside", "surface_extents", "warning_line"]);
        assert_eq!(codes_of(NEWVRAD), ["error_line", "light_styles"]);
        assert_eq!(codes_of(HAMMERPRO), ["instance_file", "limit_near", "microbrush", "skybox_fallback"]);
    }
}