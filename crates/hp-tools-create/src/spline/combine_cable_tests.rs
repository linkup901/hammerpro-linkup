//! Compares the Rust port with golden data written by the Python reference
//! (tests/cable/golden_gen.py: rounded_floor, lift_crossings, fillet and mesh run unchanged on 57 routes).

use super::*;
use serde_json::Value;
use std::collections::HashMap;

const ROUTES: &str = include_str!("testdata/cable_routes.json");
const GOLDEN: &str = include_str!("testdata/cable_golden.json");
/// The golden file is rounded to 5 decimals.
const TOL: f64 = 2e-4;

fn v3(v: &Value) -> DVec3 {
    let a = v.as_array().unwrap();
    DVec3::new(a[0].as_f64().unwrap(), a[1].as_f64().unwrap(), a[2].as_f64().unwrap())
}

fn pts(v: &Value) -> Vec<DVec3> {
    v.as_array().unwrap().iter().map(v3).collect()
}

fn max_dev(a: &[DVec3], b: &[DVec3]) -> f64 {
    assert_eq!(a.len(), b.len(), "point counts differ");
    a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0, f64::max)
}

struct Run {
    name: String,
    path: Vec<DVec3>,
    floor: Option<Vec<DVec3>>,
    wave: Option<f64>,
    origin: DVec3,
    radius: f64,
}

/// Routes every reference route in order, as the reference script does (lift against earlier cables
/// of the same floor height).
fn run_all() -> Vec<Run> {
    let routes: Value = serde_json::from_str(ROUTES).unwrap();
    let mut previous: HashMap<i64, Vec<(Vec<DVec3>, f64)>> = HashMap::new();
    let mut out = Vec::new();
    for r in routes.as_array().unwrap() {
        let guides = pts(&r["guides"]);
        let radius = r["radius"].as_f64().unwrap();
        let surface = if r["surface"] == "floor" { Surface::Floor } else { Surface::Air };
        let floor_z = r["floor_z"].as_f64().unwrap_or(0.0);
        let params = RouteParams {
            surface,
            radius,
            floor_z,
            floor_wave: r["floor_wave"].as_f64().unwrap_or(14.0),
            sag: r["sag"].as_f64().unwrap_or(10.0),
            lift: true,
        };
        let key = (floor_z * 1000.0).round() as i64;
        let prev = previous.entry(key).or_default();
        let floor = (surface == Surface::Floor).then(|| {
            let rel: Vec<DVec3> = guides.iter().map(|g| *g - DVec3::Z * floor_z).collect();
            rounded_floor(&rel, radius, params.floor_wave).unwrap()
        });
        let routed = route(&guides, &params, prev).unwrap();
        if let Some(rel) = &routed.floor_relative {
            prev.push((rel.clone(), radius));
        }
        out.push(Run {
            name: r["name"].as_str().unwrap().to_owned(),
            path: routed.points,
            floor: floor.as_ref().map(|f| f.points.iter().map(|p| *p + DVec3::Z * floor_z).collect()),
            wave: floor.map(|f| f.wave),
            origin: v3(&r["origin"]),
            radius,
        });
    }
    out
}

#[test]
fn floor_routing_matches_the_reference() {
    let golden: Value = serde_json::from_str(GOLDEN).unwrap();
    let runs = run_all();
    let mut checked = 0;
    for (g, run) in golden.as_array().unwrap().iter().zip(&runs) {
        assert_eq!(g["name"].as_str().unwrap(), run.name);
        if let Some(f) = g.get("floor") {
            let d = max_dev(&pts(f), run.floor.as_ref().unwrap());
            assert!(d < TOL, "{}: rounded_floor deviates by {d}", run.name);
            assert_eq!(g["wave_used"].as_f64(), run.wave, "{}", run.name);
            checked += 1;
        }
    }
    assert!(checked >= 40, "only {checked} floor routes");
}

