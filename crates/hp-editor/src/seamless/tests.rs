#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

use glam::DVec3;

use super::model::{JoinClass, carrier_grid, survey};
use super::pipeline::Work;
use super::structure::{NewPatch, new_patch_sides};
use super::tiling::{BlendContent, BlendSwap, BlendUse, OverlayProfile, TilingConfig, TilingFix, VariantTable};
use super::{SMART_SEW_LABEL, SewConfig};
use crate::document::Document;
use crate::scene::Owner;
use crate::selection::FaceRef;
use crate::{Id, Problem};

/// A displacement brush on the square [x0, x0 + size] x [y0, y0 + size] with its base at `zb` and its
/// surface at height `f(x, y)`.
fn disp(doc: &mut Document, x0: f64, y0: f64, size: f64, zb: f64, power: u32, mat: &str, f: &dyn Fn(f64, f64) -> f64) -> Id {
    let c = [
        DVec3::new(x0, y0, zb),
        DVec3::new(x0, y0 + size, zb),
        DVec3::new(x0 + size, y0 + size, zb),
        DVec3::new(x0 + size, y0, zb),
    ];
    let n = (1usize << power) + 1;
    let car = carrier_grid(&c, n);
    let v: Vec<DVec3> = car.iter().map(|p| DVec3::new(p.x, p.y, f(p.x, p.y))).collect();
    let np = NewPatch {
        corners: c,
        power,
        v,
        a: vec![0.0; n * n],
        tags: vec![0; 2 * (n - 1) * (n - 1)],
        material: mat.to_owned(),
        uaxis: hp_vmf::TexAxis { axis: DVec3::X, shift: 0.0, scale: 0.25 },
        vaxis: hp_vmf::TexAxis { axis: DVec3::NEG_Y, shift: 0.0, scale: 0.25 },
        lightmap_scale: 16,
    };
    doc.create_solid(new_patch_sides(&np, 16.0), Owner::World).unwrap()
}

fn hill(x: f64, y: f64) -> f64 {
    16.0 * (x / 300.0).sin() + 12.0 * (y / 230.0).cos()
}

fn counts(doc: &Document) -> (usize, usize, usize) {
    let (p, _) = Work::of(doc).patches();
    let sv = survey(&p, &SewConfig::default());
    (p.len(), sv.linkable(), sv.unlinked(&p))
}

#[test]
fn a_sewn_grid_is_all_linked() {
    let mut doc = Document::new_empty();
    for i in 0..2 {
        for j in 0..2 {
            disp(&mut doc, f64::from(i) * 256.0, f64::from(j) * 256.0, 256.0, 0.0, 3, "NATURE/GRASS", &hill);
        }
    }
    let (n, linked, unlinked) = counts(&doc);
    assert_eq!((n, linked, unlinked), (4, 4, 0));
    let r = doc.seamless_survey(&SewConfig::default());
    assert_eq!(r.open_linkable, 0);
    doc.clear_history();
    let rep = doc.smart_sew(&SewConfig::default()).unwrap();
    assert!(!rep.applied, "nothing to do on a clean grid");
}

#[test]
fn offset_bases_are_snapped_and_linked_with_the_surface_kept() {
    let mut doc = Document::new_empty();
    let a = disp(&mut doc, 0.0, 0.0, 256.0, 0.0, 3, "NATURE/GRASS", &hill);
    let b = disp(&mut doc, 256.0, 0.0, 256.0, 6.0, 3, "NATURE/GRASS", &hill);
    let (_, linked, unlinked) = counts(&doc);
    assert_eq!((linked, unlinked), (0, 1));
    let p = doc.check_problems(None);
    assert!(p.iter().any(|x| x.code == "disp_unlinked_join"), "the live check sees it");
    let before: Vec<DVec3> = doc.scene.solids[&b].disp[0].as_ref().unwrap().positions.clone();
    doc.clear_history();
    let rep = doc.smart_sew(&SewConfig::default()).unwrap();
    assert!(rep.applied && rep.after.unlinked == 0 && rep.after.linkable == 1, "{rep:?}");
    assert_eq!(doc.undo_label(), Some(SMART_SEW_LABEL));
    let after = &doc.scene.solids[&b].disp[0].as_ref().unwrap().positions;
    let moved = before.iter().zip(after).map(|(x, y)| x.distance(*y)).fold(0.0, f64::max);
    assert!(moved < 1e-3, "the visible surface stays, moved {moved}");
    // plane, vertices_plus and startposition agree
    for id in [a, b] {
        let n = &doc.scene.solids[&id];
        let f = n.geom.face_for_side(0).unwrap();
        let s = &n.solid.sides[0];
        let vp = s.vertices_plus.as_ref().unwrap();
        assert!(vp.iter().all(|v| f.vertices.iter().any(|w| w.distance(*v) < 1e-4)));
        let st = s.disp.as_ref().unwrap().start_position;
        assert!(f.vertices.iter().any(|w| w.distance(st) < 1e-6));
    }
    assert!(doc.scene.visgroups.iter().any(|v| v.name == super::SEAMLESS_VISGROUP));
    doc.undo();
    assert_eq!(counts(&doc).2, 1);
}

