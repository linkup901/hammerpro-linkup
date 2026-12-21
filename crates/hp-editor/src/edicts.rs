use std::collections::HashMap;

use crate::limits::snapshot::MapSnapshot;
use crate::problems::{Problem, Severity};
use crate::selection::ObjRef;

/// Garry's Mod's MAX_EDICTS; the SDK 2013 engines hold 2048 (see [estimate_edicts_for]).
pub const MAX_EDICTS: usize = 8192;
/// Edicts to keep free at [MAX_EDICTS]; scaled down with a smaller limit.
pub const KEEP_FREE: usize = 2000;

const COMPILED_AWAY: &[&str] = &[
    "func_detail",
    "prop_static",
    "prop_detail",
    "info_overlay",
    "info_overlay_transition",
    "info_overlay_accessor",
    "env_cubemap",
    "func_instance",
    "func_instance_parms",
    "func_instance_origin",
    "func_instance_io_proxy",
    "info_null",
    "func_viscluster",
    "info_no_dynamic_shadow",
    "env_detail_controller",
];

const SERVER_ONLY_PREFIXES: &[&str] = &["logic_", "math_", "filter_"];
/// logic_ classes that are networked entities (CBaseEntity, not CLogicalEntity) and keep their edict.
const NETWORKED_LOGIC: &[&str] = &["logic_auto", "logic_choreographed_scene"];
const SERVER_ONLY: &[&str] =
    &["point_template", "env_global", "info_lighting", "game_ragdoll_manager", "env_fade", "sky_camera"];

const LIGHTS: &[&str] = &["light", "light_spot", "light_environment", "light_glspot"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdictFree {
    Compiled,
    RemovedAtSpawn,
    ServerOnly,
}

pub fn edict_free(class: &str, named: bool) -> Option<EdictFree> {
    let c = class.to_ascii_lowercase();
    if COMPILED_AWAY.contains(&c.as_str()) {
        return Some(EdictFree::Compiled);
    }
    if (!named && (LIGHTS.contains(&c.as_str()) || c == "infodecal")) || c.starts_with("info_node") {
        return Some(EdictFree::RemovedAtSpawn);
    }
    if SERVER_ONLY.contains(&c.as_str())
        || (SERVER_ONLY_PREFIXES.iter().any(|p| c.starts_with(p)) && !NETWORKED_LOGIC.contains(&c.as_str()))
    {
        return Some(EdictFree::ServerOnly);
    }
    None
}

/// CSEET: the one edict count (worldspawn plus every entity [edict_free] keeps), used by the limits table, the
/// gauge, the Budget panel, Map information, the near-limit popup, the edict optimizer, repeat_model and MCP.
/// Each item is (classname, has a targetname).
pub fn edicts_used<'a>(ents: impl Iterator<Item = (&'a str, bool)>) -> u64 {
    1 + ents.filter(|(c, named)| edict_free(c, *named).is_none()).count() as u64
}

