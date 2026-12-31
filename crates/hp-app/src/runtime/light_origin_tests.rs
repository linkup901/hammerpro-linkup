use super::*;
use crate::testing::{MockAssets, test_state};

const FGD: &str = r#"
@PointClass = info_lighting : "Light point" [ targetname(target_source) : "Name" ]
@PointClass = info_target : "Target" [ targetname(target_source) : "Name" spawnflags(flags) = [ 1 : "Transmit" : 0 ] ]
@PointClass = prop_static : "Static" [
    model(studio) : "Model"
    lightingorigin(target_destination) : "Lighting Origin"
    disablevertexlighting(choices) : "Disable Vertex lighting" : 0 = [ 0 : "No" 1 : "Yes" ]
]
@PointClass = prop_dynamic : "Dynamic" [
    targetname(target_source) : "Name"
    model(studio) : "Model"
    lightingorigin(target_destination) : "Lighting Origin"
]
@PointClass = light : "Light" [ targetname(target_source) : "Name" ]
"#;

fn state() -> AppState {
    let mut s = test_state();
    crate::register_translations();
    s.assets = Box::new(MockAssets::with_fgd(FGD));
    s
}

fn add(s: &mut AppState, class: &str, at: [f64; 3], keys: &[(&str, &str)]) -> Id {
    let keys: Vec<(String, String)> = keys.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    s.doc.create_point_entity(class, DVec3::from_array(at), &keys).expect("entity")
}

fn select(s: &mut AppState, ids: &[Id]) {
    s.doc.set_selection(&ids.iter().map(|id| ObjRef::Entity(*id)).collect::<Vec<_>>());
}

fn put(s: &mut AppState, pos: [f64; 3]) -> Moved {
    let p = find(s).expect("light point");
    let AppState { doc, assets, .. } = s;
    apply(doc, assets.fgd().expect("fgd"), &p, DVec3::from_array(pos)).expect("apply")
}

fn get(s: &AppState, id: Id, key: &str) -> Option<String> {
    s.doc.scene().entity(id).and_then(|n| n.entity.get(key).map(str::to_owned))
}

fn origin_of(s: &AppState, name: &str) -> Vec<(String, DVec3)> {
    let named = s.doc.entities_named(name);
    named
        .iter()
        .filter_map(|id| s.doc.scene().entity(*id))
        .map(|n| (n.entity.classname.clone(), n.entity.origin().expect("origin")))
        .collect()
}

const ROCK: (&str, &str) = ("model", "models/props/Rock01.mdl");

#[test]
fn static_prop_gets_an_info_lighting_in_one_undo_step() {
    let mut s = state();
    let rock = add(&mut s, "prop_static", [0.0, 0.0, 32.0], &[ROCK]);
    select(&mut s, &[rock]);
    let steps = s.doc.history_len().0;
    let p = find(&s).expect("point");
    assert_eq!((p.pos, p.name), (DVec3::new(0.0, 0.0, 32.0), None));
    assert_eq!(s.doc.history_len().0, steps, "looking writes nothing");

    let m = put(&mut s, [64.0, 0.0, 32.0]);
    assert_eq!((m.name.as_str(), m.created.as_slice(), m.vertex), ("rock_light_1", &["info_lighting"][..], true));
    assert!(moved_text(&m).is_some_and(|t| t.contains("rock_light_1")));
    assert_eq!(get(&s, rock, KEY).as_deref(), Some("rock_light_1"));
    assert_eq!(get(&s, rock, VERTEX_KEY).as_deref(), Some("1"));
    assert_eq!(origin_of(&s, "rock_light_1"), [("info_lighting".to_owned(), DVec3::new(64.0, 0.0, 32.0))]);
    assert_eq!(s.doc.selected_objects(), [ObjRef::Entity(rock)], "the prop stays selected");
    assert_eq!(s.doc.history_len().0, steps + 1);

    let m = put(&mut s, [128.0, 16.0, 32.0]);
    assert!(m.created.is_empty() && !m.vertex && moved_text(&m).is_none(), "{m:?}");
    assert_eq!(origin_of(&s, "rock_light_1"), [("info_lighting".to_owned(), DVec3::new(128.0, 16.0, 32.0))]);
    assert_eq!(s.doc.history_len().0, steps + 2);

    assert!(s.doc.undo());
    assert_eq!(find(&s).expect("point").pos, DVec3::new(64.0, 0.0, 32.0));
    assert!(s.doc.undo());
    assert!(s.doc.entities_named("rock_light_1").is_empty());
    assert_eq!((get(&s, rock, KEY), get(&s, rock, VERTEX_KEY)), (None, None));
    assert!(s.doc.redo());
    assert_eq!(get(&s, rock, KEY).as_deref(), Some("rock_light_1"));
    assert_eq!(origin_of(&s, "rock_light_1").len(), 1);
}

