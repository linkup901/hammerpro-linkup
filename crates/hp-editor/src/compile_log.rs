//! CSEET: compile log report (ported from the Map Audit Tool's compile log report, made generic). Reads the
//! text of a vbsp / vvis / vrad log, of Hammer Pro's own compiler, or a log with several runs appended, and
//! turns it into problems: leaks, `Error!` lines, missing models and materials, engine limit overflows, light
//! style overflows, broken brushes and displacements, limits close to full. Only the last run of each tool is
//! judged; the run before it is compared (new and fixed findings).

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

/// One kind of finding, with the words that find it (lower case, any of them) and what to do.
struct Rule {
    code: &'static str,
    severity: LogSeverity,
    any: &'static [&'static str],
    advice: &'static str,
}

const RULES: &[Rule] = &[
    Rule { code: "leak", severity: LogSeverity::Error, any: &["**** leaked ****", "*** leaked ***", "leaked!", "map has a leak", "leak detected"], advice: "The map leaks to the void: no vis and flat lighting. Load the pointfile and seal the gap." },
    Rule { code: "light_styles", severity: LogSeverity::Warning, any: &["too many light styles", "too many lightstyles"], advice: "More than 4 light styles reach one face; unname or move a switchable light." },
    Rule { code: "limit_overflow", severity: LogSeverity::Error, any: &["max_map_", "exceeded max", "too many ", "overflow"], advice: "An engine limit was hit; the line names which one." },
    Rule { code: "missing_model", severity: LogSeverity::Warning, any: &["error loading studio model", "can't load model", "couldn't load model", "model not found", ".mdl not found"], advice: "A prop model is missing from the mounted content: it shows as an ERROR model." },
    Rule { code: "missing_material", severity: LogSeverity::Warning, any: &["material not found", "couldn't find material", ".vmt not found", "missing material"], advice: "A material is missing: it shows as purple and black checkers." },
    Rule { code: "bad_surface_extents", severity: LogSeverity::Error, any: &["bad surface extents"], advice: "A face is too big for its lightmap scale: raise the scale or split the brush." },
    Rule { code: "broken_brush", severity: LogSeverity::Warning, any: &["coplanar", "mixed face contents", "invalid solid", "brush with no sides", "degenerate"], advice: "Broken brush geometry: run Check for problems and fix or delete it." },
    Rule { code: "overlay", severity: LogSeverity::Warning, any: &["overlay"], advice: "An overlay is off its faces or uses too many faces: re-place it." },
    Rule { code: "displacement", severity: LogSeverity::Warning, any: &["displacement", " disp "], advice: "Displacement problem (bad sewing or power): check it." },
    Rule { code: "missing_file", severity: LogSeverity::Warning, any: &["file not found", "not found in pak", "couldn't find"], advice: "A referenced file is missing and was not packed." },
    Rule { code: "error_line", severity: LogSeverity::Error, any: &["error!", "error:", "fatal", " failed", "**** error"], advice: "The tool reported an error; read the line." },
    Rule { code: "warning_line", severity: LogSeverity::Warning, any: &["warning"], advice: "The tool reported a warning; read the line." },
];

/// Lines that look like problems but are known to be harmless.
const HARMLESS: &[&str] = &["loaded alpha texture", "0 errors", "no errors", "error log", "-noerror", "failed=0", "0 warnings"];

/// One finding of a run.
#[derive(Clone, Debug, PartialEq)]
pub struct LogFinding {
    pub code: &'static str,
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
    pub fn has(&self, code: &str) -> bool {
        self.runs.iter().flat_map(|r| &r.findings).any(|f| f.code == code)
    }
}

fn tool_of(line: &str) -> Option<&'static str> {
    let l = line.trim().to_ascii_lowercase();
    for t in ["vbsp", "vvis", "vrad", "bspzip"] {
        if l.contains(&format!("{t}.exe")) || l.starts_with(&format!("{t} ")) {
            return Some(t);
        }
    }
    (l.starts_with("hammer pro") || l.starts_with("hp-bspc") || l.contains("hammerpro.exe")).then_some("hammerpro")
}

/// Splits a log into (tool, text) runs: at "Date:" / "=====" separators of appended logs and where another
/// tool's banner starts.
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
        if l.starts_with("Date:") || (l.len() >= 20 && l.chars().all(|c| c == '=')) {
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

fn seconds(line: &str) -> Option<u64> {
    let l = line.to_ascii_lowercase();
    if !l.contains("elapsed") {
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
    any.then_some(total.round() as u64)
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

fn judge(body: &str) -> (BTreeMap<String, LogFinding>, Option<u64>, Vec<LogLimit>) {
    let mut found: BTreeMap<String, LogFinding> = BTreeMap::new();
    let mut secs = None;
    let mut limits = Vec::new();
    for line in body.lines() {
        let s = line.trim();
        if s.is_empty() {
            continue;
        }
        if let Some(t) = seconds(s) {
            secs = Some(t);
        }
        if let Some(l) = limit(s) {
            if l.percent >= 75.0 {
                limits.push(l);
            }
            continue;
        }
        let low = s.to_ascii_lowercase();
        if HARMLESS.iter().any(|h| low.contains(h)) {
            continue;
        }
        let Some(rule) = RULES.iter().find(|r| r.any.iter().any(|w| low.contains(w))) else { continue };
        let key = format!("{}|{}", rule.code, normalize(s));
        found
            .entry(key)
            .or_insert_with(|| LogFinding {
                code: rule.code,
                severity: rule.severity,
                advice: rule.advice,
                example: s.chars().take(240).collect(),
                count: 0,
                new: false,
            })
            .count += 1;
    }
    (found, secs, limits)
}

/// Reads one log text.
pub fn parse(text: &str) -> CompileLogReport {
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
        let (cur, secs, limits) = judge(bodies.last().map_or("", String::as_str));
        let prev = (bodies.len() > 1).then(|| judge(&bodies[bodies.len() - 2]));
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
        let r = parse(LOG);
        let tools: Vec<&str> = r.runs.iter().map(|x| x.tool.as_str()).collect();
        assert_eq!(tools, ["vbsp", "vrad"]);
        assert!(r.has("leak") && r.has("missing_model") && r.has("light_styles"), "{r:?}");
        assert_eq!(r.runs[0].seconds, Some(1));
        assert_eq!(r.runs[1].seconds, Some(184));
        assert_eq!(r.runs[1].limits.len(), 1);
        assert_eq!(r.runs[1].limits[0].name, "lightdata");
        assert!(r.count(LogSeverity::Error) >= 1);
        assert!(!r.runs[1].findings.iter().any(|f| f.example.contains("alpha")));
    }

    #[test]
    fn appended_runs_compare_with_the_previous_one() {
        let text = "Date: 1\nvbsp.exe\nWarning: overlay 4 has no faces\n2 seconds elapsed\n\
                    ====================\nDate: 2\nvbsp.exe\nMAX_MAP_BRUSHSIDES exceeded\n3 seconds elapsed\n";
        let r = parse(text);
        assert_eq!(r.runs.len(), 1);
        let run = &r.runs[0];
        assert_eq!((run.runs, run.seconds, run.previous_seconds), (2, Some(3), Some(2)));
        assert!(run.findings.iter().any(|f| f.code == "limit_overflow" && f.new));
        assert_eq!(run.fixed.len(), 1);
        assert_eq!(limit("planes  100/65536  (  0.2%)").unwrap().max, 65536);
        assert_eq!(seconds("1 hour, 2 minutes, 3 seconds elapsed"), Some(3723));
    }
}
