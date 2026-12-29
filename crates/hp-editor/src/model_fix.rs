//! CSEET: the Map Audit Tool's model fixer and the fixing side of its edict optimizer, made generic.
//!
//! Model fixer (checks, each fix one undo step that also puts the changed props in the visgroup
//! [`MODEL_FIX_VISGROUP`]):
//! - `static_physics_model`: a `prop_static` whose model is a physics model (`prop_data` without
//!   `allowstatic`): the compiler deletes it. Fix: make it `prop_physics` (or `prop_dynamic` when the model
//!   has no collision model).
//! - `static_not_staticprop`: a `prop_static` whose model was not compiled with `$staticprop`. Fix: make it
//!   `prop_dynamic`. "Flag for recompile" is the review visgroup of the check ("MUST RECOMPILE MODEL").
//! - `physics_no_collision`: a `prop_physics` whose model has no collision model, so it is removed when the
//!   map starts. Fix: make it `prop_dynamic`.
//! - `bad_skin`, `bad_body`: a skin or body index the model does not have. Fix: 0.
//! - `missing_model` (existing check) now carries the closest models of the mounted content; its fix (one
//!   by one only) uses the first one.
//!
//! Edict optimizer (Info suggestions, fixed one by one only, never by "Fix all"; each message says how many
//! edicts the change saves). No entity whose `targetname` is referenced anywhere, that has outputs, a parent
//! or children is changed, except merging `logic_auto` entities, which only moves their outputs:
//! - `edict_dynamic_to_static`: `prop_dynamic` that never moves or animates, with a `$staticprop` model.
//! - `edict_physics_to_static`: `prop_physics` clutter with a `$staticprop` model (removes physics: review).
//! - `edict_brush_to_detail`: unnamed (or unreferenced) `func_brush` / `func_wall` that are always solid and
//!   opaque, to `func_detail`.
//! - `edict_light_name`: named lights whose name nothing uses: without the name the compiler removes them.
//! - `edict_merge_logic_auto`: several unnamed `logic_auto` with the same flags, merged into one.

use std::collections::{HashMap, HashSet};

use hp_vmf::Entity;

use crate::edicts::{edict_free, estimate_edicts};
use crate::limits::checks::{CheckKnowledge, problem};
use crate::limits::snapshot::MapSnapshot;
use crate::problems::{Problem, Severity};
use crate::review::{is_model_path, model_key};
use crate::selection::ObjRef;
use crate::{Document, EditResult, Id};

/// Visgroup that receives the props a model fix changed.
pub const MODEL_FIX_VISGROUP: &str = "Model fixer";
/// Visgroup that receives the entities an edict conversion changed.
pub const EDICT_FIX_VISGROUP: &str = "Edict optimizer";
/// Undo label of the model fixes.
pub const MODEL_FIX_LABEL: &str = "Fix model";
/// Undo label of the edict conversions.
pub const EDICT_FIX_LABEL: &str = "Lower edicts";

/// What the mounted content says about one studio model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelFacts {
    /// Compiled with `$staticprop`.
    pub static_prop: bool,
    /// Has a `prop_data` block in its keyvalues (a physics prop).
    pub prop_data: bool,
    /// `prop_data` says `allowstatic` 1.
    pub allow_static: bool,
    /// Has a collision model (`.phy`).
    pub collision: bool,
    /// Skin families (at least 1).
    pub skins: u32,
    /// Body combinations: the product of the model counts of every body part (at least 1).
    pub bodies: u64,
}

impl ModelFacts {
    /// Facts from the MDL keyvalues text (`prop_data`, `allowstatic`).
    pub fn read_keyvalues(&mut self, kv: &str) {
        let low = kv.to_ascii_lowercase();
        self.prop_data = low.contains("prop_data");
        self.allow_static = false;
        if let Some(at) = low.find("allowstatic") {
            let rest = &low[at + "allowstatic".len()..];
            let v = rest.trim_start_matches(|c: char| c == '"' || c.is_whitespace());
            self.allow_static = v.starts_with('1') || v.starts_with("true");
        }
    }

    /// The compiler keeps a `prop_static` with this model.
    pub fn compiler_keeps_static(&self) -> bool {
        !self.prop_data || self.allow_static
    }

    /// Usable as a `prop_static` without changing how it looks or being deleted.
    pub fn static_ok(&self) -> bool {
        self.static_prop && self.compiler_keeps_static()
    }
}

fn file_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".mdl").unwrap_or(name)
}

pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Up to `max` models of `known` (mounted content, `models/...mdl`) closest to the missing `path`: the same
/// file name in another folder first, then the closest file names (at most a third of the letters differ),
/// ties broken by the closest folder.
pub fn suggest_models<'a>(path: &str, known: impl IntoIterator<Item = &'a str>, max: usize) -> Vec<String> {
    let want = model_key(path);
    let stem = file_stem(&want);
    if stem.is_empty() || max == 0 {
        return Vec::new();
    }
    let limit = (stem.chars().count() / 3).max(1);
    let mut found: Vec<(usize, usize, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for k in known {
        let key = model_key(k);
        if key == want || !key.ends_with(".mdl") || !seen.insert(key.clone()) {
            continue;
        }
        let other = file_stem(&key);
        // Cheap length filter before the distance.
        if other.len().abs_diff(stem.len()) > limit {
            continue;
        }
        let d = edit_distance(stem, other);
        if d > limit {
            continue;
        }
        found.push((d, edit_distance(&want, &key), k.trim().replace('\\', "/")));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    found.into_iter().take(max).map(|f| f.2).collect()
}

fn class_is(e: &Entity, classes: &[&str]) -> bool {
    let c = e.classname.trim();
    classes.iter().any(|x| c.eq_ignore_ascii_case(x))
}

const PHYSICS: &[&str] = &["prop_physics", "prop_physics_override", "prop_physics_multiplayer"];
const DYNAMIC: &[&str] = &["prop_dynamic", "prop_dynamic_override"];

fn int_key(e: &Entity, key: &str) -> Option<i64> {
    let v = e.get(key)?.trim();
    if v.is_empty() {
        return None;
    }
    v.parse::<i64>().ok().or_else(|| v.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f as i64))
}

/// CSEET: the scale of a prop, when it is not 1.
fn prop_scale(e: &Entity) -> Option<f64> {
    ["modelscale", "uniformscale"]
        .iter()
        .find_map(|k| e.get(k)?.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0 && (s - 1.0).abs() > 1e-3)
}

/// CSEET: scaled `prop_static`s in games whose static prop lump has no scale (stock SDK 2013: version 6): the
/// editor draws them scaled, the game at their own size.
pub(crate) fn check_static_scale(snap: &MapSnapshot, supported: bool, out: &mut Vec<Problem>) {
    if supported {
        return;
    }
    for r in &snap.entities {
        let e = &r.entity;
        if !class_is(e, &["prop_static"]) {
            continue;
        }
        let Some(s) = prop_scale(e) else { continue };
        let (id, scale) = (e.id.to_string(), format!("{}", (s * 1000.0).round() / 1000.0));
        let model = e.get("model").unwrap_or("").to_owned();
        out.push(
            problem(
                Severity::Warning,
                "static_prop_scale",
                format!(
                    "prop_static {id} ({model}) is scaled to {scale}, but this game cannot store the scale of static \
                     props: it appears at its normal size. Make it prop_dynamic_override"
                ),
                vec![ObjRef::Entity(e.id)],
                true,
            )
            .with_args(vec![id, model, "prop_dynamic_override".to_owned(), scale]),
        );
    }
}

/// Model fixer checks: needs [`CheckKnowledge::model_facts`]; without it nothing is reported.
pub(crate) fn check_models(snap: &MapSnapshot, k: &dyn CheckKnowledge, out: &mut Vec<Problem>) {
    let mut cache: HashMap<String, Option<ModelFacts>> = HashMap::new();
    for r in &snap.entities {
        let e = &r.entity;
        let Some(model) = e.get("model").map(str::trim).filter(|m| is_model_path(m)) else { continue };
        let path = model.replace('\\', "/");
        let Some(f) = *cache.entry(model_key(&path)).or_insert_with(|| k.model_facts(&path)) else { continue };
        let id = e.id.to_string();
        let obj = vec![ObjRef::Entity(e.id)];
        if class_is(e, &["prop_static"]) {
            if !f.compiler_keeps_static() {
                // CSEET: it was placed as a static prop, so it must stay where it is: a prop_physics on a wall or
                // shelf would fall when the map starts. Plain prop_dynamic refuses models with prop_data.
                let to = "prop_dynamic_override";
                out.push(
                    problem(
                        Severity::Error,
                        "static_physics_model",
                        format!("prop_static {id} uses {model}, a physics model: the compiler deletes it. Make it {to}"),
                        obj.clone(),
                        true,
                    )
                    .with_args(vec![id.clone(), model.to_owned(), to.to_owned()]),
                );
            } else if !f.static_prop {
                out.push(
                    problem(
                        Severity::Warning,
                        "static_not_staticprop",
                        format!(
                            "prop_static {id} uses {model}, which was not compiled with $staticprop: it can be lit and \
                             placed wrong. Make it prop_dynamic or recompile the model"
                        ),
                        obj.clone(),
                        true,
                    )
                    .with_args(vec![id.clone(), model.to_owned(), "prop_dynamic".to_owned()]),
                );
            }
        } else if class_is(e, PHYSICS) && !f.collision {
            out.push(
                problem(
                    Severity::Warning,
                    "physics_no_collision",
                    format!(
                        "{} {id} uses {model}, which has no collision model: the game removes it. Make it prop_dynamic",
                        e.classname
                    ),
                    obj.clone(),
                    true,
                )
                .with_args(vec![id.clone(), model.to_owned(), "prop_dynamic".to_owned()]),
            );
        }
        if let Some(skin) = int_key(e, "skin")
            && (skin < 0 || skin >= i64::from(f.skins.max(1)))
        {
            out.push(
                problem(
                    Severity::Warning,
                    "bad_skin",
                    format!("Entity {id} ({}) uses skin {skin}, {model} has {}", e.classname, f.skins.max(1)),
                    obj.clone(),
                    true,
                )
                .with_args(vec![id.clone(), model.to_owned(), skin.to_string(), f.skins.max(1).to_string()]),
            );
        }
        for key in ["body", "SetBodyGroup"] {
            let Some(body) = int_key(e, key) else { continue };
            if body < 0 || body as u64 >= f.bodies.max(1) {
                out.push(
                    problem(
                        Severity::Warning,
                        "bad_body",
                        format!(
                            "Entity {id} ({}) uses body {body} ({key}), {model} has {} body combinations",
                            e.classname,
                            f.bodies.max(1)
                        ),
                        obj.clone(),
                        true,
                    )
                    .with_args(vec![id.clone(), model.to_owned(), body.to_string(), f.bodies.max(1).to_string(), key.to_owned()]),
                );
            }
        }
    }
}

/// Every name something in the map refers to (lower case): output targets, every key value of every
/// entity except its own `targetname`, and the extra names the caller knows (instances). Values ending in
/// `*` are wildcards: their prefix is returned separately.
pub(crate) struct References {
    names: HashSet<String>,
    prefixes: Vec<String>,
}

impl References {
    pub(crate) fn collect<'a>(entities: impl Iterator<Item = &'a Entity>, extra: &[String]) -> Self {
        let mut names = HashSet::new();
        let mut prefixes = Vec::new();
        let mut add = |v: &str| {
            let v = v.trim().to_ascii_lowercase();
            if v.is_empty() {
                return;
            }
            if let Some(p) = v.strip_suffix('*') {
                prefixes.push(p.to_owned());
            }
            // A parent value may carry an attachment ("name,attachment").
            if let Some((n, _)) = v.split_once(',') {
                names.insert(n.trim().to_owned());
            }
            names.insert(v);
        };
        for e in entities {
            for c in &e.connections {
                add(&c.target);
                // Names passed as parameters (e.g. SetParent, target filters).
                add(&c.param);
            }
            for (k, v) in &e.props {
                if !k.eq_ignore_ascii_case("targetname") {
                    add(v);
                }
            }
        }
        for n in extra {
            add(n);
        }
        Self { names, prefixes }
    }

    pub(crate) fn uses(&self, name: &str) -> bool {
        let n = name.trim().to_ascii_lowercase();
        !n.is_empty() && (self.names.contains(&n) || self.prefixes.iter().any(|p| n.starts_with(p.as_str())))
    }
}