#[test]
fn a_choice_of_vertex_lighting_made_later_is_kept() {
    let mut s = state();
    let rock = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    select(&mut s, &[rock]);
    put(&mut s, [64.0, 0.0, 0.0]);
    s.doc.set_entity_key(&[rock], VERTEX_KEY, "0").expect("key");
    assert!(vertex_hides_point(&s.doc, s.assets.fgd().expect("fgd"), &[rock]));
    assert!(!put(&mut s, [96.0, 0.0, 0.0]).vertex);
    assert_eq!(get(&s, rock, VERTEX_KEY).as_deref(), Some("0"));
}

#[test]
fn dynamic_prop_gets_an_info_target_and_no_vertex_key() {
    let mut s = state();
    let rock = add(&mut s, "prop_dynamic", [0.0; 3], &[ROCK, ("targetname", "Big Rock_1")]);
    select(&mut s, &[rock]);
    let m = put(&mut s, [0.0, 64.0, 0.0]);
    assert_eq!((m.name.as_str(), m.created.as_slice(), m.vertex), ("big_rock_light_1", &["info_target"][..], false));
    assert_eq!(get(&s, rock, VERTEX_KEY), None);
}

#[test]
fn only_selections_of_classes_with_the_key_have_a_point() {
    let mut s = state();
    let rock = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    let unknown = add(&mut s, "ttt_thing", [0.0; 3], &[(KEY, "main_light")]);
    for ids in [&[5][..], &[unknown], &[rock, 5], &[]] {
        select(&mut s, ids);
        assert_eq!(find(&s), None, "{ids:?}");
    }
    s.doc.set_selection(&[ObjRef::Entity(rock), ObjRef::Solid(2)]);
    assert_eq!(find(&s), None);
    select(&mut s, &[rock]);
    assert!(find(&s).is_some());
    s.assets = Box::new(MockAssets::default());
    assert_eq!(find(&s), None, "no FGD");
}

#[test]
fn the_point_is_active_only_with_its_line_selected_on_screen() {
    let mut s = state();
    let rock = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    select(&mut s, &[rock]);
    s.frame.index = 10;
    assert_eq!(active(&s), None);
    s.runtime.entities.select_key("LightingOrigin");
    assert_eq!(active(&s), None, "the properties are not on screen");
    s.runtime.entities.show_key(10);
    assert!(active(&s).is_some());
    s.frame.index = 13;
    assert_eq!(active(&s), None, "the properties were closed");
    s.runtime.entities.show_key(13);
    s.runtime.entities.select_key("model");
    assert_eq!(active(&s), None);
}