#[test]
fn lifted_and_air_paths_match_the_reference() {
    let golden: Value = serde_json::from_str(GOLDEN).unwrap();
    let runs = run_all();
    let (mut floor, mut air, mut worst) = (0, 0, 0.0f64);
    for (g, run) in golden.as_array().unwrap().iter().zip(&runs) {
        let d = max_dev(&pts(&g["path"]), &run.path);
        worst = worst.max(d);
        assert!(d < TOL, "{}: path deviates by {d}", run.name);
        if g["surface"] == "floor" { floor += 1 } else { air += 1 }
    }
    assert_eq!((floor, air), (48, 9));
    assert!(worst < TOL);
}

#[test]
fn some_floor_cables_were_really_lifted() {
    let runs = run_all();
    let lifted = runs
        .iter()
        .filter(|r| r.floor.is_some())
        .filter(|r| {
            let base = r.floor.as_ref().unwrap();
            let top = base.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
            r.path.iter().any(|p| p.z > top + 1.0)
        })
        .count();
    assert!(lifted > 0, "no cable crosses an earlier one, so the lift is not exercised");
}

#[test]
fn meshes_match_the_reference() {
    let golden: Value = serde_json::from_str(GOLDEN).unwrap();
    let runs = run_all();
    let mut meshed = 0;
    for (g, run) in golden.as_array().unwrap().iter().zip(&runs) {
        let Some(m) = g.get("mesh") else { continue };
        let rel: Vec<DVec3> = run.path.iter().map(|p| *p - run.origin).collect();
        let tris = mesh(&rel, run.radius, 8);
        assert_eq!(tris.len() as u64, g["tris"].as_u64().unwrap(), "{}", run.name);
        let verts = m.as_array().unwrap();
        assert_eq!(verts.len(), tris.len() * 3);
        let mut worst = (0.0f64, 0.0f64, 0.0f64);
        for (k, v) in verts.iter().enumerate() {
            let f: Vec<f64> = v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
            let ours = tris[k / 3][k % 3];
            worst.0 = worst.0.max(ours.pos.distance(DVec3::new(f[0], f[1], f[2])));
            worst.1 = worst.1.max(ours.normal.distance(DVec3::new(f[3], f[4], f[5])));
            worst.2 = worst.2.max((ours.uv[0] - f[6]).abs().max((ours.uv[1] - f[7]).abs()));
        }
        assert!(worst.0 < TOL && worst.1 < 1e-4 && worst.2 < 1e-4, "{}: mesh deviates {worst:?}", run.name);
        meshed += 1;
    }
    assert!(meshed >= 4);
}

#[test]
fn floor_cables_need_floor_points_and_air_cables_two_points() {
    assert!(rounded_floor(&[DVec3::ZERO; 4], 4.0, 8.0).is_err());
    assert!(fillet(&[DVec3::ZERO], 10.0).is_err());
    let g = [DVec3::new(0.0, 0.0, 300.0), DVec3::new(100.0, 0.0, 300.0)];
    let p = fillet(&g, 10.0).unwrap();
    let low = p.iter().map(|q| q.z).fold(f64::INFINITY, f64::min);
    assert!((low - 290.0).abs() < 0.2, "a level run sags by the sag: {low}");
}

#[test]
fn preview_wires_and_material_files_are_made() {
    let p: Vec<DVec3> = (0..10).map(|i| DVec3::new(i as f64 * 10.0, 0.0, 0.0)).collect();
    let w = preview_wires(&p, 4.0, 8);
    assert!(w.len() >= 8 + 2);
    assert!(w.iter().flatten().all(|q| (q.y * q.y + q.z * q.z).sqrt() - 4.0 < 1e-6));
    let files = rubber_files(DEFAULT_MATERIAL);
    assert_eq!(files[0].0, "materials/hammerpro/cables/rubber.vmt");
    assert!(std::str::from_utf8(&files[0].1).unwrap().contains("$phong"));
    assert!(files[1].0.ends_with(".vtf") && files[1].1.starts_with(b"VTF\0") && files[1].1.len() > 3072);
    assert_eq!(Surface::parse("ceiling"), Some(Surface::Air));
    assert!((origin_of(&p) - DVec3::new(45.0, 0.0, 0.0)).length() < 1e-9);
}