/// The kinds of edict conversions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdictConversion {
    DynamicToStatic,
    PhysicsToStatic,
    BrushToDetail,
    LightName,
    MergeLogicAuto,
}

impl EdictConversion {
    pub const ALL: [EdictConversion; 5] = [
        Self::DynamicToStatic,
        Self::PhysicsToStatic,
        Self::BrushToDetail,
        Self::LightName,
        Self::MergeLogicAuto,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::DynamicToStatic => "edict_dynamic_to_static",
            Self::PhysicsToStatic => "edict_physics_to_static",
            Self::BrushToDetail => "edict_brush_to_detail",
            Self::LightName => "edict_light_name",
            Self::MergeLogicAuto => "edict_merge_logic_auto",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.code() == code)
    }
}

/// Entities one conversion would change, and the edicts that saves (per [`estimate_edicts`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdictPlan {
    /// The entities changed (for a merge: every entity of every merged group, the kept one first).
    pub entities: Vec<Id>,
    /// Entities that would be deleted (merges).
    pub removed: usize,
    /// Edicts saved.
    pub saved: usize,
}

fn has_parent(e: &Entity) -> bool {
    e.get("parentname").is_some_and(|p| !p.trim().is_empty())
}

fn name_of(e: &Entity) -> Option<&str> {
    e.get("targetname").map(str::trim).filter(|n| !n.is_empty())
}

/// No outputs, no parent, and its name (if any) is used by nothing (not as a target, a parent or a value).
fn untouched(e: &Entity, refs: &References) -> bool {
    e.connections.is_empty() && !has_parent(e) && name_of(e).is_none_or(|n| !refs.uses(n))
}

fn costs_edict(class: &str, named: bool) -> bool {
    edict_free(class, named).is_none()
}

fn renders_plain(e: &Entity) -> bool {
    int_key(e, "rendermode").unwrap_or(0) == 0
        && int_key(e, "renderamt").is_none_or(|a| a >= 255)
        && int_key(e, "renderfx").unwrap_or(0) == 0
}

fn static_prop_safe(e: &Entity, static_ok: &dyn Fn(&str) -> Option<bool>) -> bool {
    let Some(model) = e.get("model").map(str::trim).filter(|m| is_model_path(m)) else { return false };
    static_ok(&model.replace('\\', "/")) == Some(true)
        && e.get("DefaultAnim").is_none_or(|a| a.trim().is_empty())
        && int_key(e, "StartDisabled").unwrap_or(0) == 0
        && int_key(e, "body").unwrap_or(0) == 0
        && int_key(e, "SetBodyGroup").unwrap_or(0) == 0
        && e.get("modelscale").is_none_or(|s| s.trim().parse::<f64>().is_ok_and(|v| (v - 1.0).abs() < 1e-6))
        && renders_plain(e)
}

/// What one conversion would change among `entities`. `static_ok` answers whether a model can be a
/// `prop_static` ([`ModelFacts::static_ok`]); `None` (unknown) is never treated as yes.
pub fn plan_edict_conversion(
    kind: EdictConversion,
    entities: &[&Entity],
    refs_extra: &[String],
    static_ok: &dyn Fn(&str) -> Option<bool>,
) -> EdictPlan {
    let refs = References::collect(entities.iter().copied(), refs_extra);
    plan_with_refs(kind, entities, &refs, static_ok)
}

fn plan_with_refs(
    kind: EdictConversion,
    entities: &[&Entity],
    refs: &References,
    static_ok: &dyn Fn(&str) -> Option<bool>,
) -> EdictPlan {
    let mut plan = EdictPlan::default();
    let mut sorted: Vec<&Entity> = entities.to_vec();
    sorted.sort_by_key(|e| e.id);
    match kind {
        EdictConversion::DynamicToStatic | EdictConversion::PhysicsToStatic => {
            let classes = if kind == EdictConversion::DynamicToStatic { DYNAMIC } else { PHYSICS };
            for e in sorted {
                if class_is(e, classes) && untouched(e, refs) && static_prop_safe(e, static_ok) {
                    plan.entities.push(e.id);
                    plan.saved += usize::from(costs_edict(&e.classname, name_of(e).is_some()));
                }
            }
        }
        EdictConversion::BrushToDetail => {
            for e in sorted {
                if !class_is(e, &["func_brush", "func_wall"]) || !untouched(e, refs) || !renders_plain(e) {
                    continue;
                }
                // func_brush "Solidity": 0 toggle, 1 never, 2 always. Never-solid and toggled brushes stay.
                let solid_ok = e.get("Solidity").is_none_or(|s| s.trim() == "2" || s.trim() == "0")
                    && int_key(e, "StartDisabled").unwrap_or(0) == 0
                    && int_key(e, "InputFilter").unwrap_or(0) == 0
                    && e.get("invert_exclusion").is_none_or(|v| v.trim() == "0" || v.trim().is_empty())
                    && e.get("excludednpc").is_none_or(|v| v.trim().is_empty());
                if solid_ok {
                    plan.entities.push(e.id);
                    plan.saved += usize::from(costs_edict(&e.classname, name_of(e).is_some()));
                }
            }
        }
        EdictConversion::LightName => {
            for e in sorted {
                let Some(n) = name_of(e) else { continue };
                if class_is(e, &["light", "light_spot"]) && e.connections.is_empty() && !has_parent(e) && !refs.uses(n) {
                    plan.entities.push(e.id);
                    plan.saved += usize::from(costs_edict(&e.classname, true) && !costs_edict(&e.classname, false));
                }
            }
        }
        EdictConversion::MergeLogicAuto => {
            let mut groups: HashMap<(String, String), Vec<&Entity>> = HashMap::new();
            for e in sorted {
                if !class_is(e, &["logic_auto"]) || name_of(e).is_some() || has_parent(e) || e.connections.is_empty() {
                    continue;
                }
                let flags = int_key(e, "spawnflags").unwrap_or(1).to_string();
                let global = e.get("globalstate").map(|g| g.trim().to_ascii_lowercase()).unwrap_or_default();
                groups.entry((flags, global)).or_default().push(e);
            }
            let mut keys: Vec<_> = groups.keys().cloned().collect();
            keys.sort();
            for k in keys {
                let g = &groups[&k];
                if g.len() < 2 {
                    continue;
                }
                plan.entities.extend(g.iter().map(|e| e.id));
                plan.removed += g.len() - 1;
                plan.saved += g.iter().skip(1).filter(|e| costs_edict(&e.classname, false)).count();
            }
        }
    }
    plan
}