#[test]
fn a_large_base_move_waits_for_the_user() {
    let mut doc = Document::new_empty();
    disp(&mut doc, 0.0, 0.0, 256.0, 0.0, 3, "NATURE/GRASS", &hill);
    // Same visible surface, base 400 units lower.
    disp(&mut doc, 256.0, 0.0, 256.0, -400.0, 3, "NATURE/GRASS", &hill);
    let rep = doc.smart_sew(&SewConfig::default()).unwrap();
    assert!(rep.needs_confirmation() && rep.largest_base_move() >= 199.0, "{:?}", rep.snap);
    assert_eq!(counts(&doc).1, 0);
    let rep = doc.smart_sew(&SewConfig { allow_large_base_moves: true, ..SewConfig::default() }).unwrap();
    assert!(rep.applied && rep.after.unlinked == 0, "{rep:?}");
}

#[test]
fn a_one_against_four_t_junction_is_repatched() {
    let mut doc = Document::new_empty();
    disp(&mut doc, 0.0, 0.0, 512.0, 0.0, 4, "NATURE/GRASS", &hill);
    for j in 0..4 {
        disp(&mut doc, 512.0, f64::from(j) * 128.0, 128.0, 0.0, 2, "NATURE/GRASS", &hill);
    }
    let (_, _, unlinked) = counts(&doc);
    assert!(unlinked >= 1);
    let rep = doc.smart_sew(&SewConfig::default()).unwrap();
    assert!(rep.ops.iter().any(|o| o.0 == "repatch"), "{rep:?}");
    assert_eq!(rep.after.unlinked, 0, "{:?}", rep.after.counts);
    let (p, _) = Work::of(&doc).patches();
    assert!(p.iter().all(|x| super::model::equal_vertex_tris(&x.v, x.n) == 0));
    let sv = survey(&p, &SewConfig::default());
    assert!(!sv.joins.iter().any(|j| j.class == JoinClass::Stacked));
}

#[test]
fn a_hole_gets_a_filler() {
    let mut doc = Document::new_empty();
    for i in 0..3 {
        for j in 0..3 {
            if (i, j) != (1, 1) {
                disp(&mut doc, f64::from(i) * 256.0, f64::from(j) * 256.0, 256.0, 0.0, 3, "NATURE/GRASS", &hill);
            }
        }
    }
    let r = doc.seamless_survey(&SewConfig::default());
    assert_eq!(r.holes, 1);
    let rep = doc.smart_sew(&SewConfig::default()).unwrap();
    assert!(rep.ops.iter().any(|o| o.0 == "filler"), "{rep:?}");
    assert_eq!(rep.after.displacements, 9);
    assert_eq!(rep.after.holes, 0);
    assert_eq!(rep.after.linkable, rep.before.linkable + 4);
}

#[test]
fn hold_keeps_a_patch_and_plain_sew_closes_a_crack() {
    let mut doc = Document::new_empty();
    let a = disp(&mut doc, 0.0, 0.0, 256.0, 0.0, 3, "NATURE/GRASS", &hill);
    let b = disp(&mut doc, 256.0, 0.0, 256.0, 0.0, 3, "NATURE/GRASS", &|x, y| hill(x, y) + 3.0);
    let r = doc.seamless_survey(&SewConfig::default());
    assert_eq!(r.open_linkable, 1);
    let held: Vec<DVec3> = doc.scene.solids[&a].disp[0].as_ref().unwrap().positions.clone();
    let rep = doc.smart_sew(&SewConfig { hold: vec![a], ..SewConfig::default() }).unwrap();
    assert!(rep.applied && rep.after.open_linkable == 0, "{rep:?}");
    assert_eq!(doc.scene.solids[&a].disp[0].as_ref().unwrap().positions, held);
    assert!(rep.solids_changed.contains(&b));
}

