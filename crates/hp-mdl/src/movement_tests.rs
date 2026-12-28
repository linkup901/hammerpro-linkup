use crate::test_walker as walker;
use crate::{AnimSet, SkinMatrix};

fn set() -> AnimSet {
    let files = walker::files();
    let read = |p: &str| files.iter().find(|(n, _)| *n == p).map(|(_, b)| b.clone());
    AnimSet::load(&files[0].1, read).expect("walker")
}

fn place(m: &SkinMatrix) -> [f32; 3] {
    [m[0][3], m[1][3], m[2][3]]
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-3)
}

#[test]
fn the_walker_loads_as_a_drawable_model() {
    let files = walker::files();
    let read = |p: &str| files.iter().find(|(n, _)| *n == p).map(|(_, b)| b.clone());
    let m = crate::load_from("models/test/walker.mdl", read, &crate::LoadOptions::default()).expect("load");
    assert_eq!((m.vertex_count(), m.triangle_count(), m.bones.len()), (4, 4, 2));
    assert_eq!(m.material_candidates(0, 0), vec!["models/test/walker"]);
}

#[test]
fn movement_follows_the_blocks_of_the_animation() {
    let set = set();
    let walk = set.sequence_at(set.sequence_index("Walk_All").unwrap(), &[]).unwrap();
    let m = set.movement(&walk);
    assert_eq!(m.len(), 2, "one steady stretch: {m:?}");
    assert_eq!(m[0], (0.0, [0.0; 3], 0.0));
    assert!((m[1].0 - 1.0).abs() < 1e-6 && close(m[1].1, [100.0, 0.0, 0.0]));
    assert_eq!(walk.clip.duration(), 1.0);
    let idle = set.sequence_at(set.sequence_index("idle01").unwrap(), &[]).unwrap();
    assert!(set.movement(&idle).is_empty(), "plays in place");
}

#[test]
fn a_stretch_that_speeds_up_then_turns_is_sampled_as_the_sdk_does() {
    // 0 to 10: from rest to 20 units per block, along x. 10 to 20: 30 units along y while turning to 90 degrees.
    let moves = vec![
        (10, 0.0, 20.0, 0.0, [1.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
        (20, 30.0, 30.0, 90.0, [0.0, 1.0, 0.0], [10.0, 30.0, 0.0]),
    ];
    let mdl = walker::mdl(&[walker::seq("turn", "", 21, 0, moves)], None);
    let set = AnimSet::load(&mdl, |_| None).unwrap();
    let m = set.movement(&set.sequence_at(0, &[]).unwrap());
    let at = |cycle: f32| m.iter().find(|p| (p.0 - cycle).abs() < 1e-5).copied().expect("a sample");
    assert!(close(at(0.25).1, [2.5, 0.0, 0.0]), "half the time, a quarter of the way: {m:?}");
    assert!(close(at(0.5).1, [10.0, 0.0, 0.0]));
    assert!(close(at(1.0).1, [10.0, 30.0, 0.0]) && (at(1.0).2 - 90.0).abs() < 1e-3);
    assert!(m.windows(2).all(|w| w[0].0 < w[1].0), "cycles go up");
}

#[test]
fn attachments_follow_the_pose() {
    let set = set();
    let at = |name: &str, cycle: f32, attachment: &str| {
        let a = set.sequence_at(set.sequence_index(name).unwrap(), &[]).unwrap();
        set.attachment(&a, cycle, attachment).map(|m| place(&m))
    };
    assert!(close(at("walk_all", 0.0, "Light").unwrap(), [5.0, 0.0, 52.0]));
    assert!(close(at("walk_all", 0.5, "light").unwrap(), [5.0, 20.0, 52.0]));
    assert!(close(at("walk_all", 0.55, "light").unwrap(), [5.0, 22.0, 52.0]), "between two frames");
    assert!(close(at("run_all", 0.5, "light").unwrap(), [5.0, 20.0, 52.0]), "a sequence of the included model");
    assert!(at("walk_all", 0.0, "none").is_none());
}

#[test]
fn activities_pick_the_heaviest_sequence() {
    let heavy = walker::Seq { weight: 5, ..walker::seq("b", "ACT_WALK", 3, 0, Vec::new()) };
    let mdl = walker::mdl(&[walker::seq("a", "ACT_WALK", 3, 0, Vec::new()), heavy], None);
    let set = AnimSet::load(&mdl, |_| None).unwrap();
    assert_eq!(set.activity_sequence("act_walk"), Some(1));
    assert_eq!(set.activity_sequence("ACT_RUN"), None);
}

#[test]
fn cycles_map_to_frames() {
    let c = |looping| crate::AnimClip { sequence: 0, frames: 11, fps: 10.0, looping };
    assert_eq!(c(true).frame_at_cycle(0.0), (0, 0.0));
    assert_eq!(c(false).frame_at_cycle(1.0), (10, 0.0));
    assert_eq!(c(true).frame_at_cycle(1.0), (0, 0.0), "wraps");
    assert_eq!(c(false).frame_at_cycle(7.0), (10, 0.0));
    let (f, t) = c(true).frame_at_cycle(0.55);
    assert!(f == 5 && (t - 0.5).abs() < 1e-4);
}
