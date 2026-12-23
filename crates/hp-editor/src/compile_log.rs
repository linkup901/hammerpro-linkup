//! CSEET: compile log report (ported from the Map Audit Tool's compile log report, made generic). Reads the
//! text of a vbsp / vvis / vrad log (Valve's tools, the ++ builds, wrappers that name the tool they run), of
//! Hammer Pro's own compiler, or a log with several runs appended, and turns it into findings and the limits
//! close to full. Only the last run of each tool is judged; the run before it is compared (new and fixed
//! findings, run times).
//!
//! This file is the reader only: splitting the runs, the limit tables, the run times and the comparison. What
//! a line means is not decided here: `parse_with` asks the caller, which answers from the one compile log rule
//! table (`hp_compile::knowledge` and its CSEET extension `hp_compile::knowledge_cseet`), so this crate needs
//! no dependency on the compiler crate and holds no rule table of its own.

use std::collections::BTreeMap;

/// How serious a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogSeverity {
    Info,
    Warning,
    Error,
}

impl LogSeverity {
    pub fn id(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// What the rule table says about one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogVerdict {
    pub code: &'static str,
    pub severity: LogSeverity,
    pub advice: &'static str,
    /// The code this report used for the line before it read the shared rule table, when it differs.
    pub also: Option<&'static str>,
}

/// One finding of a run.
#[derive(Clone, Debug, PartialEq)]
pub struct LogFinding {
    pub code: &'static str,
    /// The older code of the same finding, when it had another one.
    pub also: Option<&'static str>,
    pub severity: LogSeverity,
    pub advice: &'static str,
    /// The first line that matched (trimmed, at most 240 characters).
    pub example: String,
    pub count: usize,
    /// True when the run before this one did not have it.
    pub new: bool,
}

/// An engine limit the log reports as at least 75% used.
#[derive(Clone, Debug, PartialEq)]
pub struct LogLimit {
    pub name: String,
    pub used: u64,
    pub max: u64,
    pub percent: f64,
}

/// The last run of one tool.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogRun {
    /// vbsp, vvis, vrad, bspzip, hammerpro, or "log" when unknown.
    pub tool: String,
    pub runs: usize,
    pub seconds: Option<u64>,
    pub previous_seconds: Option<u64>,
    pub findings: Vec<LogFinding>,
    /// Findings of the run before that this run no longer has (their example lines).
    pub fixed: Vec<String>,
    pub limits: Vec<LogLimit>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompileLogReport {
    pub runs: Vec<LogRun>,
}

impl CompileLogReport {
    pub fn count(&self, s: LogSeverity) -> usize {
        self.runs.iter().flat_map(|r| &r.findings).filter(|f| f.severity == s).map(|f| f.count).sum()
    }
    /// True when a finding has this code, or had it before the rule tables were joined.
    pub fn has(&self, code: &str) -> bool {
        self.runs.iter().flat_map(|r| &r.findings).any(|f| f.code == code || f.also == Some(code))
    }
}

fn tool_of(line: &str) -> Option<&'static str> {
    let l = line.trim().to_ascii_lowercase();
    for t in ["vbsp", "vvis", "vrad", "bspzip"] {
        if l.contains(&format!("{t}.exe")) || l.contains(&format!("{t}++")) || l.starts_with(&format!("{t} ")) {
            return Some(t);
        }
    }
    (l.starts_with("hammer pro") || l.starts_with("hp-bspc") || l.contains("hammerpro.exe")).then_some("hammerpro")
}

/// Splits a log into (tool, text) runs: at "Date:" / "=====" separators of appended logs and where another
/// tool's banner starts. The header Hammer writes before each run (a "=====" line, "Date:", the command line,
/// "=====") stays with the run it opens, so the command line names the run's tool.
fn split_runs(text: &str) -> Vec<(String, String)> {
    let mut runs: Vec<(String, String)> = Vec::new();
    let mut tool: Option<&'static str> = None;
    let mut cur = String::new();
    let flush = |runs: &mut Vec<(String, String)>, tool: &mut Option<&'static str>, cur: &mut String| {
        if !cur.trim().is_empty() {
            runs.push((tool.unwrap_or("log").to_owned(), std::mem::take(cur)));
        }
        cur.clear();
        *tool = None;
    };
    for line in text.lines() {
        let l = line.trim();
        let rule = l.len() >= 20 && l.chars().all(|c| c == '=');
        if rule && cur.lines().filter(|x| !x.trim().is_empty()).count() == 1 {
            continue;
        }
        if l.starts_with("Date:") || rule {
            flush(&mut runs, &mut tool, &mut cur);
            continue;
        }
        if let Some(t) = tool_of(l)
            && tool != Some(t)
        {
            if tool.is_some() {
                flush(&mut runs, &mut tool, &mut cur);
            }
            tool = Some(t);
        }
        cur.push_str(line);
        cur.push('\n');
    }
    flush(&mut runs, &mut tool, &mut cur);
    runs
}

