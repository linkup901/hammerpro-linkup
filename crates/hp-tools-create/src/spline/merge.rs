//! Merge a model fence into one compiled model through the Combine props flow.

use hp_app::runtime::CombineTarget;
use hp_app::state::AppState;
use hp_editor::prop_export::merge_prop_keys;
use hp_editor::{Document, Id, ObjRef, SelectOp};

use super::model::{FenceStyle, Mode, SplineMeta};
use super::store;

pub const MODEL_FOLDER: &str = "hammerpro/combined";

/// True when the spline asks for its generated models to be merged into one.
pub fn wants_merge(meta: &SplineMeta) -> bool {
    meta.merge_model && meta.mode == Mode::Fence && meta.fence == FenceStyle::Model
}

/// Hidden visgroup that keeps the original pieces of one spline.
pub fn visgroup_name(uid: &str) -> String {
    format!("Spline {uid} (merged originals)")
}

/// Model path (under models/, no extension) of the merged model.
pub fn model_name(meta: &SplineMeta, uid: &str) -> String {
    let name = meta.merge_name.trim().trim_start_matches("models/").trim_end_matches(".mdl");
    if name.is_empty() {
        let uid: String = uid.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        format!("{MODEL_FOLDER}/spline_{uid}")
    } else {
        name.to_owned()
    }
}

/// The generated model pieces (prop entities) among the outputs of a spline.
pub fn pieces(doc: &Document, outputs: &[ObjRef]) -> Vec<Id> {
    outputs
        .iter()
        .filter_map(|o| match *o {
            ObjRef::Entity(id) => doc
                .scene()
                .entity(id)
                .filter(|n| {
                    n.entity.classname.to_ascii_lowercase().starts_with("prop_") && n.entity.get("model").is_some()
                })
                .map(|_| id),
            ObjRef::Solid(_) => None,
        })
        .collect()
}

/// Checks the Combine props requirements: at least two pieces, all prop_static, same lighting flags.
pub fn check(doc: &Document, ids: &[Id]) -> Result<(), String> {
    if ids.len() < 2 {
        return Err(format!(
            "merge into one model: the fence made {} model piece(s); at least two are needed",
            ids.len()
        ));
    }
    let mut props = Vec::with_capacity(ids.len());
    for id in ids {
        let node = doc.scene().entity(*id).ok_or_else(|| format!("merge into one model: entity {id} is missing"))?;
        if !node.entity.classname.eq_ignore_ascii_case("prop_static") {
            return Err(format!(
                "merge into one model needs prop_static pieces, but entity {id} is a {}; set the prop class to \
                 prop_static",
                node.entity.classname
            ));
        }
        props.push(node.entity.props.as_slice());
    }
    let merged = merge_prop_keys(&props);
    if !merged.conflicts.is_empty() {
        return Err(format!(
            "merge into one model: the pieces have different lighting flags ({}); give them the same values",
            merged.conflicts.join(", ")
        ));
    }
    Ok(())
}

/// What the Combine props flow needs to merge the pieces of the spline at `anchor`.
pub fn target(doc: &Document, anchor: Id) -> Result<(Vec<Id>, CombineTarget), String> {
    let entry = store::read(doc, anchor).ok_or_else(|| format!("entity {anchor} is not a spline"))?;
    let ids = pieces(doc, &entry.outputs);
    check(doc, &ids)?;
    let target = CombineTarget {
        model: model_name(&entry.meta, &entry.uid),
        visgroup: visgroup_name(&entry.uid),
        owner: Some(anchor),
    };
    Ok((ids, target))
}

/// Selects the generated pieces and opens the Combine props dialog for them.
/// Returns the number of pieces.
pub fn request(state: &mut AppState, anchor: Id) -> Result<usize, String> {
    let (ids, target) = target(&state.doc, anchor)?;
    let refs: Vec<ObjRef> = ids.iter().map(|id| ObjRef::Entity(*id)).collect();
    state.doc.select(&refs, SelectOp::Replace);
    state.runtime.lab.combine_target = Some(target);
    state.runtime.lab.combine_open = true;
    Ok(ids.len())
}

/// Editor keys and group that make a merged prop an output of the spline at `anchor`,
/// so that the next regeneration replaces it.
pub fn owner_tag(doc: &Document, anchor: Id) -> Option<(Vec<(String, String)>, Option<Id>)> {
    let uid = store::anchor_uid(doc, anchor)?;
    let group = doc.scene().object_group(ObjRef::Entity(anchor));
    Some((vec![(store::OWNER_KEY.to_owned(), uid)], group))
}
