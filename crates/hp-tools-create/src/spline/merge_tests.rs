#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use glam::DVec3;
use hp_editor::{Id, ObjRef};

use super::model::*;
use super::{apply, merge, store};
use crate::tests_support::settle;

const FENCE: &str = "models/fence.mdl";

fn fence() -> SplineMeta {
    let mut m = SplineMeta {
        mode: Mode::Fence,
        points: vec![SplinePoint::new(DVec3::ZERO), SplinePoint::new(DVec3::new(512.0, 0.0, 0.0))],
        ..SplineMeta::default()
    };
    m.model = FENCE.into();
    m.merge_model = true;
    m
}

fn known() -> HashMap<String, (DVec3, DVec3)> {
    HashMap::from([(FENCE.to_owned(), (DVec3::new(-32.0, -2.0, 0.0), DVec3::new(32.0, 2.0, 48.0)))])
}

fn selected(state: &hp_app::AppState) -> Vec<Id> {
    let mut ids: Vec<Id> = state
        .doc
        .selection()
        .objects
        .iter()
        .filter_map(|o| match *o {
            ObjRef::Entity(id) => Some(id),
            ObjRef::Solid(_) => None,
        })
        .collect();
    ids.sort_unstable();
    ids
}

#[test]
fn merge_options_are_off_by_default_and_round_trip() {
    let d = SplineMeta::default();
    assert!(!d.merge_model && d.merge_name.is_empty());
    assert!(!merge::wants_merge(&d));
    let mut m = fence();
    m.set_option("merge_name", "models/walls/fence_a.mdl").unwrap();
    assert!(m.set_option("merge_model", "maybe").is_err());
    let back = SplineMeta::decode(&m.encode()).unwrap();
    assert!(back.merge_model);
    assert_eq!(back.get_option("merge_model").as_deref(), Some("on"));
    assert_eq!(back.merge_name, "models/walls/fence_a.mdl");
    assert_eq!(merge::model_name(&back, "3"), "walls/fence_a");
    assert_eq!(merge::model_name(&fence(), "3"), "hammerpro/combined/spline_3");
    assert!(merge::wants_merge(&back));
    let mut rails = back.clone();
    rails.fence = FenceStyle::Rails;
    assert!(!merge::wants_merge(&rails), "brush rails have no models to merge");
}

#[test]
fn applying_a_merged_fence_selects_its_pieces_and_asks_for_a_combine() {
    let mut state = settle();
    let done = apply::generate_with(&mut state, None, &fence(), known()).unwrap();
    let anchor = done.applied.anchor;
    let mut pieces = merge::pieces(&state.doc, &done.applied.outputs);
    pieces.sort_unstable();
    assert!(pieces.len() >= 2, "{pieces:?}");
    let n = merge::request(&mut state, anchor).unwrap();
    assert_eq!(n, pieces.len());
    assert_eq!(selected(&state), pieces, "exactly the generated pieces are selected");
    assert!(state.runtime.lab.combine_open, "the Combine props dialog is opened");
    let target = state.runtime.lab.combine_target.clone().unwrap();
    assert_eq!(target.owner, Some(anchor));
    let uid = store::anchor_uid(&state.doc, anchor).unwrap();
    assert_eq!(target.model, format!("hammerpro/combined/spline_{uid}"));
    assert_eq!(target.visgroup, merge::visgroup_name(&uid));

    // What the Combine props flow does once the model is compiled.
    let (keys, group) = merge::owner_tag(&state.doc, anchor).unwrap();
    let into = hp_editor::prop_export::CombineInto { visgroup: &target.visgroup, editor_keys: &keys, group };
    let merged =
        state.doc.combine_props_into(&pieces, &target.model, DVec3::new(256.0, 0.0, 0.0), &[], true, &into).unwrap();
    let vg = state.doc.scene().visgroups().iter().find(|g| g.name == target.visgroup).unwrap().clone();
    assert!(!state.doc.is_visgroup_visible(vg.id), "the originals are hidden");
    let entry = store::read(&state.doc, anchor).unwrap();
    assert!(entry.outputs.contains(&ObjRef::Entity(merged)), "the merged prop belongs to the spline");
    assert!(pieces.iter().all(|p| entry.outputs.contains(&ObjRef::Entity(*p))), "the originals too");

    // Re-applying regenerates the pieces, drops the old merged prop and offers to merge again.
    let again = apply::generate_with(&mut state, Some(anchor), &entry.meta, known()).unwrap();
    assert!(!state.doc.scene().contains(ObjRef::Entity(merged)), "the stale merged prop is replaced");
    assert!(pieces.iter().all(|p| !state.doc.scene().contains(ObjRef::Entity(*p))));
    let fresh = merge::pieces(&state.doc, &again.applied.outputs);
    assert_eq!(fresh.len(), pieces.len());
    assert_eq!(merge::request(&mut state, anchor).unwrap(), fresh.len());
}

#[test]
fn pieces_that_cannot_be_combined_are_refused_with_a_reason() {
    let mut state = settle();
    let mut m = fence();
    m.prop_class = "prop_dynamic".into();
    let done = apply::generate_with(&mut state, None, &m, known()).unwrap();
    let e = merge::request(&mut state, done.applied.anchor).unwrap_err();
    assert!(e.contains("prop_static"), "{e}");
    assert!(state.runtime.lab.combine_target.is_none() && !state.runtime.lab.combine_open);

    let done = apply::generate_with(&mut state, None, &fence(), known()).unwrap();
    let ids = merge::pieces(&state.doc, &done.applied.outputs);
    state.doc.begin("flag");
    state.doc.edit_entity(ids[0], |e| e.props.push(("disableshadows".into(), "1".into()))).unwrap();
    state.doc.commit();
    let e = merge::request(&mut state, done.applied.anchor).unwrap_err();
    assert!(e.contains("disableshadows"), "{e}");

    let mut short = fence();
    short.points[1].pos = DVec3::new(40.0, 0.0, 0.0);
    let done = apply::generate_with(&mut state, None, &short, known()).unwrap();
    let ids = merge::pieces(&state.doc, &done.applied.outputs);
    if ids.len() < 2 {
        assert!(merge::request(&mut state, done.applied.anchor).unwrap_err().contains("at least two"));
    }
}