/// Edict optimizer suggestions: one Info problem per conversion that changes something. `args`:
/// [entities changed, edicts saved, edicts used now, edicts after, entities removed].
pub(crate) fn check_edicts(snap: &MapSnapshot, k: &dyn CheckKnowledge, out: &mut Vec<Problem>) {
    let entities: Vec<&Entity> = snap.entities.iter().map(|r| &r.entity).collect();
    let cache: std::cell::RefCell<HashMap<String, Option<bool>>> = std::cell::RefCell::default();
    let static_ok = |m: &str| -> Option<bool> {
        *cache.borrow_mut().entry(model_key(m)).or_insert_with(|| k.model_facts(m).map(|f| f.static_ok()))
    };
    let mut used: Option<usize> = None;
    for kind in EdictConversion::ALL {
        let plan = plan_edict_conversion(kind, &entities, k.extra_target_names(), &static_ok);
        if plan.entities.is_empty() {
            continue;
        }
        let now = *used.get_or_insert_with(|| estimate_edicts(snap).used);
        let after = now.saturating_sub(plan.saved);
        let n = plan.entities.len();
        let message = match kind {
            EdictConversion::DynamicToStatic => format!("{n} prop_dynamic never move: make them prop_static"),
            EdictConversion::PhysicsToStatic => {
                format!("{n} prop_physics could be prop_static (they would no longer move or break)")
            }
            EdictConversion::BrushToDetail => format!("{n} func_brush/func_wall are always solid: make them func_detail"),
            EdictConversion::LightName => format!("{n} named lights have a name nothing uses: clear it"),
            EdictConversion::MergeLogicAuto => {
                format!("{n} logic_auto can be merged into {} ({} removed)", n - plan.removed, plan.removed)
            }
        };
        out.push(
            problem(
                Severity::Info,
                kind.code(),
                format!("{message}: saves {} edicts ({now} -> {after})", plan.saved),
                plan.entities.iter().map(|id| ObjRef::Entity(*id)).collect(),
                true,
            )
            .with_args(vec![
                n.to_string(),
                plan.saved.to_string(),
                now.to_string(),
                after.to_string(),
                plan.removed.to_string(),
            ]),
        );
    }
}

/// True for the codes whose fix only ever runs when asked one by one (not "Fix all").
pub fn manual_model_or_edict_fix(code: &str) -> bool {
    code == "missing_model" || code == "static_prop_scale" || EdictConversion::from_code(code).is_some()
}

impl Document {
    fn entity_ids_of(problem: &Problem) -> Vec<Id> {
        problem
            .objects
            .iter()
            .filter_map(|o| match o {
                ObjRef::Entity(id) => Some(*id),
                ObjRef::Solid(_) => None,
            })
            .collect()
    }

    /// Model fixer: changes the class of the given props (e.g. `prop_static` to `prop_dynamic`) and puts them
    /// in [`MODEL_FIX_VISGROUP`]. One undo step.
    pub fn convert_props(&mut self, ids: &[Id], class: &str) -> EditResult<usize> {
        let ids: Vec<Id> = ids.iter().copied().filter(|id| self.scene.entities.contains_key(id)).collect();
        if ids.is_empty() {
            return Ok(0);
        }
        self.tx(MODEL_FIX_LABEL, |doc| {
            let n = doc.set_entity_class(&ids, class)?;
            let objs: Vec<ObjRef> = ids.iter().map(|id| ObjRef::Entity(*id)).collect();
            doc.add_to_named_visgroup(MODEL_FIX_VISGROUP, &objs)?;
            Ok(n)
        })
    }

    /// Model fixer: sets `key` to `value` on the given props and puts them in [`MODEL_FIX_VISGROUP`].
    pub fn set_prop_key_fixed(&mut self, ids: &[Id], key: &str, value: &str) -> EditResult<usize> {
        let ids: Vec<Id> = ids.iter().copied().filter(|id| self.scene.entities.contains_key(id)).collect();
        if ids.is_empty() {
            return Ok(0);
        }
        self.tx(MODEL_FIX_LABEL, |doc| {
            for id in &ids {
                doc.update_entity(*id, |e| e.set(key, value));
            }
            let objs: Vec<ObjRef> = ids.iter().map(|id| ObjRef::Entity(*id)).collect();
            doc.add_to_named_visgroup(MODEL_FIX_VISGROUP, &objs)?;
            Ok(ids.len())
        })
    }

