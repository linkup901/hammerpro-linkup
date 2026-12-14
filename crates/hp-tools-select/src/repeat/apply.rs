//! Reading and writing repeat groups in the document.

use std::cell::RefCell;
use std::collections::HashMap;

use glam::DVec3;
use hp_app::AppState;
use hp_app::state::ModelState;
use hp_editor::{Document, EditError, Id, ObjRef, SelectOp};
use hp_vmf::{EditorInfo, Entity};

use super::{
    AxisRange, AxisStep, Budget, ModelFrame, Placement, REPEAT_DATA, REPEAT_KEY, REPEAT_OF, RepeatMeta, RepeatOptions,
    SkinMode, VISGROUP_PREFIX, placements, steps_for, tiling_length, total_count,
};

/// A prop to repeat: a single model entity, or the source of an existing repeat group with its copies.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub id: Id,
    pub uid: Option<String>,
    pub meta: RepeatMeta,
    pub copies: Vec<Id>,
}

fn editor_value<'a>(e: &'a EditorInfo, key: &str) -> Option<&'a str> {
    e.extra_props.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
}

fn is_repeat_key(k: &str) -> bool {
    [REPEAT_KEY, REPEAT_DATA, REPEAT_OF].iter().any(|r| k.eq_ignore_ascii_case(r))
}

/// A point entity with a .mdl model: prop_static, prop_dynamic, prop_physics or any other model entity.
pub fn is_model_entity(e: &Entity) -> bool {
    e.solids.is_empty() && e.get("model").is_some_and(|m| m.trim().to_ascii_lowercase().ends_with(".mdl"))
}

pub fn uid_of(doc: &Document, id: Id) -> Option<String> {
    editor_value(&doc.scene().entity(id)?.entity.editor, REPEAT_KEY).map(str::to_owned)
}

pub fn owner_of(doc: &Document, id: Id) -> Option<String> {
    editor_value(&doc.scene().entity(id)?.entity.editor, REPEAT_OF).map(str::to_owned)
}

pub fn sources(doc: &Document) -> Vec<Id> {
    let mut out: Vec<Id> = doc
        .scene()
        .entities()
        .values()
        .filter(|n| editor_value(&n.entity.editor, REPEAT_KEY).is_some())
        .map(|n| n.entity.id)
        .collect();
    out.sort_unstable();
    out
}

pub fn copies_of(doc: &Document, uid: &str) -> Vec<Id> {
    let mut out: Vec<Id> = doc
        .scene()
        .entities()
        .values()
        .filter(|n| editor_value(&n.entity.editor, REPEAT_OF) == Some(uid))
        .map(|n| n.entity.id)
        .collect();
    out.sort_unstable();
    out
}

fn next_uid(doc: &Document) -> String {
    let max = sources(doc).into_iter().filter_map(|s| uid_of(doc, s)?.parse::<u64>().ok()).max().unwrap_or(0);
    (max + 1).to_string()
}

/// The source of the repeat group `id` belongs to (itself for a source).
pub fn source_of(doc: &Document, id: Id) -> Option<Id> {
    if uid_of(doc, id).is_some() {
        return Some(id);
    }
    let uid = owner_of(doc, id)?;
    sources(doc).into_iter().find(|s| uid_of(doc, *s).as_deref() == Some(uid.as_str()))
}

pub fn read(doc: &Document, id: Id) -> Option<Source> {
    let n = doc.scene().entity(id)?;
    if !is_model_entity(&n.entity) {
        return None;
    }
    match editor_value(&n.entity.editor, REPEAT_KEY) {
        Some(uid) => {
            let meta = editor_value(&n.entity.editor, REPEAT_DATA).and_then(RepeatMeta::decode).unwrap_or_default();
            Some(Source { id, uid: Some(uid.to_owned()), meta, copies: copies_of(doc, uid) })
        }
        None => Some(Source { id, uid: None, meta: RepeatMeta::default(), copies: Vec::new() }),
    }
}

/// The prop to repeat for a selection: one model entity alone, or the members of one repeat group (any of
/// them, the whole group or a part of it). None for anything else (brushes, several unrelated props).
pub fn find(doc: &Document, objs: &[ObjRef]) -> Option<Source> {
    let scene = doc.scene();
    if objs.is_empty() || !scene.expand_solids(objs).is_empty() {
        return None;
    }
    let ents = scene.expand_entities(objs);
    let first = *ents.first()?;
    if ents.len() == 1 {
        let src = source_of(doc, first).unwrap_or(first);
        return read(doc, src);
    }
    let src = source_of(doc, first)?;
    ents.iter().all(|e| source_of(doc, *e) == Some(src)).then(|| read(doc, src)).flatten()
}

