//! CSEET Deform mode, document side: the deform block stored on a prop and the bake queue.
//!
//! Keys: `cseet_deform` (hp_deform::DeformParams::to_kv), `cseet_deform_model` (the original
//! model) and `cseet_deform_baked` (hash of the baked model in use). Editing the deform puts the
//! original model back, so the editor previews the new deform at once, and queues a bake.

use hp_deform::DeformParams;
use hp_deform::params::{KEY, KEY_BAKED, KEY_MODEL};
use hp_editor::Id;

use crate::runtime::DeformBakeRequest;
use crate::state::AppState;

pub const UNDO_SET: &str = "Deform";
pub const UNDO_CLEAR: &str = "Clear deform";

/// The deform block stored on an entity.
pub fn stored(e: &hp_vmf::Entity) -> Option<DeformParams> {
    e.get(KEY).and_then(DeformParams::from_kv)
}

/// The prop entity `id` (a prop_* with a .mdl model).
pub fn prop(state: &AppState, id: Id) -> Result<hp_vmf::Entity, String> {
    let e = state.doc.scene().entity(id).map(|n| n.entity.clone()).ok_or_else(|| format!("no entity {id}"))?;
    if !crate::actions::is_model_prop(&e) {
        return Err(format!("entity {id} ({}) is not a prop with a model", e.classname));
    }
    Ok(e)
}

/// Stores `params` on prop `id` in one undo step (original model back in use, old bake forgotten)
/// and queues `bake` when given.
pub fn set_deform(state: &mut AppState, id: Id, params: DeformParams, bake: Option<DeformBakeRequest>) -> Result<(), String> {
    let e = prop(state, id)?;
    let orig_raw = e.get(KEY_MODEL).map(str::to_owned).unwrap_or_else(|| e.get("model").unwrap_or_default().to_owned());
    let kv = params.clamped().to_kv();
    state
        .doc
        .transaction(UNDO_SET, |doc| {
            doc.edit_entity(id, |e| {
                e.set(KEY, kv.clone());
                e.set(KEY_MODEL, orig_raw.clone());
                e.set("model", orig_raw.clone());
                e.remove(KEY_BAKED);
            })
        })
        .map_err(|e| e.to_string())?;
    state.assets.set_deform_preview(id, None);
    if let Some(r) = bake {
        request_bake(state, r);
    }
    Ok(())
}

/// Removes the deform of prop `id` (original model back), one undo step. False when it had none.
pub fn clear_deform(state: &mut AppState, id: Id) -> Result<bool, String> {
    let e = prop(state, id)?;
    state.assets.set_deform_preview(id, None);
    if e.get(KEY).is_none() && e.get(KEY_MODEL).is_none() {
        return Ok(false);
    }
    let orig_raw = e.get(KEY_MODEL).map(str::to_owned);
    state
        .doc
        .transaction(UNDO_CLEAR, |doc| {
            doc.edit_entity(id, |e| {
                if let Some(m) = &orig_raw {
                    e.set("model", m.clone());
                }
                e.remove(KEY);
                e.remove(KEY_MODEL);
                e.remove(KEY_BAKED);
            })
        })
        .map_err(|e| e.to_string())?;
    state.runtime.lab.deform.bake_requests.retain(|r| r.prop != id);
    Ok(true)
}

/// Queues a bake (replaces an older request for the same prop; the running bake of that prop is
/// cancelled and restarted).
pub fn request_bake(state: &mut AppState, r: DeformBakeRequest) {
    let q = &mut state.runtime.lab.deform.bake_requests;
    q.retain(|x| x.prop != r.prop);
    q.push(r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_clear_are_single_undo_steps_and_keep_the_original_model() {
        let mut s = crate::testing::test_state();
        let kv = [("model".to_owned(), "models/props_c17/fence01a.mdl".to_owned())];
        let id = s.doc.create_point_entity("prop_static", glam::DVec3::ZERO, &kv).unwrap();
        let steps = s.doc.history_len().0;
        let p = DeformParams { bend: 45.0, ..Default::default() };
        set_deform(&mut s, id, p, Some(DeformBakeRequest { prop: id, destination: None, swap: true })).unwrap();
        assert_eq!(s.doc.history_len().0, steps + 1);
        let e = s.doc.scene().entity(id).unwrap().entity.clone();
        assert_eq!(stored(&e), Some(p.clamped()));
        assert_eq!(e.get(KEY_MODEL), Some("models/props_c17/fence01a.mdl"));
        assert_eq!(s.runtime.lab.deform.bake_requests.len(), 1);
        // A baked model in use is replaced by the original when the deform changes.
        s.doc.edit_entity(id, |e| e.set("model", "models/cseet_deform/x.mdl")).unwrap();
        set_deform(&mut s, id, DeformParams { bend: 30.0, ..p }, None).unwrap();
        assert_eq!(s.doc.scene().entity(id).unwrap().entity.get("model"), Some("models/props_c17/fence01a.mdl"));
        assert!(clear_deform(&mut s, id).unwrap());
        let e = s.doc.scene().entity(id).unwrap().entity.clone();
        assert!(e.get(KEY).is_none() && e.get(KEY_MODEL).is_none());
        assert!(s.runtime.lab.deform.bake_requests.is_empty());
        assert!(!clear_deform(&mut s, id).unwrap());
        assert!(s.doc.undo());
        assert!(stored(&s.doc.scene().entity(id).unwrap().entity).is_some());
    }
}