    pub(crate) fn fix_model_problem(&mut self, p: &Problem) -> EditResult<bool> {
        let ids = Self::entity_ids_of(p);
        match p.code {
            "static_physics_model" | "static_not_staticprop" | "physics_no_collision" | "static_prop_scale" => {
                let to = p.arg(2);
                if to.is_empty() {
                    return Ok(false);
                }
                Ok(self.convert_props(&ids, to)? > 0)
            }
            "bad_skin" => Ok(self.set_prop_key_fixed(&ids, "skin", "0")? > 0),
            "bad_body" => {
                let key = if p.arg(4).is_empty() { "body" } else { p.arg(4) };
                Ok(self.set_prop_key_fixed(&ids, key, "0")? > 0)
            }
            "missing_model" => {
                let Some(first) = p.arg(3).split('|').map(str::trim).find(|s| !s.is_empty()) else { return Ok(false) };
                let first = first.to_owned();
                Ok(self.set_prop_key_fixed(&ids, "model", &first)? > 0)
            }
            _ => Ok(false),
        }
    }

    /// Edict optimizer: what `kind` would change now, among the entities `only` (all when `None`).
    /// `static_ok` as in [`plan_edict_conversion`].
    pub fn plan_edicts(
        &self,
        kind: EdictConversion,
        only: Option<&[Id]>,
        static_ok: &dyn Fn(&str) -> Option<bool>,
    ) -> EdictPlan {
        let all: Vec<&Entity> = self.scene.entities.values().map(|n| &n.entity).collect();
        let refs = References::collect(all.iter().copied(), &[]);
        let candidates: Vec<&Entity> = match only {
            Some(o) => {
                let keep: HashSet<Id> = o.iter().copied().collect();
                all.iter().copied().filter(|e| keep.contains(&e.id)).collect()
            }
            None => all.clone(),
        };
        plan_with_refs(kind, &candidates, &refs, static_ok)
    }

    /// Edict optimizer: applies `kind` to the entities `only` (as checked again now; the model facts proven
    /// by the check are passed as `static_ok`) and puts the changed entities in [`EDICT_FIX_VISGROUP`].
    /// One undo step. Returns the plan applied.
    pub fn apply_edict_conversion(
        &mut self,
        kind: EdictConversion,
        only: Option<&[Id]>,
        static_ok: &dyn Fn(&str) -> Option<bool>,
    ) -> EditResult<EdictPlan> {
        let plan = self.plan_edicts(kind, only, static_ok);
        if plan.entities.is_empty() {
            return Ok(plan);
        }
        self.tx(EDICT_FIX_LABEL, |doc| {
            let mut kept: Vec<Id> = Vec::new();
            match kind {
                EdictConversion::DynamicToStatic | EdictConversion::PhysicsToStatic => {
                    for id in &plan.entities {
                        doc.update_entity(*id, |e| {
                            "prop_static".clone_into(&mut e.classname);
                            // A prop_static has no name; the name is used by nothing (checked).
                            while e.remove("targetname").is_some() {}
                        });
                    }
                    kept.clone_from(&plan.entities);
                }
                EdictConversion::BrushToDetail => {
                    for id in &plan.entities {
                        doc.update_entity(*id, |e| {
                            "func_detail".clone_into(&mut e.classname);
                            while e.remove("targetname").is_some() {}
                        });
                    }
                    kept.clone_from(&plan.entities);
                }
                EdictConversion::LightName => {
                    for id in &plan.entities {
                        doc.update_entity(*id, |e| while e.remove("targetname").is_some() {});
                    }
                    kept.clone_from(&plan.entities);
                }
                EdictConversion::MergeLogicAuto => {
                    // Groups again, by flags and global state, in id order: the first keeps every output.
                    let mut groups: HashMap<(String, String), Vec<Id>> = HashMap::new();
                    for id in &plan.entities {
                        let Some(n) = doc.scene.entities.get(id) else { continue };
                        let e = &n.entity;
                        let flags = int_key(e, "spawnflags").unwrap_or(1).to_string();
                        let global = e.get("globalstate").map(|g| g.trim().to_ascii_lowercase()).unwrap_or_default();
                        groups.entry((flags, global)).or_default().push(*id);
                    }
                    let mut remove: Vec<ObjRef> = Vec::new();
                    let mut keys: Vec<_> = groups.keys().cloned().collect();
                    keys.sort();
                    for k in keys {
                        let mut g = groups.remove(&k).unwrap_or_default();
                        g.sort_unstable();
                        if g.len() < 2 {
                            continue;
                        }
                        let mut outputs = Vec::new();
                        for id in &g[1..] {
                            if let Some(n) = doc.scene.entities.get(id) {
                                outputs.extend(n.entity.connections.iter().cloned());
                            }
                            remove.push(ObjRef::Entity(*id));
                        }
                        doc.update_entity(g[0], |e| e.connections.extend(outputs));
                        kept.push(g[0]);
                    }
                    if !remove.is_empty() {
                        doc.delete(&remove)?;
                    }
                }
            }
            let objs: Vec<ObjRef> = kept.iter().map(|id| ObjRef::Entity(*id)).collect();
            if !objs.is_empty() {
                doc.add_to_named_visgroup(EDICT_FIX_VISGROUP, &objs)?;
            }
            Ok(plan)
        })
    }

    pub(crate) fn fix_edict_problem(&mut self, p: &Problem) -> EditResult<bool> {
        let Some(kind) = EdictConversion::from_code(p.code) else { return Ok(false) };
        let ids = Self::entity_ids_of(p);
        // The check proved these models static-capable; nothing else is trusted from it.
        let proven: HashSet<Id> = ids.iter().copied().collect();
        let doc_models: HashSet<String> = ids
            .iter()
            .filter_map(|id| self.scene.entities.get(id))
            .filter(|n| proven.contains(&n.entity.id))
            .filter_map(|n| n.entity.get("model").map(model_key))
            .collect();
        let static_ok = |m: &str| Some(doc_models.contains(&model_key(m)));
        Ok(!self.apply_edict_conversion(kind, Some(&ids), &static_ok)?.entities.is_empty())
    }
}