#[test]
fn names_are_unique_and_a_missing_name_is_reused() {
    let mut s = state();
    add(&mut s, "light", [0.0; 3], &[("targetname", "ROCK_light_1")]);
    add(&mut s, "prop_static", [0.0; 3], &[ROCK, (KEY, "rock_light_2")]);
    let rock = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    select(&mut s, &[rock]);
    assert_eq!(put(&mut s, [64.0, 0.0, 0.0]).name, "rock_light_3");
    let lost = add(&mut s, "prop_static", [0.0; 3], &[ROCK, (KEY, "gone")]);
    select(&mut s, &[lost]);
    assert_eq!(put(&mut s, [64.0, 0.0, 0.0]).name, "gone");
    for (keys, name) in [
        (&[("model", "models/a/wood_crate001a.mdl")][..], "wood_crate_light_1"),
        (&[], "prop_light_1"),
        (&[("targetname", "123")], "prop_light_2"),
    ] {
        let id = add(&mut s, "prop_static", [0.0; 3], keys);
        select(&mut s, &[id]);
        assert_eq!(put(&mut s, [64.0, 0.0, 0.0]).name, name);
    }
}

#[test]
fn a_shared_point_moves_for_all_and_several_props_get_one() {
    let mut s = state();
    let a = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    let b = add(&mut s, "prop_static", [100.0, 0.0, 0.0], &[ROCK]);
    let c = add(&mut s, "prop_static", [200.0, 0.0, 0.0], &[ROCK]);
    select(&mut s, &[a, b, c]);
    let steps = s.doc.history_len().0;
    assert_eq!(find(&s).expect("point").pos, DVec3::new(100.0, 0.0, 0.0));
    let m = put(&mut s, [64.0, 64.0, 0.0]);
    assert_eq!((s.doc.history_len().0, m.created.len(), m.shared), (steps + 1, 1, 0));
    assert!([a, b, c].iter().all(|id| get(&s, *id, KEY).as_deref() == Some("rock_light_1")));
    select(&mut s, &[b]);
    let m = put(&mut s, [32.0, 64.0, 0.0]);
    assert_eq!((m.created.len(), m.shared), (0, 2));
    assert!(moved_text(&m).is_some_and(|t| t.contains('2')));
    assert_eq!(origin_of(&s, "rock_light_1").len(), 1);
}

#[test]
fn static_and_dynamic_props_together_get_a_twin_for_each_reader() {
    let mut s = state();
    let a = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    let b = add(&mut s, "prop_dynamic", [100.0, 0.0, 0.0], &[ROCK]);
    select(&mut s, &[a, b]);
    assert_eq!(put(&mut s, [64.0, 0.0, 0.0]).created, ["info_lighting", "info_target"]);
    select(&mut s, &[b]);
    put(&mut s, [80.0, 0.0, 0.0]);
    let twins = origin_of(&s, "rock_light_1");
    assert_eq!(twins.len(), 2);
    assert!(twins.iter().all(|(_, o)| *o == DVec3::new(80.0, 0.0, 0.0)), "{twins:?}");
}

#[test]
fn a_dynamic_prop_on_an_info_lighting_is_told_and_fixed_by_a_drag() {
    let mut s = state();
    add(&mut s, "info_lighting", [32.0, 0.0, 0.0], &[("targetname", "spot")]);
    let b = add(&mut s, "prop_dynamic", [0.0; 3], &[ROCK, (KEY, "Spot")]);
    let wrong = |s: &AppState| wrong_target(&s.doc, s.assets.fgd().expect("fgd"), &[b]);
    assert!(wrong(&s).is_some_and(|t| t.contains("info_target")));
    select(&mut s, &[b]);
    assert_eq!(find(&s).expect("point").pos, DVec3::new(32.0, 0.0, 0.0));
    let m = put(&mut s, [64.0, 0.0, 0.0]);
    assert_eq!(m.created, ["info_target"]);
    assert_eq!(get(&s, b, KEY).as_deref(), Some("spot"), "the key gets the exact spelling");
    assert!(origin_of(&s, "spot").iter().all(|(_, o)| o.x == 64.0));
    assert_eq!(wrong(&s), None);
}