/// The time of a "... elapsed" line (the whole run) or of a "... completed in ..." line (one pass of it).
fn seconds(line: &str) -> Option<(f64, bool)> {
    let l = line.to_ascii_lowercase();
    let whole = l.contains("elapsed");
    if !whole && !l.contains("completed in") {
        return None;
    }
    let words: Vec<&str> = l.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')').filter(|w| !w.is_empty()).collect();
    let mut total = 0f64;
    let mut any = false;
    for w in words.windows(2) {
        if let Ok(v) = w[0].parse::<f64>() {
            let mul = match w[1] {
                x if x.starts_with("hour") => 3600.0,
                x if x.starts_with("minute") => 60.0,
                x if x.starts_with("second") || x == "s" => 1.0,
                _ => continue,
            };
            total += v * mul;
            any = true;
        }
    }
    any.then_some((total, whole))
}
/// "name   used/max  (pct%)" lines of the limit tables.
fn limit(line: &str) -> Option<LogLimit> {
    let open = line.find('(')?;
    let close = line[open..].find("%)")? + open;
    let percent: f64 = line[open + 1..close].trim().parse().ok()?;
    let before = &line[..open];
    let slash = before.split_whitespace().find(|w| w.contains('/'))?;
    let (u, m) = slash.split_once('/')?;
    let (used, max) = (u.parse::<u64>().ok()?, m.parse::<u64>().ok()?);
    let name = before[..before.find(slash)?].trim().trim_end_matches("[variable]").trim();
    (max > 0 && !name.is_empty() && percent.is_finite()).then(|| LogLimit { name: name.to_owned(), used, max, percent })
}

fn normalize(line: &str) -> String {
    let mut out = String::new();
    let mut digit = false;
    for c in line.chars().take(160) {
        if c.is_ascii_digit() || (digit && c == '.') {
            if !digit {
                out.push('#');
            }
            digit = true;
        } else {
            digit = false;
            out.push(c);
        }
    }
    out
}

type Classify<'a> = &'a dyn Fn(&str) -> Option<LogVerdict>;

fn judge(body: &str, classify: Classify<'_>) -> (BTreeMap<String, LogFinding>, Option<u64>, Vec<LogLimit>) {
    let mut found: BTreeMap<String, LogFinding> = BTreeMap::new();
    let (mut whole, mut passes) = (None, None::<f64>);
    let mut limits = Vec::new();
    for line in body.lines() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        match seconds(s) {
            Some((t, true)) => whole = Some(t),
            Some((t, false)) => passes = Some(passes.unwrap_or(0.0) + t),
            None => {}
        }
        if let Some(l) = limit(s) {
            if l.percent >= 75.0 {
                limits.push(l);
            }
            continue;
        }
        let Some(v) = classify(s) else { continue };
        let key = format!("{}|{}", v.code, normalize(s));
        found
            .entry(key)
            .or_insert_with(|| LogFinding {
                code: v.code,
                also: v.also,
                severity: v.severity,
                advice: v.advice,
                example: s.chars().take(240).collect(),
                count: 0,
                new: false,
            })
            .count += 1;
    }
    (found, whole.or(passes).map(|t| t.round() as u64), limits)
}