/// One object as a dry run of fixes would change it.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectChange {
    pub object: ObjRef,
    /// Class before and after (entities); `None` after: deleted.
    pub class_before: Option<String>,
    pub class_after: Option<String>,
    /// Keys whose value changes: (key, before, after).
    pub keys: Vec<(String, Option<String>, Option<String>)>,
    /// Outputs before and after (entities).
    pub outputs_before: usize,
    pub outputs_after: usize,
    /// Faces whose texture changes (solids).
    pub faces: usize,
}

/// What fixing some problems would do, computed by applying them and undoing at once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixPreview {
    pub fixed: usize,
    pub edicts_before: usize,
    pub edicts_after: usize,
    pub changes: Vec<ObjectChange>,
}

fn key_changes(a: &Entity, b: &Entity) -> Vec<(String, Option<String>, Option<String>)> {
    let mut out = Vec::new();
    let mut keys: Vec<String> = a.props.iter().chain(&b.props).map(|(k, _)| k.to_ascii_lowercase()).collect();
    keys.sort();
    keys.dedup();
    for k in keys {
        let (x, y) = (a.get(&k).map(str::to_owned), b.get(&k).map(str::to_owned));
        if x != y {
            out.push((k, x, y));
        }
    }
    out
}

impl Document {
    /// Runs `f` and undoes it at once, leaving the document and its history as they were: a dry run.
    pub fn dry_run<T>(&mut self, f: impl FnOnce(&mut Self) -> EditResult<T>) -> EditResult<T> {
        if self.in_transaction() {
            return Err(crate::EditError::Invalid("another edit is in progress".to_owned()));
        }
        self.begin("Dry run");
        let r = f(self);
        self.cancel();
        r
    }