/// The repeat options saved in the settings (Transform menu of the selection tool).
pub fn options_from_settings(state: &AppState, seed: u64) -> RepeatOptions {
    let s = &state.settings.selection;
    RepeatOptions {
        gap: s.repeat_gap,
        skins: SkinMode::from_id(&s.repeat_skins).unwrap_or_default(),
        flip: s.repeat_flip,
        jitter_deg: s.repeat_jitter_deg,
        keep_keyvalues: s.repeat_keep_keyvalues,
        merge: s.repeat_merge,
        seed,
        keep_level: s.repeat_keep_level,
    }
    .clamped()
}

thread_local! {
    static TILING: RefCell<HashMap<String, [Option<f64>; 3]>> = RefCell::new(HashMap::new());
}

fn mesh_tiling(state: &AppState, model: &str) -> [Option<f64>; 3] {
    let key = model.trim().to_ascii_lowercase();
    if let Some(t) = TILING.with(|c| c.borrow().get(&key).copied()) {
        return t;
    }
    let t = hp_app::foliage::model_info(state.assets.fs(), model)
        .and_then(|info| info.mesh.clone())
        .map(|mesh| [0, 1, 2].map(|k| tiling_length(&mesh.verts, k)))
        .unwrap_or([None; 3]);
    if state.assets.fs().is_some() {
        TILING.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 512 {
                c.clear();
            }
            c.insert(key, t);
        });
    }
    t
}

/// What a model frame needs from the document and the model.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameInfo {
    pub frame: ModelFrame,
    pub model: String,
    pub class: String,
    pub skins: u32,
    pub base_skin: u32,
}

pub fn frame(state: &mut AppState, id: Id) -> Result<FrameInfo, String> {
    let e = state.doc.scene().entity(id).ok_or("the prop was removed")?.entity.clone();
    let model = e.get("model").map(str::trim).filter(|m| !m.is_empty()).ok_or("the entity has no model")?.to_owned();
    let info = match state.assets.model_info(&model) {
        ModelState::Ready(i) => i,
        ModelState::Loading => return Err(format!("{model} is still loading, try again")),
        ModelState::Failed(why) => return Err(format!("{model}: {why}")),
    };
    let (mut min, mut max) = (info.bounds_min, info.bounds_max);
    if !(max - min).cmpgt(DVec3::splat(1e-3)).any()
        && let (Some(a), Some(b)) = (info.hull_min, info.hull_max)
    {
        (min, max) = (a, b);
    }
    if !(max - min).cmpgt(DVec3::splat(1e-3)).any() {
        return Err(format!("{model} has empty bounds"));
    }
    let scale = e.get("modelscale").and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| s.is_finite() && *s > 0.0);
    let frame = ModelFrame {
        origin: e.origin().unwrap_or(DVec3::ZERO),
        angles: e.angles().unwrap_or(DVec3::ZERO),
        scale: scale.unwrap_or(1.0),
        min,
        max,
        tiling: mesh_tiling(state, &model),
    };
    let base_skin = e.get("skin").and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0);
    Ok(FrameInfo { frame, model, class: e.classname.clone(), skins: info.skins.max(1), base_skin })
}

/// Everything a repeat will do, computed before any change.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub source: Id,
    pub uid: Option<String>,
    pub info: FrameInfo,
    pub steps: [AxisStep; 3],
    pub ranges: [AxisRange; 3],
    pub options: RepeatOptions,
    pub placements: Vec<Placement>,
    pub old_copies: Vec<Id>,
    pub budget: Budget,
}

impl Planned {
    pub fn label(&self) -> String {
        super::label(&self.steps, &self.ranges)
    }
}

pub fn plan(state: &mut AppState, src: &Source, ranges: [AxisRange; 3], options: RepeatOptions) -> Result<Planned, String> {
    let options = options.clamped();
    let info = frame(state, src.id)?;
    let steps = steps_for(&info.frame, &options);
    let ranges = ranges.map(|r| AxisRange::new(r.lo, r.hi));
    let total = total_count(&ranges);
    if total > super::MAX_COPIES {
        return Err(format!("{total} copies is more than {} at once", super::MAX_COPIES));
    }
    let placements = placements(&info.frame, &steps, &ranges, &options, info.skins, info.base_skin);
    let adding = placements.len() as i64 - src.copies.len() as i64;
    let profile = hp_app::runtime::HealthRuntime::profile_for(state);
    let budget = super::budget(&state.doc, &info.class, adding, profile);
    Ok(Planned {
        source: src.id,
        uid: src.uid.clone(),
        info,
        steps,
        ranges,
        options,
        placements,
        old_copies: src.copies.clone(),
        budget,
    })
}