/// Reads one log text. `classify` says what one line (trimmed, not empty) reports, `None` for no problem.
pub fn parse_with(text: &str, classify: Classify<'_>) -> CompileLogReport {
    let mut by_tool: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for (tool, body) in split_runs(text) {
        if !by_tool.contains_key(&tool) {
            order.push(tool.clone());
        }
        by_tool.entry(tool).or_default().push(body);
    }
    let mut report = CompileLogReport::default();
    for tool in order {
        let bodies = &by_tool[&tool];
        let (cur, secs, limits) = judge(bodies.last().map_or("", String::as_str), classify);
        let prev = (bodies.len() > 1).then(|| judge(&bodies[bodies.len() - 2], classify));
        let mut findings: Vec<LogFinding> = cur
            .iter()
            .map(|(k, f)| LogFinding { new: prev.as_ref().is_some_and(|p| !p.0.contains_key(k)), ..f.clone() })
            .collect();
        findings.sort_by(|a, b| b.severity.cmp(&a.severity).then(b.count.cmp(&a.count)));
        let fixed = prev
            .as_ref()
            .map(|p| p.0.iter().filter(|(k, f)| !cur.contains_key(*k) && f.severity > LogSeverity::Info).map(|(_, f)| f.example.clone()).collect())
            .unwrap_or_default();
        report.runs.push(LogRun {
            tool,
            runs: bodies.len(),
            seconds: secs,
            previous_seconds: prev.and_then(|p| p.1),
            findings,
            fixed,
            limits,
        });
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for the rule table (the real one is joined in the `hammerpro` crate, which tests it on
    /// sample logs of every compiler).
    fn rules(line: &str) -> Option<LogVerdict> {
        let l = line.to_ascii_lowercase();
        let v = |code, severity, also| Some(LogVerdict { code, severity, advice: "advice", also });
        if l.contains("alpha texture") {
            None
        } else if l.contains("leaked") {
            v("leak", LogSeverity::Error, None)
        } else if l.contains("max_map_") {
            v("limit", LogSeverity::Error, Some("limit_overflow"))
        } else if l.contains("studio model") {
            v("missing_model", LogSeverity::Warning, None)
        } else if l.contains("light styles") {
            v("light_styles", LogSeverity::Warning, None)
        } else if l.contains("warning") {
            v("warning_line", LogSeverity::Warning, None)
        } else {
            None
        }
    }

    const LOG: &str = "\
Valve Software - vbsp.exe (Nov 1 2026)
materialPath: c:\\game\\materials
Error loading studio model \"models/props/missing.mdl\"!
**** leaked ****
Entity light (-12 34 56) leaked!
1 second elapsed
Valve Software - vrad.exe (Nov 1 2026)
Too many light styles on a face at (1 2 3)
lightdata          [variable]  31000000/33554432  ( 92.4%)
planes  100/65536  (  0.2%)
Loaded alpha texture tools/toolsblack
3 minutes, 4 seconds elapsed
";

    #[test]
    fn finds_leaks_models_styles_and_limits() {
        let r = parse_with(LOG, &rules);
        let tools: Vec<&str> = r.runs.iter().map(|x| x.tool.as_str()).collect();
        assert_eq!(tools, ["vbsp", "vrad"]);
        assert!(r.has("leak") && r.has("missing_model") && r.has("light_styles"), "{r:?}");
        assert_eq!(r.runs[0].seconds, Some(1));
        assert_eq!(r.runs[1].seconds, Some(184));
        assert_eq!(r.runs[1].limits.len(), 1);
        assert_eq!(r.runs[1].limits[0].name, "lightdata");
        assert_eq!(r.count(LogSeverity::Error), 2);
        assert!(!r.runs[1].findings.iter().any(|f| f.example.contains("alpha")));
    }

    #[test]
    fn appended_runs_compare_with_the_previous_one() {
        let text = "Date: 1\nvbsp.exe\nWarning: overlay 4 has no faces\n2 seconds elapsed\n\
                    ====================\nDate: 2\nvbsp.exe\nMAX_MAP_BRUSHSIDES exceeded\n3 seconds elapsed\n";
        let r = parse_with(text, &rules);
        assert_eq!(r.runs.len(), 1);
        let run = &r.runs[0];
        assert_eq!((run.runs, run.seconds, run.previous_seconds), (2, Some(3), Some(2)));
        assert!(run.findings.iter().any(|f| f.code == "limit" && f.new));
        assert!(r.has("limit_overflow"), "the older code still finds it");
        assert_eq!(run.fixed.len(), 1);
        assert_eq!(limit("planes  100/65536  (  0.2%)").unwrap().max, 65536);
        assert_eq!(seconds("1 hour, 2 minutes, 3 seconds elapsed"), Some((3723.0, true)));
        assert_eq!(seconds("LDR completed in 20.5 seconds (finish 10.1 )"), Some((20.5, false)));
    }

    #[test]
    fn the_header_hammer_writes_names_the_run() {
        let rule = "=".repeat(40);
        let run = |exe: &str, body: &str| format!("\n{rule}\nDate: 1\nC:\\bin\\{exe} -game C:\\mod C:\\maps\\a.vmf\n{rule}\n{body}\n");
        let text = [
            run("vbsp++.exe", "WARNING: one\n5 seconds elapsed"),
            run("vvis++.exe", "1 second elapsed"),
            run("vbsp++.exe", "WARNING: two\n4 seconds elapsed"),
        ]
        .concat();
        let r = parse_with(&text, &rules);
        let tools: Vec<(&str, usize)> = r.runs.iter().map(|x| (x.tool.as_str(), x.runs)).collect();
        assert_eq!(tools, [("vbsp", 2), ("vvis", 1)]);
        assert_eq!((r.runs[0].seconds, r.runs[0].previous_seconds), (Some(4), Some(5)));
        assert_eq!(r.runs[0].findings.len(), 1);
        assert!(r.runs[0].findings[0].new && r.runs[0].findings[0].example.ends_with("two"));
        assert_eq!(r.runs[0].fixed, ["WARNING: one"]);
        let passes = parse_with("Running vrad.exe PID 1\nLDR completed in 10.4 seconds\nHDR completed in 20.4 seconds\n", &rules);
        assert_eq!((passes.runs[0].tool.as_str(), passes.runs[0].seconds), ("vrad", Some(31)));
    }
}