#[test]
fn variant_table_round_trip() {
    let t = VariantTable::parse("# test\nnature/grass => nature/grass_b, nature/grass_c; size=1024x1024; band=32\nroad/asphalt => road/asphalt_b; mid\n").unwrap();
    assert_eq!(t.families.len(), 2);
    assert_eq!(t.families[0].size, (1024, 1024));
    assert!(t.families[1].mid);
    assert_eq!(VariantTable::parse(&t.to_text()).unwrap(), t);
    assert!(VariantTable::parse("nothing here").is_err());
    assert!(t.family_of("NATURE/GRASS_C").is_some());
}

#[test]
fn road_solver_makes_v_continuous() {
    let mut doc = Document::new_empty();
    let mut faces = Vec::new();
    for k in 0..4 {
        let x = f64::from(k) * 300.0;
        let mut sides = crate::tests::box_sides(DVec3::new(x, 0.0, -16.0), DVec3::new(x + 300.0, 256.0, 0.0), "ROAD/ASPHALT01");
        // Different authored offsets per piece.
        sides[0].uaxis = hp_vmf::TexAxis { axis: DVec3::Y, shift: f64::from(k) * 37.0, scale: 0.25 };
        sides[0].vaxis = hp_vmf::TexAxis { axis: DVec3::NEG_X, shift: f64::from(k) * 91.0, scale: 0.25 };
        let id = doc.create_solid(sides, Owner::World).unwrap();
        faces.push(FaceRef::new(id, 0));
    }
    let mut cfg = TilingConfig::default();
    cfg.variants = VariantTable::parse("road/asphalt01 => road/asphalt01_b, road/asphalt01_c; size=512x512; band=64").unwrap();
    let rep = doc.apply_road_solver(&cfg, None).unwrap();
    let r = rep.roads.unwrap();
    assert_eq!(r.chains, 1);
    assert!(r.centre_dv_after < 0.01, "{r:?}");
    assert!(r.centre_dv_before > 1.0);
    let uv = |f: FaceRef, p: DVec3| {
        let s = doc.face_side(f).unwrap();
        p.dot(s.vaxis.axis) / s.vaxis.scale + s.vaxis.shift
    };
    for k in 0..3 {
        let p = DVec3::new((k + 1) as f64 * 300.0, 128.0, 0.0);
        let d = (uv(faces[k], p) - uv(faces[k + 1], p)).rem_euclid(512.0);
        assert!(d < 0.01 || d > 511.99, "join {k}: {d}");
    }
}

/// Isa's exam (Map 1): every tiling fix answered 0 faces and did not say why.
#[test]
fn the_blend_fix_varies_the_painting_and_the_others_say_why_they_did_nothing() {
    let mut doc = Document::new_empty();
    let mut faces = Vec::new();
    for i in 0..3 {
        let id = disp(&mut doc, f64::from(i) * 512.0, 0.0, 512.0, 0.0, 3, "NATURE/BLENDDIRTGRASS", &|x, y| hill(x, y) * 4.0);
        faces.push(FaceRef::new(id, 0));
    }
    let plain = disp(&mut doc, 0.0, 2048.0, 512.0, 0.0, 3, "NATURE/GRASS", &|x, y| hill(x, y));
    let cfg = TilingConfig::default();
    let v = doc.apply_variant_tiling(&cfg, None).unwrap();
    assert!(v.why_nothing(&cfg).is_some_and(|w| w.contains("table is empty")), "{v:?}");
    let none = doc.apply_blend_noise(&cfg, Some(&[FaceRef::new(plain, 0)])).unwrap();
    assert_eq!(none.changed_faces, 0);
    assert!(none.why_nothing(&cfg).is_some());
    let r = doc.apply_blend_noise(&cfg, Some(&faces)).unwrap();
    assert_eq!(r.changed_faces, 3);
    assert!(r.why_nothing(&cfg).is_none());
    let at = |f: FaceRef| -> Vec<(DVec3, f64)> {
        let m = doc.scene.solids[&f.solid].disp_mesh(f.side).unwrap();
        m.base_positions.iter().copied().zip(doc.face_side(f).unwrap().disp.as_ref().unwrap().alphas.iter().copied()).collect()
    };
    let (a, b) = (at(faces[0]), at(faces[1]));
    assert!(a.iter().any(|x| (x.1 - a[0].1).abs() > 5.0), "it varies");
    let mut joined = 0;
    for (p, x) in &a {
        for (q, y) in &b {
            if p.distance(*q) < 1e-6 {
                assert_eq!(x, y, "the seam matches at {p}");
                joined += 1;
            }
        }
    }
    assert_eq!(joined, 9);
    assert!(doc.undo());
}