/// The targetname rule of [edict_free]: a non-blank targetname.
pub fn has_name(e: &hp_vmf::Entity) -> bool {
    e.get("targetname").is_some_and(|n| !n.trim().is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EdictHint {
    StaticBrushes { count: usize },
    DynamicProps { count: usize },
    NamedLights { count: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub struct EdictReport {
    /// CSEET: the engine limit of the target game (2048 for SDK 2013, 8192 for Garry's Mod).
    pub max: usize,
    pub used: usize,
    pub by_class: Vec<(String, usize)>,
    pub hints: Vec<EdictHint>,
}

impl Default for EdictReport {
    fn default() -> Self {
        Self { max: MAX_EDICTS, used: 0, by_class: Vec::new(), hints: Vec::new() }
    }
}

impl EdictReport {
    pub fn left(&self) -> usize {
        self.max.saturating_sub(self.used)
    }

    /// Edicts to keep free for what spawns at run time: [KEEP_FREE] at 8192, a quarter as many at 2048.
    pub fn keep_free(&self) -> usize {
        KEEP_FREE * self.max / MAX_EDICTS
    }

    pub fn tight(&self) -> bool {
        self.left() < self.keep_free()
    }
}

const STATIC_BRUSHES: &[&str] = &["func_brush", "func_illusionary", "func_wall", "func_lod"];

/// Edicts used, against Garry's Mod's limit; use [estimate_edicts_for] when the target game is known.
pub fn estimate_edicts(snap: &MapSnapshot) -> EdictReport {
    estimate_edicts_for(snap, MAX_EDICTS)
}

/// CSEET: edicts used, against max (LimitProfile::max(Limit::Edicts)).
pub fn estimate_edicts_for(snap: &MapSnapshot, max: usize) -> EdictReport {
    let mut by_class: HashMap<String, usize> = HashMap::new();
    let mut used = 1;
    let mut targeted: std::collections::HashSet<String> = std::collections::HashSet::new();
    for r in &snap.entities {
        for c in &r.entity.connections {
            targeted.insert(c.target.trim().to_ascii_lowercase());
        }
    }
    let (mut static_brushes, mut dynamic_props, mut named_lights) = (0, 0, 0);
    for r in &snap.entities {
        let e = &r.entity;
        if !snap.is_visible(ObjRef::Entity(e.id)) {
            continue;
        }
        let name = e.get("targetname").map(str::trim).filter(|n| !n.is_empty());
        if edict_free(&e.classname, name.is_some()).is_some() {
            continue;
        }
        used += 1;
        *by_class.entry(e.classname.to_ascii_lowercase()).or_default() += 1;
        let class = e.classname.to_ascii_lowercase();
        if STATIC_BRUSHES.contains(&class.as_str()) && name.is_none() {
            static_brushes += 1;
        }
        if class == "prop_dynamic"
            && name.is_none_or(|n| !targeted.contains(&n.to_ascii_lowercase()))
            && e.get("parentname").is_none_or(|p| p.trim().is_empty())
            && e.connections.is_empty()
        {
            dynamic_props += 1;
        }
        if LIGHTS.contains(&class.as_str()) && name.is_some() {
            named_lights += 1;
        }
    }
    let mut by_class: Vec<(String, usize)> = by_class.into_iter().collect();
    by_class.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut hints = Vec::new();
    if static_brushes >= 8 {
        hints.push(EdictHint::StaticBrushes { count: static_brushes });
    }
    if dynamic_props >= 8 {
        hints.push(EdictHint::DynamicProps { count: dynamic_props });
    }
    if named_lights > 0 {
        hints.push(EdictHint::NamedLights { count: named_lights });
    }
    EdictReport { max, used, by_class, hints }
}

pub fn edict_problems(report: &EdictReport) -> Vec<Problem> {
    if !report.tight() {
        return Vec::new();
    }
    let top: Vec<String> = report.by_class.iter().take(3).map(|(c, n)| format!("{c} {n}")).collect();
    vec![
        Problem::new(
            if report.used > report.max { Severity::Error } else { Severity::Warning },
            "edict_budget",
            format!(
                "{} edicts of {} used, {} left (keep about {}): {}",
                report.used,
                report.max,
                report.left(),
                report.keep_free(),
                top.join(", ")
            ),
            Vec::new(),
            false,
        )
        .with_args(vec![
            report.used.to_string(),
            report.left().to_string(),
            top.join(", "),
            report.max.to_string(),
            report.keep_free().to_string(),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;
    use crate::Document;

    #[test]
    fn counts_what_spawns() {
        let mut doc = Document::new_empty();
        let kv = |k: &str, v: &str| vec![(k.to_owned(), v.to_owned())];
        doc.create_point_entity("prop_static", DVec3::ZERO, &[]).expect("e");
        doc.create_point_entity("light", DVec3::ZERO, &[]).expect("e");
        doc.create_point_entity("light", DVec3::ZERO, &kv("targetname", "switch")).expect("e");
        doc.create_point_entity("logic_relay", DVec3::ZERO, &[]).expect("e");
        doc.create_point_entity("filter_activator_name", DVec3::ZERO, &[]).expect("e");
        doc.create_point_entity("info_node", DVec3::ZERO, &[]).expect("e");
        for _ in 0..9 {
            doc.create_point_entity("prop_dynamic", DVec3::ZERO, &[]).expect("e");
        }
        doc.create_point_entity("func_areaportal", DVec3::ZERO, &[]).expect("e");
        let report = estimate_edicts(&MapSnapshot::capture(&doc));
        assert_eq!(report.used, 12);
        assert_eq!(report.by_class[0], ("prop_dynamic".to_owned(), 9));
        assert!(report.hints.contains(&EdictHint::DynamicProps { count: 9 }));
        assert!(report.hints.contains(&EdictHint::NamedLights { count: 1 }));
        assert!(!report.tight());
        assert!(edict_problems(&report).is_empty());
        let full = EdictReport { used: 7000, by_class: vec![("prop_physics".into(), 6000)], ..EdictReport::default() };
        let p = edict_problems(&full);
        assert_eq!(p[0].code, "edict_budget");
        assert_eq!(p[0].severity, Severity::Warning);
        assert!(p[0].message.starts_with("7000 edicts of 8192 used, 1192 left"));
        assert_eq!(edict_free("LIGHT_SPOT", false), Some(EdictFree::RemovedAtSpawn));
        assert_eq!(edict_free("light_spot", true), None);
        assert_eq!(edict_free("math_counter", false), Some(EdictFree::ServerOnly));
        assert_eq!(edict_free("func_detail", false), Some(EdictFree::Compiled));
        assert_eq!(edict_free("logic_auto", false), None, "logic_auto is a networked CBaseEntity");
        assert_eq!(edict_free("env_fade", true), Some(EdictFree::ServerOnly));
        assert_eq!(edict_free("sky_camera", false), Some(EdictFree::ServerOnly));
    }

    #[test]
    fn the_limits_table_and_the_entity_budget_agree() {
        let mut doc = Document::new_empty();
        let kv = |k: &str, v: &str| vec![(k.to_owned(), v.to_owned())];
        for class in
            ["light", "light", "infodecal", "logic_auto", "logic_relay", "env_fade", "prop_dynamic", "info_node"]
        {
            doc.create_point_entity(class, DVec3::ZERO, &[]).expect("e");
        }
        doc.create_point_entity("light", DVec3::ZERO, &kv("targetname", "lamp")).expect("e");
        let snap = MapSnapshot::capture(&doc);
        let report = estimate_edicts_for(&snap, 2048);
        // worldspawn, logic_auto, prop_dynamic, the named light
        assert_eq!(report.used, 4);
        let k = crate::limits::checks::NoKnowledge;
        let limits = crate::limits::estimate_limits(&snap, &k, crate::limits::LimitProfile::Stock);
        let e = limits.iter().find(|l| l.limit == crate::limits::Limit::Edicts).expect("edicts row");
        assert_eq!(e.used, report.used as u64, "one estimator for both");
    }
}
