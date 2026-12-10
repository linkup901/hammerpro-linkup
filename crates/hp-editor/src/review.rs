//! CSEET (ported from the Map Audit Tool's review visgroups and model manifest, made generic):
//!
//! - review visgroups: the objects and faces flagged by one problem check go into a named visgroup
//!   (one undo step), so they can be isolated, hidden or walked through in Hammer and Hammer Pro;
//! - "Fixed checks": the objects an automatic fix changed can be recorded in a visgroup, so a reviewer
//!   can check what the fix did;
//! - model inventory: every model the map's entities use, with counts per class and per prop_static.
//!
//! Nothing here depends on a game or a mod: names, paths and limits come from the map and the caller.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::problems::Problem;
use crate::selection::ObjRef;
use crate::{Document, EditError, EditResult, Id};

/// Visgroup that receives the objects changed by an automatic fix when that option is on.
pub const FIXED_CHECKS_VISGROUP: &str = "Fixed checks";

/// Default review visgroup name for the problems of one check (`code`).
pub fn default_review_visgroup(code: &str) -> String {
    match code {
        "nodraw_sliver" => "MUST CHECK GAP".to_owned(),
        "texture_seam" | "disp_power_seam" => "MUST CHECK SEAM".to_owned(),
        "floating_object" | "sunk_object" => "MUST CHECK GROUND".to_owned(),
        "overlapping_objects" => "MUST CHECK OVERLAP".to_owned(),
        "static_not_staticprop" | "static_physics_model" | "physics_no_collision" => "MUST RECOMPILE MODEL".to_owned(),
        c => {
            let words = c.trim().replace(['_', '-'], " ").to_ascii_uppercase();
            if words.is_empty() { "MUST CHECK".to_owned() } else { format!("MUST CHECK {words}") }
        }
    }
}

/// One model used by the map: how often, by which classes, and by which entities.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelUse {
    /// The model path as the map spells it first (slashes made forward), e.g. `models/props/crate.mdl`.
    pub path: String,
    /// Entities that use it.
    pub count: usize,
    /// Of those, `prop_static` entities (each one is a static prop the compiler must place).
    pub static_count: usize,
    /// Count per entity class, sorted by class name.
    pub classes: BTreeMap<String, usize>,
    /// The entities, in id order.
    pub entities: Vec<Id>,
}

/// Lower-case, forward slashes, trimmed: the key two spellings of one model path share.
pub fn model_key(path: &str) -> String {
    path.trim().replace('\\', "/").trim_start_matches('/').to_ascii_lowercase()
}

/// True for a value that names a studio model (`*.mdl`).
pub fn is_model_path(path: &str) -> bool {
    let p = path.trim();
    p.len() > 4 && p.get(p.len() - 4..).is_some_and(|e| e.eq_ignore_ascii_case(".mdl"))
}