/// CSEET: what the tiling check knows of the test materials.
struct Shaders;

impl crate::limits::checks::CheckKnowledge for Shaders {
    fn material(&self, name: &str) -> Option<crate::limits::checks::MaterialFacts> {
        let blend = Some(name.eq_ignore_ascii_case("nature/dirt_and_grass"));
        Some(crate::limits::checks::MaterialFacts { blend, ..Default::default() })
    }
}

fn tiling_problems(doc: &Document) -> Vec<Problem> {
    let snap = crate::limits::snapshot::MapSnapshot::capture(doc);
    let mut p = crate::limits::checks::check_snapshot(&snap, &Shaders, &Default::default());
    p.retain(|p| p.code == "terrain_tiling");
    p
}

/// Isa's exam (Map 1): 425 displacements of a plain material, some with alpha painted that no shader reads.
#[test]
fn plain_ground_is_swapped_for_a_blend_of_its_texture() {
    for second in [false, true] {
        let mut doc = Document::new_empty();
        let mut faces = Vec::new();
        for i in 0..4 {
            for j in 0..4 {
                let (x, y) = (f64::from(i) * 512.0, f64::from(j) * 512.0);
                let id = disp(&mut doc, x, y, 512.0, 0.0, 3, "NATURE/DIRT", &|x, y| hill(x, y) * 4.0);
                faces.push(FaceRef::new(id, 0));
            }
        }
        // Other ground along one edge keeps its material.
        let rock = disp(&mut doc, 2048.0, 0.0, 512.0, 0.0, 3, "NATURE/ROCK", &|x, y| hill(x, y) * 4.0);
        // Useless painting on the plain material does not count as a fix.
        for f in &faces {
            let mut s = doc.scene.solids[&f.solid].solid.clone();
            for (k, a) in s.sides[0].disp.as_mut().unwrap().alphas.iter_mut().enumerate() {
                *a = if k % 2 == 0 { 0.0 } else { 200.0 };
            }
            doc.update_solid(f.solid, s);
        }
        let found = tiling_problems(&doc);
        assert_eq!(found.len(), 1, "painted alpha on a plain material changes nothing");
        assert_eq!(found[0].faces.len(), 16);

        let mut cfg = TilingConfig::default();
        cfg.blend.set("nature/dirt", BlendUse::Plain(None));
        let r = doc.fix_terrain_tiling(&found[0], TilingFix::Blend, &cfg).unwrap();
        assert_eq!((r.changed_faces, r.blend.as_ref().unwrap().plain.as_slice()), (0, &[("NATURE/DIRT".to_owned(), 16)][..]));
        assert!(r.why_nothing(&cfg).unwrap().starts_with("NATURE/DIRT: plain material"));

        let before = doc.face_side(faces[5]).unwrap().clone();
        let swap = BlendSwap { material: "nature/dirt_and_grass".to_owned(), second, size_ratio: [2.0, 0.5] };
        cfg.blend = BlendContent::default();
        cfg.blend.set("nature/dirt", BlendUse::Plain(Some(swap)));
        let steps = doc.undo_labels().len();
        let r = doc.fix_terrain_tiling(&found[0], TilingFix::Blend, &cfg).unwrap();
        assert_eq!(r.changed_faces, 16);
        assert_eq!(doc.undo_labels().len(), steps + 1);
        let std = |f: &FaceRef| {
            let a = &doc.face_side(*f).unwrap().disp.as_ref().unwrap().alphas;
            let m = a.iter().sum::<f64>() / a.len() as f64;
            (a.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / a.len() as f64).sqrt()
        };
        let spread: Vec<f64> = faces.iter().map(std).collect();
        assert!(tiling_problems(&doc).is_empty(), "the recheck is clean: {spread:.0?}");
        assert_eq!(doc.face_side(FaceRef::new(rock, 0)).unwrap().material, "NATURE/ROCK");
        let after = doc.face_side(faces[5]).unwrap();
        assert_eq!(after.material, "nature/dirt_and_grass");
        // The same place of the texture: texels over the size of the mapping texture.
        let p = DVec3::new(700.0, 900.0, 0.0);
        let u = |a: &hp_vmf::TexAxis, size: f64| (p.dot(a.axis) / a.scale + a.shift) / size;
        assert!((u(&before.uaxis, 512.0) - u(&after.uaxis, 1024.0)).abs() < 1e-9);
        assert!((u(&before.vaxis, 512.0) - u(&after.vaxis, 256.0)).abs() < 1e-9);
        // Mostly the old texture, equal along the joins, and none of the other one next to the rock.
        let mut seen: std::collections::HashMap<(i64, i64), f64> = std::collections::HashMap::new();
        for f in &faces {
            let m = doc.scene.solids[&f.solid].disp_mesh(0).unwrap();
            let alphas = &doc.face_side(*f).unwrap().disp.as_ref().unwrap().alphas;
            for (p, a) in m.positions.iter().zip(alphas) {
                let mix = if second { 255.0 - a } else { *a } / 255.0;
                assert!((0.0..=0.6).contains(&mix), "{mix}");
                if p.x > 2047.5 && p.y < 512.5 {
                    assert_eq!(mix, 0.0, "at {p}");
                }
                let old = seen.insert((p.x.round() as i64, p.y.round() as i64), *a);
                assert!(old.is_none_or(|o| o == *a), "the seam matches at {p}");
            }
        }
        assert!(doc.undo());
        assert_eq!(doc.face_side(faces[5]).unwrap(), &before);
    }
}