#[test]
fn a_key_on_a_brush_or_on_the_prop_itself_never_moves_them() {
    let mut s = state();
    s.doc.set_entity_key(&[6], "targetname", "zone").expect("key");
    let bounds = s.doc.scene().entity_solid_bounds(6);
    let a = add(&mut s, "prop_dynamic", [0.0; 3], &[ROCK, (KEY, "zone")]);
    select(&mut s, &[a]);
    assert_eq!(put(&mut s, [64.0, 0.0, 0.0]).name, "rock_light_1");
    assert_eq!(s.doc.scene().entity_solid_bounds(6), bounds);
    let b = add(&mut s, "prop_dynamic", [0.0; 3], &[ROCK, ("targetname", "me"), (KEY, "me")]);
    select(&mut s, &[b]);
    assert_eq!(put(&mut s, [64.0, 0.0, 0.0]).name, "me_light_1");
    assert_eq!(get(&s, b, "origin").as_deref(), Some("0 0 0"));
}

#[test]
fn the_point_goes_in_the_visgroups_of_the_prop() {
    let mut s = state();
    let rock = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    select(&mut s, &[rock]);
    let group = s.doc.create_visgroup("rocks", None, &[ObjRef::Entity(rock)]).expect("visgroup");
    put(&mut s, [64.0, 0.0, 0.0]);
    let point = s.doc.entities_named("rock_light_1")[0];
    assert_eq!(s.doc.visgroups_of(&[ObjRef::Entity(point)]), [group]);
    s.doc.set_visgroup_visible(group, false).expect("hide");
    assert!(!s.doc.is_entity_visible(point));
    // A hidden point still moves, and stays hidden.
    s.doc.set_visgroup_visible(group, true).expect("show");
    s.doc.set_hidden(&[ObjRef::Entity(point)], true);
    select(&mut s, &[rock]);
    put(&mut s, [96.0, 0.0, 0.0]);
    assert_eq!(origin_of(&s, "rock_light_1")[0].1.x, 96.0);
    assert!(!s.doc.is_entity_visible(point));
}

#[test]
fn remove_deletes_only_points_that_nothing_else_uses() {
    let mut s = state();
    let a = add(&mut s, "prop_static", [0.0; 3], &[ROCK]);
    let b = add(&mut s, "prop_static", [100.0, 0.0, 0.0], &[ROCK]);
    select(&mut s, &[a, b]);
    put(&mut s, [64.0, 0.0, 0.0]);
    let steps = s.doc.history_len().0;
    let r = remove(&mut s.doc, &[a]).expect("remove");
    assert_eq!((r.cleared, r.deleted.len(), r.kept.len()), (1, 0, 1));
    assert_eq!(get(&s, a, KEY), None);
    let r = remove(&mut s.doc, &[b]).expect("remove");
    assert_eq!(r.deleted, ["rock_light_1"]);
    assert!(removed_text(&r).is_some());
    assert!(s.doc.entities_named("rock_light_1").is_empty());
    assert_eq!(s.doc.history_len().0, steps + 2);
    assert!(s.doc.undo());
    assert_eq!(get(&s, b, KEY).as_deref(), Some("rock_light_1"));
    assert_eq!(origin_of(&s, "rock_light_1").len(), 1);

    let conn = hp_vmf::Connection::parse("OnTrigger", "rock_*,Kill,,0,-1");
    s.doc.add_connection(&[6], &conn).expect("output");
    assert_eq!(remove(&mut s.doc, &[b]).expect("remove").kept, ["rock_light_1"]);
    let c = add(&mut s, "prop_dynamic", [0.0; 3], &[ROCK, (KEY, "main_light")]);
    let r = remove(&mut s.doc, &[c]).expect("remove");
    assert!(r.deleted.is_empty() && r.kept.is_empty());
    assert_eq!(s.doc.entities_named("main_light"), [5], "a light is never deleted");
}

#[test]
fn texts_are_translated() {
    assert!(crate::i18n::lint_table(TR).is_empty());
    for (key, _, _) in TR {
        assert!(crate::i18n::has_translation(key, crate::i18n::Lang::Ru), "{key}");
    }
}