    /// Dry run of [`Document::fix_problems`]: what would change (classes, keys, outputs, deleted entities,
    /// retextured faces) and the edict estimate before and after. Nothing is changed.
    pub fn preview_fixes(&mut self, problems: &[Problem]) -> EditResult<FixPreview> {
        let mut objs: Vec<ObjRef> = Vec::new();
        for p in problems {
            objs.extend(p.objects.iter().copied());
            objs.extend(p.faces.iter().map(|f| ObjRef::Solid(f.solid)));
        }
        objs.sort_by_key(|o| match o {
            ObjRef::Entity(id) => (0, *id),
            ObjRef::Solid(id) => (1, *id),
        });
        objs.dedup();
        let ents_before: HashMap<Id, Entity> = objs
            .iter()
            .filter_map(|o| match o {
                ObjRef::Entity(id) => self.scene.entities.get(id).map(|n| (*id, n.entity.clone())),
                ObjRef::Solid(_) => None,
            })
            .collect();
        let solids_before: HashMap<Id, hp_vmf::Solid> = objs
            .iter()
            .filter_map(|o| match o {
                ObjRef::Solid(id) => self.scene.solids.get(id).map(|n| (*id, n.solid.clone())),
                ObjRef::Entity(_) => None,
            })
            .collect();
        let edicts_before = estimate_edicts(&MapSnapshot::capture(self)).used;
        self.dry_run(|doc| {
            let fixed = doc.fix_problems(problems)?;
            let edicts_after = estimate_edicts(&MapSnapshot::capture(doc)).used;
            let mut changes = Vec::new();
            for o in &objs {
                match o {
                    ObjRef::Entity(id) => {
                        let Some(a) = ents_before.get(id) else { continue };
                        let b = doc.scene.entities.get(id).map(|n| &n.entity);
                        let c = ObjectChange {
                            object: *o,
                            class_before: Some(a.classname.clone()),
                            class_after: b.map(|b| b.classname.clone()),
                            keys: b.map(|b| key_changes(a, b)).unwrap_or_default(),
                            outputs_before: a.connections.len(),
                            outputs_after: b.map_or(0, |b| b.connections.len()),
                            faces: 0,
                        };
                        if c.class_before != c.class_after || !c.keys.is_empty() || c.outputs_before != c.outputs_after {
                            changes.push(c);
                        }
                    }
                    ObjRef::Solid(id) => {
                        let (Some(a), Some(b)) = (solids_before.get(id), doc.scene.solids.get(id)) else { continue };
                        let faces = a
                            .sides
                            .iter()
                            .zip(&b.solid.sides)
                            .filter(|(x, y)| x.uaxis != y.uaxis || x.vaxis != y.vaxis || x.rotation != y.rotation)
                            .count();
                        if faces > 0 {
                            changes.push(ObjectChange {
                                object: *o,
                                class_before: None,
                                class_after: None,
                                keys: Vec::new(),
                                outputs_before: 0,
                                outputs_after: 0,
                                faces,
                            });
                        }
                    }
                }
            }
            Ok(FixPreview { fixed, edicts_before, edicts_after, changes })
        })
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;
    use hp_vmf::Connection;

    use super::*;
    use crate::limits::checks::check_snapshot;
    use crate::tests::{check_undo_redo, cube};
    use crate::Owner;

    struct K(HashMap<String, ModelFacts>, Vec<String>);
    impl CheckKnowledge for K {
        fn model_exists(&self, path: &str) -> Option<bool> {
            Some(self.0.contains_key(&model_key(path)))
        }
        fn model_facts(&self, path: &str) -> Option<ModelFacts> {
            self.0.get(&model_key(path)).copied()
        }
        fn model_suggestions(&self, path: &str) -> Vec<String> {
            suggest_models(path, self.1.iter().map(String::as_str), 3)
        }
    }

    fn facts() -> K {
        let st = ModelFacts { static_prop: true, collision: true, skins: 2, bodies: 4, ..ModelFacts::default() };
        let phys = ModelFacts { prop_data: true, collision: true, skins: 1, bodies: 1, ..ModelFacts::default() };
        let anim = ModelFacts { skins: 1, bodies: 1, ..ModelFacts::default() };
        let mut m = HashMap::new();
        m.insert("models/a/crate.mdl".to_owned(), st);
        m.insert("models/a/barrel.mdl".to_owned(), phys);
        m.insert("models/a/anim.mdl".to_owned(), anim);
        K(m, vec!["models/a/crate.mdl".into(), "models/b/barrel01.mdl".into(), "models/z/zzz.mdl".into()])
    }

    fn ent(doc: &mut Document, class: &str, kv: &[(&str, &str)]) -> Id {
        let kv: Vec<(String, String)> = kv.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        doc.create_point_entity(class, DVec3::ZERO, &kv).expect("entity")
    }

    fn run(doc: &Document) -> Vec<Problem> {
        check_snapshot(&MapSnapshot::capture(doc), &facts(), &crate::limits::checks::CheckOptions::default())
    }

    #[test]
    fn keyvalues_and_suggestions() {
        let mut f = ModelFacts::default();
        f.read_keyvalues("\"prop_data\" { \"base\" \"Wooden.Small\" \"allowstatic\" \"1\" }");
        assert!(f.prop_data && f.allow_static && f.compiler_keeps_static());
        f.read_keyvalues("prop_data { base Metal.Large }");
        assert!(f.prop_data && !f.compiler_keeps_static());
        let known = ["models/props/crate01.mdl", "models/other/crate01.mdl", "models/props/crate02.mdl", "models/x/tree.mdl"];
        let s = suggest_models("models/props_old/crate01.mdl", known, 3);
        assert_eq!(s[0], "models/props/crate01.mdl", "same name, closest folder first");
        assert_eq!(s[1], "models/other/crate01.mdl");
        assert!(s.contains(&"models/props/crate02.mdl".to_owned()));
        assert!(!s.iter().any(|x| x.contains("tree")));
        assert!(suggest_models("models/q.mdl", known, 3).is_empty());
    }

    #[test]
    fn model_problems_and_fixes() {
        let mut doc = Document::new_empty();
        let a = ent(&mut doc, "prop_static", &[("model", "models/a/barrel.mdl")]);
        let b = ent(&mut doc, "prop_static", &[("model", "models/a/anim.mdl")]);
        let c = ent(&mut doc, "prop_physics", &[("model", "models/a/anim.mdl")]);
        let d = ent(&mut doc, "prop_static", &[("model", "models/a/crate.mdl"), ("skin", "5"), ("body", "4")]);
        let m = ent(&mut doc, "prop_static", &[("model", "models/a/barrel01.mdl")]);
        let p = run(&doc);
        let get = |code: &str| p.iter().find(|x| x.code == code).unwrap_or_else(|| panic!("{code}")).clone();
        assert_eq!(get("static_physics_model").arg(2), "prop_dynamic_override");
        assert_eq!(get("static_not_staticprop").objects, vec![ObjRef::Entity(b)]);
        assert_eq!(get("physics_no_collision").objects, vec![ObjRef::Entity(c)]);
        assert_eq!(get("bad_skin").arg(3), "2");
        assert_eq!(get("bad_body").arg(3), "4");
        let missing = get("missing_model");
        assert!(missing.fixable);
        assert_eq!(missing.arg(3).split('|').next(), Some("models/b/barrel01.mdl"));
        assert!(crate::problems::Problem::manual_fix_only(&missing));
        check_undo_redo(&mut doc, |doc| assert!(doc.fix_problem(&get("static_physics_model")).expect("fix")));
        assert_eq!(doc.scene.entities[&a].entity.classname, "prop_dynamic_override", "it stays on its wall");
        let vg = doc.visgroup_by_name(MODEL_FIX_VISGROUP).expect("visgroup");
        assert!(doc.visgroup_members(vg).contains(&ObjRef::Entity(a)));
        for code in ["bad_skin", "bad_body", "static_not_staticprop", "physics_no_collision", "missing_model"] {
            assert!(doc.fix_problem(&get(code)).expect("fix"), "{code}");
        }
        assert_eq!(doc.scene.entities[&d].entity.get("skin"), Some("0"));
        assert_eq!(doc.scene.entities[&d].entity.get("body"), Some("0"));
        assert_eq!(doc.scene.entities[&b].entity.classname, "prop_dynamic");
        assert_eq!(doc.scene.entities[&c].entity.classname, "prop_dynamic");
        assert_eq!(doc.scene.entities[&m].entity.get("model"), Some("models/b/barrel01.mdl"));
        let left = run(&doc);
        for code in ["static_physics_model", "static_not_staticprop", "physics_no_collision", "bad_skin", "bad_body"] {
            assert!(!left.iter().any(|x| x.code == code), "{code}");
        }
    }

    #[test]
    fn scaled_static_props_are_reported_for_games_without_the_field() {
        use crate::limits::LimitProfile;
        let mut doc = Document::new_empty();
        let big = ent(&mut doc, "prop_static", &[("model", "models/a/crate.mdl"), ("modelscale", "1.5")]);
        ent(&mut doc, "prop_static", &[("model", "models/a/crate.mdl"), ("modelscale", "1.0")]);
        ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl"), ("modelscale", "2")]);
        let of = |doc: &Document, p: LimitProfile| -> Vec<Problem> {
            check_snapshot(&MapSnapshot::capture(doc), &facts(), &p.check_options())
                .into_iter()
                .filter(|x| x.code == "static_prop_scale")
                .collect()
        };
        assert!(of(&doc, LimitProfile::Gmod64).is_empty());
        let p = of(&doc, LimitProfile::Stock);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].objects, vec![ObjRef::Entity(big)]);
        assert!(p[0].manual_fix_only());
        assert!(doc.fix_problem(&p[0]).expect("fix"));
        assert_eq!(doc.scene.entities[&big].entity.get("modelscale"), Some("1.5"), "the size is kept");
        assert!(of(&doc, LimitProfile::Stock).is_empty());
    }

    #[test]
    fn edict_conversions_are_safe() {
        let mut doc = Document::new_empty();
        let free = ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl")]);
        let named_unused = ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl"), ("targetname", "deco")]);
        let referenced = ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl"), ("targetname", "door_prop")]);
        let child_parent = ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl"), ("targetname", "base")]);
        ent(&mut doc, "info_target", &[("parentname", "base")]);
        let wild = ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl"), ("targetname", "fx_01")]);
        let animated = ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl"), ("DefaultAnim", "idle")]);
        let not_static = ent(&mut doc, "prop_dynamic", &[("model", "models/a/anim.mdl")]);
        let with_output = ent(&mut doc, "prop_dynamic", &[("model", "models/a/crate.mdl")]);
        let relay = ent(&mut doc, "logic_relay", &[("targetname", "r")]);
        let out = Connection { output: "OnTrigger".into(), target: "door_prop".into(), input: "Kill".into(), ..Connection::default() };
        doc.add_connection(&[relay], &out).expect("c");
        let out2 = Connection { output: "OnUser1".into(), target: "fx_*".into(), input: "Kill".into(), ..Connection::default() };
        doc.add_connection(&[with_output], &out2).expect("c");
        let light = ent(&mut doc, "light", &[("targetname", "lamp")]);
        let used_light = ent(&mut doc, "light", &[("targetname", "switch")]);
        let o3 = Connection { output: "OnTrigger".into(), target: "switch".into(), input: "Toggle".into(), ..Connection::default() };
        doc.add_connection(&[relay], &o3).expect("c");
        let brush = doc.create_brush_entity("func_brush", &[], vec![cube(DVec3::ZERO, 64.0)]).expect("b");
        let never = doc
            .create_brush_entity("func_brush", &[("Solidity".into(), "1".into())], vec![cube(DVec3::splat(100.0), 32.0)])
            .expect("b");
        let au: Vec<Id> = (0..3).map(|_| ent(&mut doc, "logic_auto", &[("spawnflags", "1")])).collect();
        for (i, id) in au.iter().enumerate() {
            let c = Connection { output: "OnMapSpawn".into(), target: format!("t{i}"), input: "Enable".into(), ..Connection::default() };
            doc.add_connection(&[*id], &c).expect("c");
        }
        let _ = doc.create_solid(cube(DVec3::splat(500.0), 16.0), Owner::World);
        let p = run(&doc);
        let get = |code: &str| p.iter().find(|x| x.code == code).unwrap_or_else(|| panic!("{code}")).clone();
        let dyn_s = get("edict_dynamic_to_static");
        assert_eq!(dyn_s.objects, vec![ObjRef::Entity(free), ObjRef::Entity(named_unused)]);
        for id in [referenced, child_parent, wild, animated, not_static, with_output] {
            assert!(!dyn_s.objects.contains(&ObjRef::Entity(id)), "{id}");
        }
        assert_eq!(dyn_s.arg(1), "2", "2 edicts saved");
        assert_eq!(get("edict_light_name").objects, vec![ObjRef::Entity(light)]);
        assert!(!get("edict_light_name").objects.contains(&ObjRef::Entity(used_light)));
        assert_eq!(get("edict_brush_to_detail").objects, vec![ObjRef::Entity(brush)]);
        assert!(!get("edict_brush_to_detail").objects.contains(&ObjRef::Entity(never)));
        assert_eq!(get("edict_merge_logic_auto").arg(4), "2");
        assert!(dyn_s.manual_fix_only());
        let before = estimate_edicts(&MapSnapshot::capture(&doc)).used;
        let text = crate::tests::vmf(&doc);
        let pv = doc.preview_fixes(std::slice::from_ref(&dyn_s)).expect("preview");
        assert_eq!(crate::tests::vmf(&doc), text, "a dry run changes nothing");
        assert_eq!((pv.fixed, pv.edicts_before, pv.edicts_after), (1, before, before - 2));
        assert_eq!(pv.changes.len(), 2);
        assert_eq!(pv.changes[1].class_after.as_deref(), Some("prop_static"));
        assert!(pv.changes[1].keys.iter().any(|k| k.0 == "targetname" && k.2.is_none()));
        check_undo_redo(&mut doc, |doc| assert!(doc.fix_problem(&dyn_s).expect("fix")));
        assert_eq!(estimate_edicts(&MapSnapshot::capture(&doc)).used, before - 2);
        assert_eq!(doc.scene.entities[&named_unused].entity.classname, "prop_static");
        assert_eq!(doc.scene.entities[&named_unused].entity.get("targetname"), None);
        let vg = doc.visgroup_by_name(EDICT_FIX_VISGROUP).expect("vg");
        assert_eq!(doc.visgroup_members(vg).len(), 2);
        for code in ["edict_light_name", "edict_brush_to_detail"] {
            assert!(doc.fix_problem(&get(code)).expect("fix"));
        }
        assert_eq!(doc.scene.entities[&brush].entity.classname, "func_detail");
        assert_eq!(doc.scene.entities[&light].entity.get("targetname"), None);
        assert_eq!(doc.scene.entities[&used_light].entity.get("targetname"), Some("switch"));
        check_undo_redo(&mut doc, |doc| assert!(doc.fix_problem(&get("edict_merge_logic_auto")).expect("fix")));
        assert!(doc.scene.entities.contains_key(&au[0]));
        assert!(!doc.scene.entities.contains_key(&au[1]) && !doc.scene.entities.contains_key(&au[2]));
        assert_eq!(doc.scene.entities[&au[0]].entity.connections.len(), 3);
        // Stale problem: an output added since the check blocks the change.
        let mut doc2 = Document::new_empty();
        let x = ent(&mut doc2, "prop_dynamic", &[("model", "models/a/crate.mdl")]);
        let stale = run(&doc2).into_iter().find(|q| q.code == "edict_dynamic_to_static").expect("s");
        doc2.add_connection(&[x], &out2).expect("c");
        assert!(!doc2.fix_problem(&stale).expect("fix"));
        assert_eq!(doc2.scene.entities[&x].entity.classname, "prop_dynamic");
    }
}