#[test]
fn variants_blend_and_overlays_and_the_tiling_chooser() {
    let mut doc = Document::new_empty();
    let mut faces = Vec::new();
    for i in 0..3 {
        for j in 0..3 {
            let id = disp(&mut doc, f64::from(i) * 512.0, f64::from(j) * 512.0, 512.0, 0.0, 3, "NATURE/GRASS", &|x, y| hill(x, y) * 4.0);
            faces.push(FaceRef::new(id, 0));
        }
    }
    let mut cfg = TilingConfig::default();
    cfg.variants = VariantTable::parse("nature/grass => nature/grass_b; blend=nature/grass_blend").unwrap();
    let rep = doc.apply_variant_tiling(&cfg, None).unwrap();
    assert_eq!(rep.variants.as_ref().unwrap().disp_blended, 9);
    let s = doc.face_side(faces[0]).unwrap();
    assert_eq!(s.material, "nature/grass_blend");
    let al = &s.disp.as_ref().unwrap().alphas;
    assert!(al.iter().all(|a| (89.0..=166.0).contains(a)));
    doc.undo();
    let mut prof = OverlayProfile::default();
    prof.parse_types("moss | ground | overlays/test_moss | size=200-300 | slope=0-90 | dist=300\n").unwrap();
    cfg.overlays = prof;
    let rep = doc.apply_tiling_overlays(&cfg, None).unwrap();
    let o = rep.overlays.unwrap();
    assert!(o.placed > 0, "{o:?}");
    let n = doc.scene.entities.values().filter(|e| e.entity.classname == "info_overlay").count();
    assert_eq!(n, o.placed);
    assert!(doc.scene.entities.values().all(|e| e.entity.get("sides").is_some_and(|s| !s.is_empty())));
    let p = Problem::new(crate::Severity::Info, "terrain_tiling", String::new(), vec![], true);
    let p = Problem { faces: faces.clone(), ..p };
    let r = doc.fix_terrain_tiling(&p, TilingFix::Quick, &cfg).unwrap();
    assert_eq!(r.changed_faces, 9);
    assert_eq!(TilingFix::parse("roads"), Some(TilingFix::Roads));
}