impl Document {
    /// Every studio model the map's entities use (their `model` key), most used first.
    pub fn model_inventory(&self) -> Vec<ModelUse> {
        let mut by_key: HashMap<String, ModelUse> = HashMap::new();
        let mut ids: Vec<Id> = self.scene.entities.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let Some(n) = self.scene.entities.get(&id) else { continue };
            let Some(model) = n.entity.get("model").filter(|m| is_model_path(m)) else { continue };
            let u = by_key
                .entry(model_key(model))
                .or_insert_with(|| ModelUse { path: model.trim().replace('\\', "/"), ..ModelUse::default() });
            let class = n.entity.classname.trim().to_ascii_lowercase();
            u.count += 1;
            if class == "prop_static" {
                u.static_count += 1;
            }
            *u.classes.entry(class).or_default() += 1;
            u.entities.push(id);
        }
        let mut out: Vec<ModelUse> = by_key.into_values().collect();
        out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| model_key(&a.path).cmp(&model_key(&b.path))));
        out
    }

    /// The objects a set of problems points at: their objects and the solids owning their faces, each once,
    /// only those still in the map.
    pub fn problem_members(&self, problems: &[Problem]) -> Vec<ObjRef> {
        let mut seen: HashSet<ObjRef> = HashSet::new();
        let mut out = Vec::new();
        for p in problems {
            let faces = p.faces.iter().map(|f| ObjRef::Solid(f.solid));
            for o in p.objects.iter().copied().chain(faces) {
                if self.scene.contains(o) && seen.insert(o) {
                    out.push(o);
                }
            }
        }
        out
    }

    /// Adds `objs` to the visgroup called `name` (any level, case ignored), creating it at the top level
    /// when there is none. Part of the caller's undo step when one is open. Returns (visgroup, objects added).
    pub fn add_to_named_visgroup(&mut self, name: &str, objs: &[ObjRef]) -> EditResult<(Id, usize)> {
        let name = crate::ops::visgroup::clean_visgroup_name(name);
        if name.is_empty() {
            return Err(EditError::Invalid("a visgroup needs a name".to_owned()));
        }
        self.tx("Add to visgroup", |doc| {
            let id = match doc.visgroup_by_name(&name) {
                Some(id) => id,
                None => doc.create_visgroup(&name, None, &[])?,
            };
            Ok((id, doc.add_to_visgroup_unchecked(id, objs)))
        })
    }

    /// Puts what `problems` flag (objects, and the solids of flagged faces) into the visgroup `name`, as one
    /// undo step. Returns (visgroup, objects that were not in it yet).
    pub fn review_visgroup(&mut self, problems: &[Problem], name: &str) -> EditResult<(Id, usize)> {
        let objs = self.problem_members(problems);
        if objs.is_empty() {
            return Err(EditError::Nothing("the problems point at no object or face of the map"));
        }
        self.tx("Review visgroup", |doc| doc.add_to_named_visgroup(name, &objs))
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;
    use crate::problems::Severity;
    use crate::selection::FaceRef;
    use crate::tests::{check_undo_redo, cube};
    use crate::{Owner, ProblemAssets, ProblemContext};

    fn prop(doc: &mut Document, class: &str, model: &str, x: f64) -> Id {
        doc.create_point_entity(class, DVec3::new(x, 0.0, 0.0), &[("model".to_owned(), model.to_owned())])
            .expect("prop")
    }

    #[test]
    fn default_names() {
        assert_eq!(default_review_visgroup("nodraw_sliver"), "MUST CHECK GAP");
        assert_eq!(default_review_visgroup("texture_seam"), "MUST CHECK SEAM");
        assert_eq!(default_review_visgroup("floating_object"), "MUST CHECK GROUND");
        assert_eq!(default_review_visgroup("missing_model"), "MUST CHECK MISSING MODEL");
        assert_eq!(default_review_visgroup(""), "MUST CHECK");
    }

    #[test]
    fn inventory_counts_models_per_class() {
        let mut doc = Document::new_empty();
        prop(&mut doc, "prop_static", "models/props/Crate.mdl", 0.0);
        prop(&mut doc, "prop_static", "models\\props\\crate.MDL", 64.0);
        prop(&mut doc, "prop_physics", "models/props/crate.mdl", 128.0);
        prop(&mut doc, "prop_dynamic", "models/props/door.mdl", 192.0);
        prop(&mut doc, "env_sprite", "sprites/glow.vmt", 256.0);
        doc.create_point_entity("info_target", DVec3::ZERO, &[]).expect("target");
        let inv = doc.model_inventory();
        assert_eq!(inv.len(), 2, "{inv:?}");
        assert_eq!(inv[0].path, "models/props/Crate.mdl");
        assert_eq!((inv[0].count, inv[0].static_count), (3, 2));
        assert_eq!(inv[0].classes.get("prop_physics"), Some(&1));
        assert_eq!(inv[0].entities.len(), 3);
        assert_eq!((inv[1].count, inv[1].static_count), (1, 0));
        assert_eq!(model_key(" \\Models\\A.MDL"), "models/a.mdl");
        assert!(is_model_path("a.MDL") && !is_model_path(".mdl") && !is_model_path("a.vmt"));
    }

    #[test]
    fn review_visgroup_takes_objects_and_face_solids_in_one_step() {
        let mut doc = Document::new_empty();
        let a = doc.create_solid(cube(DVec3::ZERO, 64.0), Owner::World).expect("a");
        let b = doc.create_solid(cube(DVec3::new(128.0, 0.0, 0.0), 64.0), Owner::World).expect("b");
        let e = prop(&mut doc, "prop_static", "models/a.mdl", 300.0);
        let mut p = Problem::new(Severity::Warning, "nodraw_sliver", "x".into(), vec![ObjRef::Entity(e)], false);
        p.faces = vec![FaceRef { solid: a, side: 0 }, FaceRef { solid: a, side: 1 }, FaceRef { solid: 9999, side: 0 }];
        assert_eq!(doc.problem_members(std::slice::from_ref(&p)), [ObjRef::Entity(e), ObjRef::Solid(a)]);
        let (id, n) = check_undo_redo(&mut doc, |d| d.review_visgroup(std::slice::from_ref(&p), "MUST CHECK GAP"))
            .expect("visgroup");
        assert_eq!(n, 2);
        assert_eq!(doc.visgroup_by_name("must check gap"), Some(id));
        let members = doc.visgroup_members(id);
        assert!(members.contains(&ObjRef::Solid(a)) && members.contains(&ObjRef::Entity(e)));
        assert!(!members.contains(&ObjRef::Solid(b)));
        // Again into the same group: reused, nothing new.
        let (again, n) = doc.review_visgroup(std::slice::from_ref(&p), "MUST CHECK GAP").expect("again");
        assert_eq!((again, n), (id, 0));
        assert!(doc.review_visgroup(&[], "X").is_err());
        assert!(doc.review_visgroup(std::slice::from_ref(&p), " \" ").is_err());
    }

    #[test]
    fn fixed_checks_visgroup_gets_what_the_fix_changed() {
        let mut doc = Document::new_empty();
        let e = doc.create_point_entity("logic_relay", DVec3::ZERO, &[]).expect("relay");
        doc.tx("Add output", |d| {
            d.update_entity(e, |ent| {
                ent.connections.push(hp_vmf::Connection {
                    output: "OnTrigger".into(),
                    target: "nobody_has_this_name".into(),
                    input: "Kill".into(),
                    ..Default::default()
                })
            });
            Ok(())
        })
        .expect("output");
        let problems = doc.check_problems_full(&ProblemContext::default(), &ProblemAssets::default());
        let fixable: Vec<Problem> =
            problems.into_iter().filter(|p| p.fixable && p.code == "missing_output_target").collect();
        assert!(!fixable.is_empty());
        let n = check_undo_redo(&mut doc, |d| d.fix_problems_into(&fixable, Some(FIXED_CHECKS_VISGROUP))).expect("fix");
        assert_eq!(n, fixable.len());
        let id = doc.visgroup_by_name(FIXED_CHECKS_VISGROUP).expect("fixed checks");
        assert_eq!(doc.visgroup_members(id), [ObjRef::Entity(e)]);
        doc.undo();
        assert!(doc.visgroup_by_name(FIXED_CHECKS_VISGROUP).is_none(), "fix and visgroup are one undo step");
    }
}