fn copy_keyvalues(src: &Entity, keep: bool) -> Vec<(String, String)> {
    const SKIP: [&str; 5] = ["origin", "angles", "classname", "hammerid", "id"];
    const MINIMAL: [&str; 4] = ["model", "modelscale", "skin", "solid"];
    src.props
        .iter()
        .filter(|(k, _)| {
            let k = k.to_ascii_lowercase();
            !SKIP.contains(&k.as_str()) && (keep || MINIMAL.contains(&k.as_str()))
        })
        .cloned()
        .collect()
}

fn visgroup_for(doc: &mut Document, name: &str) -> Result<Id, EditError> {
    if let Some(g) = doc.scene().visgroups().iter().find(|g| g.name == name) {
        return Ok(g.id);
    }
    doc.create_visgroup(name, None, &[])
}

/// Writes a plan: removes the old copies, creates the new ones linked to the source, groups them with it
/// and puts them in the visgroup "Repeated: <model>". Not a transaction: the caller wraps it in one.
pub fn write(doc: &mut Document, p: &Planned) -> Result<Vec<Id>, EditError> {
    let src = doc.scene().entity(p.source).ok_or(EditError::NotFound(ObjRef::Entity(p.source)))?.entity.clone();
    let old: Vec<ObjRef> =
        p.old_copies.iter().copied().filter(|id| doc.scene().entity(*id).is_some()).map(ObjRef::Entity).collect();
    if !old.is_empty() {
        doc.delete(&old)?;
    }
    let uid = match &p.uid {
        Some(u) => u.clone(),
        None => next_uid(doc),
    };
    let meta = RepeatMeta { ranges: p.ranges, options: p.options.clone() }.encode();
    doc.edit_entity(p.source, |e| {
        e.editor.extra_props.retain(|(k, _)| !is_repeat_key(k));
        e.editor.extra_props.push((REPEAT_KEY.to_owned(), uid.clone()));
        e.editor.extra_props.push((REPEAT_DATA.to_owned(), meta.clone()));
    })?;
    let base = copy_keyvalues(&src, p.options.keep_keyvalues);
    let mut ids = Vec::with_capacity(p.placements.len());
    for pl in &p.placements {
        let mut kv = base.clone();
        if let Some(s) = pl.skin {
            kv.retain(|(k, _)| !k.eq_ignore_ascii_case("skin"));
            kv.push(("skin".to_owned(), s.to_string()));
        }
        kv.push(("angles".to_owned(), hp_vmf::fmt_vec3(pl.angles)));
        ids.push(doc.create_point_entity(&src.classname, pl.origin, &kv)?);
    }
    let group = doc.scene().object_group(ObjRef::Entity(p.source));
    let color = src.editor.color;
    for id in &ids {
        doc.edit_entity(*id, |e| {
            e.editor.color = color;
            e.editor.extra_props.push((REPEAT_OF.to_owned(), uid.clone()));
            if let Some(g) = group {
                e.editor.group_id = Some(g);
            }
        })?;
    }
    let mut all = vec![ObjRef::Entity(p.source)];
    all.extend(ids.iter().copied().map(ObjRef::Entity));
    if group.is_none() && !ids.is_empty() {
        doc.group(&all)?;
    }
    let vg = visgroup_for(doc, &format!("{VISGROUP_PREFIX}{}", p.info.model))?;
    doc.add_to_visgroup(vg, &all)?;
    doc.select(&all, SelectOp::Replace);
    Ok(ids)
}

/// "Merge into one model": selects the pieces and opens the Combine props window on them (the same
/// path as Tools > Props > Combine props). Only prop_static can be combined.
pub fn request_merge(state: &mut AppState, ids: &[Id]) -> Result<(), String> {
    let scene = state.doc.scene();
    let ok = ids.len() >= 2
        && ids.iter().all(|id| {
            scene.entity(*id).is_some_and(|n| n.entity.classname.eq_ignore_ascii_case("prop_static"))
        });
    if !ok {
        return Err("merging needs two or more prop_static pieces".to_owned());
    }
    let objs: Vec<ObjRef> = ids.iter().copied().map(ObjRef::Entity).collect();
    state.doc.select(&objs, SelectOp::Replace);
    state.runtime.lab.combine_open = true;
    Ok(())
}

/// Plans and writes a repeat in one undo step.
pub fn apply(
    state: &mut AppState,
    src: &Source,
    ranges: [AxisRange; 3],
    options: RepeatOptions,
    label: &str,
) -> Result<(Planned, Vec<Id>), String> {
    let p = plan(state, src, ranges, options)?;
    let ids = state.doc.transaction(label, |doc| write(doc, &p)).map_err(|e| e.to_string())?;
    Ok((p, ids))
}
