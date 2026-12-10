//! CSEET: full fog visibility (ported from the Map Audit Tool's fog/fade audit), an extension of the
//! fade and sky fog checks of `check_fades_and_fog`.
//!
//! Fog does not cull anything: past the fog end of an opaque fog (max density 1) objects are drawn in plain
//! fog color, which costs the same as drawing them in view. Only Far Z Clip (`farz`) on the
//! env_fog_controller and the prop fade distances stop drawing them. These checks report:
//! - `fog_farz_beyond_fog`: the fog is opaque from its end but Far Z Clip is off or farther (fix: farz = end);
//! - `prop_fade_beyond_fog`: props that fade out later than the fog end, so they are drawn fully fogged
//!   (fix: fade them out at the fog end);
//! - `fogged_out_drawn`: props and brushes farther than the fog end from every player start and landmark,
//!   still drawn (props get the fade fix; brushes need Far Z Clip);
//! - `fog_controller_missing`: a fog_volume or a SetFogController output names no env_fog_controller;
//! - `fog_volume_sky_differs`: a controller used by fog volumes or triggers does not match the 3D skybox
//!   fog (sky_camera), a visible seam at the horizon while it is active (information only).

use std::collections::HashMap;

use glam::DVec3;

use super::checks::problem;
use super::snapshot::MapSnapshot;
use crate::document::Document;
use crate::problems::{Problem, Severity};
use crate::selection::ObjRef;
use crate::{EditResult, Id};

/// Undo label of the fog visibility fixes.
pub const FOG_FIX_LABEL: &str = "Cull fogged out objects";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogValues {
    pub id: Id,
    pub enabled: bool,
    pub start: f64,
    pub end: f64,
    pub max_density: f64,
    /// 0 when off.
    pub farz: f64,
}

impl FogValues {
    pub fn of(e: &hp_vmf::Entity) -> Self {
        let num = |k: &str, d: f64| e.get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        Self {
            id: e.id,
            enabled: num("fogenable", 0.0) != 0.0,
            start: num("fogstart", 0.0),
            end: num("fogend", 10000.0),
            max_density: num("fogmaxdensity", 1.0),
            farz: num("farz", 0.0).max(0.0),
        }
    }

    /// The distance from which the fog hides everything, when it does.
    pub fn opaque_from(&self) -> Option<f64> {
        (self.enabled && self.max_density >= 0.999 && self.end > 0.0).then_some(self.end)
    }

    /// Far Z Clip stops drawing at or before the opaque fog.
    pub fn farz_culls(&self) -> bool {
        self.opaque_from().is_some_and(|end| self.farz > 0.0 && self.farz <= end + 1.0)
    }
}

/// The env_fog_controller the game uses: the last with the Master flag, else the first.
pub fn game_controller<'a>(controllers: &[&'a hp_vmf::Entity]) -> Option<&'a hp_vmf::Entity> {
    let master = |e: &&hp_vmf::Entity| {
        e.get("spawnflags").and_then(|v| v.trim().parse::<u32>().ok()).is_some_and(|f| f & 1 != 0)
    };
    controllers.iter().rev().find(|e| master(e)).or_else(|| controllers.first()).copied()
}

/// Suggested fade distances for a prop that should be gone at the fog end.
pub fn suggested_fade(fog: &FogValues) -> (f64, f64) {
    let end = fog.end.ceil();
    let start = (fog.start.max(end * 0.75)).min(end - 1.0).max(0.0).floor();
    (start, end)
}

fn num(e: &hp_vmf::Entity, k: &str) -> Option<f64> {
    e.get(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn is_viewpoint(class: &str) -> bool {
    class.starts_with("info_player_") || class == "info_landmark"
}

pub(crate) fn check_fog_visibility(
    snap: &MapSnapshot,
    controllers: &[&hp_vmf::Entity],
    skies: &[&hp_vmf::Entity],
    out: &mut Vec<Problem>,
) {
    let visible = |e: &hp_vmf::Entity| !snap.hidden_entities.contains(&e.id);
    if let Some(game) = game_controller(controllers) {
        let fog = FogValues::of(game);
        if let Some(end) = fog.opaque_from() {
            if !fog.farz_culls() {
                let suggest = end.ceil();
                let now = if fog.farz > 0.0 { format!("{}", fog.farz) } else { "off".to_owned() };
                out.push(
                    problem(
                        Severity::Info,
                        "fog_farz_beyond_fog",
                        format!(
                            "env_fog_controller {}: the fog hides everything from {end} units, but Far Z Clip is {now}: \
                             objects past the fog are still drawn. Set Far Z Clip to {suggest}",
                            game.id
                        ),
                        vec![ObjRef::Entity(game.id)],
                        true,
                    )
                    .with_args(vec![game.id.to_string(), format!("{end}"), now, format!("{suggest}")]),
                );
                let (lo, hi) = suggested_fade(&fog);
                let mut late: Vec<ObjRef> = Vec::new();
                let mut fogged: Vec<ObjRef> = Vec::new();
                let views: Vec<DVec3> = snap
                    .entities
                    .iter()
                    .map(|r| &r.entity)
                    .filter(|e| visible(e) && is_viewpoint(&e.classname.to_ascii_lowercase()))
                    .filter_map(|e| e.origin())
                    .collect();
                let far = |p: DVec3| !views.is_empty() && views.iter().all(|v| (*v - p).length() > end);
                for r in &snap.entities {
                    let e = &r.entity;
                    if !visible(e) || !e.classname.to_ascii_lowercase().starts_with("prop_") {
                        continue;
                    }
                    let max = num(e, "fademaxdist").unwrap_or(0.0);
                    if max > end + 1.0 {
                        late.push(ObjRef::Entity(e.id));
                    } else if max <= 0.0 && e.origin().is_some_and(far) {
                        fogged.push(ObjRef::Entity(e.id));
                    }
                }
                if !late.is_empty() {
                    let n = late.len();
                    out.push(
                        problem(
                            Severity::Info,
                            "prop_fade_beyond_fog",
                            format!(
                                "{n} props fade out farther than the fog end ({end}): they are drawn fully fogged. \
                                 Fade them from {lo} to {hi}"
                            ),
                            late,
                            true,
                        )
                        .with_args(vec![n.to_string(), format!("{end}"), format!("{lo}"), format!("{hi}")]),
                    );
                }
                let mut brushes = 0usize;
                if !views.is_empty() {
                    for s in &snap.solids {
                        if snap.hidden_solids.contains(&s.id) || s.bounds.is_empty() {
                            continue;
                        }
                        if views.iter().all(|v| (v.clamp(s.bounds.min, s.bounds.max) - *v).length() > end) {
                            brushes += 1;
                        }
                    }
                }
                if !fogged.is_empty() || brushes > 0 {
                    let n = fogged.len();
                    out.push(
                        problem(
                            Severity::Info,
                            "fogged_out_drawn",
                            format!(
                                "{n} props and {brushes} brushes are farther than the fog end ({end}) from every player \
                                 start and landmark: fully fogged but still drawn. Fade the props from {lo} to {hi}; \
                                 Far Z Clip culls the brushes"
                            ),
                            fogged,
                            n > 0,
                        )
                        .with_args(vec![
                            n.to_string(),
                            brushes.to_string(),
                            format!("{end}"),
                            format!("{lo}"),
                            format!("{hi}"),
                        ]),
                    );
                }
            }
        }
    }
    // Controllers named by fog volumes and SetFogController outputs.
    let by_name: HashMap<String, Vec<&hp_vmf::Entity>> = controllers.iter().fold(HashMap::new(), |mut m, e| {
        if let Some(n) = e.get("targetname").map(str::trim).filter(|n| !n.is_empty()) {
            m.entry(n.to_ascii_lowercase()).or_default().push(*e);
        }
        m
    });
    let mut users: Vec<(String, Id)> = Vec::new();
    for r in &snap.entities {
        let e = &r.entity;
        if !visible(e) {
            continue;
        }
        if e.classname.eq_ignore_ascii_case("fog_volume")
            && let Some(n) = e.get("FogName").map(str::trim).filter(|n| !n.is_empty())
        {
            users.push((n.to_owned(), e.id));
        }
        for c in &e.connections {
            if c.input.trim().eq_ignore_ascii_case("SetFogController") && !c.param.trim().is_empty() {
                users.push((c.param.trim().to_owned(), e.id));
            }
        }
    }
    let mut missing: HashMap<String, Vec<Id>> = HashMap::new();
    let mut used: Vec<&hp_vmf::Entity> = Vec::new();
    for (name, id) in &users {
        match by_name.get(&name.to_ascii_lowercase()) {
            None => missing.entry(name.clone()).or_default().push(*id),
            Some(list) => {
                for c in list {
                    if !used.iter().any(|u| u.id == c.id) {
                        used.push(c);
                    }
                }
            }
        }
    }
    let mut missing: Vec<(String, Vec<Id>)> = missing.into_iter().collect();
    missing.sort();
    for (name, mut ids) in missing {
        ids.sort_unstable();
        ids.dedup();
        out.push(
            problem(
                Severity::Warning,
                "fog_controller_missing",
                format!("{} entities use the fog controller \"{name}\", but no env_fog_controller has that name", ids.len()),
                ids.into_iter().map(ObjRef::Entity).collect(),
                false,
            )
            .with_args(vec![name]),
        );
    }
    let sky_fog: Vec<&hp_vmf::Entity> = skies.iter().copied().filter(|s| FogValues::of(s).enabled).collect();
    if let [sky] = sky_fog.as_slice() {
        const KEYS: [&str; 4] = ["fogcolor", "fogstart", "fogend", "fogenable"];
        let norm = |e: &hp_vmf::Entity, k: &str| e.get(k).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        used.sort_by_key(|c| c.id);
        for c in used {
            let keys: Vec<&str> = KEYS.iter().copied().filter(|k| norm(c, k) != norm(sky, k)).collect();
            if keys.is_empty() {
                continue;
            }
            out.push(
                problem(
                    Severity::Info,
                    "fog_volume_sky_differs",
                    format!(
                        "env_fog_controller {} (used by fog volumes or triggers) differs from the 3D skybox fog \
                         (sky_camera {}) in: {}. The horizon may show a seam while it is active",
                        c.id,
                        sky.id,
                        keys.join(", ")
                    ),
                    vec![ObjRef::Entity(c.id), ObjRef::Entity(sky.id)],
                    false,
                )
                .with_args(vec![c.id.to_string(), sky.id.to_string(), keys.join(", ")]),
            );
        }
    }
}

impl Document {
    /// Fixes `fog_farz_beyond_fog` (Far Z Clip at the fog end), `prop_fade_beyond_fog` and `fogged_out_drawn`
    /// (props fade out at the fog end). One undo step.
    pub(crate) fn fix_fog_visibility(&mut self, p: &Problem) -> EditResult<bool> {
        let arg = |i: usize| p.args.get(i).cloned().unwrap_or_default();
        match p.code {
            "fog_farz_beyond_fog" => {
                let Ok(id) = arg(0).parse::<Id>() else { return Ok(false) };
                let value = arg(3);
                if value.parse::<f64>().is_err() {
                    return Ok(false);
                }
                Ok(self.tx(FOG_FIX_LABEL, |doc| doc.set_entity_key(&[id], "farz", &value))? > 0)
            }
            "prop_fade_beyond_fog" | "fogged_out_drawn" => {
                let (lo, hi) = if p.code == "prop_fade_beyond_fog" { (arg(2), arg(3)) } else { (arg(3), arg(4)) };
                if lo.parse::<f64>().is_err() || hi.parse::<f64>().is_err() {
                    return Ok(false);
                }
                let ids: Vec<Id> = p
                    .objects
                    .iter()
                    .filter_map(|o| match o {
                        ObjRef::Entity(id) if self.scene().entity(*id).is_some() => Some(*id),
                        _ => None,
                    })
                    .collect();
                if ids.is_empty() {
                    return Ok(false);
                }
                let n = self.tx(FOG_FIX_LABEL, |doc| {
                    let a = doc.set_entity_key(&ids, "fademindist", &lo)?;
                    let b = doc.set_entity_key(&ids, "fademaxdist", &hi)?;
                    Ok(a + b)
                })?;
                Ok(n > 0)
            }
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Owner;
    use crate::limits::checks::{CheckOptions, NoKnowledge, check_snapshot};

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    #[test]
    fn fogged_out_props_and_farz() {
        let mut doc = Document::new_empty();
        doc.create_point_entity(
            "env_fog_controller",
            DVec3::ZERO,
            &[kv("targetname", "world_fog"), kv("fogenable", "1"), kv("fogstart", "500"), kv("fogend", "2000"), kv("fogmaxdensity", "1")],
        )
        .expect("fog");
        doc.create_point_entity("info_player_start", DVec3::ZERO, &[]).expect("start");
        let late = doc
            .create_point_entity("prop_static", DVec3::new(100.0, 0.0, 0.0), &[kv("model", "models/a.mdl"), kv("fademaxdist", "5000")])
            .expect("late");
        let far = doc
            .create_point_entity("prop_static", DVec3::new(6000.0, 0.0, 0.0), &[kv("model", "models/a.mdl")])
            .expect("far");
        doc.create_point_entity("prop_static", DVec3::new(300.0, 0.0, 0.0), &[kv("model", "models/a.mdl")]).expect("near");
        doc.create_solid(
            crate::tests::box_sides(DVec3::new(8000.0, 0.0, 0.0), DVec3::new(8064.0, 64.0, 64.0), "DEV/WALL"),
            Owner::World,
        )
        .expect("far brush");
        let p = check_snapshot(&MapSnapshot::capture(&doc), &NoKnowledge, &CheckOptions::default());
        let farz = p.iter().find(|x| x.code == "fog_farz_beyond_fog").expect("farz");
        assert_eq!(farz.args[3], "2000");
        let l = p.iter().find(|x| x.code == "prop_fade_beyond_fog").expect("late");
        assert_eq!(l.objects, vec![ObjRef::Entity(late)]);
        assert_eq!((l.args[2].as_str(), l.args[3].as_str()), ("1500", "2000"));
        let f = p.iter().find(|x| x.code == "fogged_out_drawn").expect("fogged");
        assert_eq!(f.objects, vec![ObjRef::Entity(far)]);
        assert_eq!(f.args[1], "1");
        assert!(doc.fix_problem(l).expect("fix"));
        assert!(doc.fix_problem(f).expect("fix"));
        assert!(doc.fix_problem(farz).expect("fix"));
        let p = check_snapshot(&MapSnapshot::capture(&doc), &NoKnowledge, &CheckOptions::default());
        assert!(
            !p.iter().any(|x| matches!(x.code, "fog_farz_beyond_fog" | "prop_fade_beyond_fog" | "fogged_out_drawn")),
            "{p:?}"
        );
    }

    #[test]
    fn thin_fog_hides_nothing() {
        let mut doc = Document::new_empty();
        doc.create_point_entity("env_fog_controller", DVec3::ZERO, &[kv("fogenable", "1"), kv("fogend", "2000"), kv("fogmaxdensity", "0.6")])
            .expect("fog");
        doc.create_point_entity("prop_static", DVec3::ZERO, &[kv("model", "m.mdl"), kv("fademaxdist", "9000")]).expect("p");
        let p = check_snapshot(&MapSnapshot::capture(&doc), &NoKnowledge, &CheckOptions::default());
        assert!(!p.iter().any(|x| x.code.contains("fog") && x.code != "sky_fog_differs"), "{p:?}");
    }

    #[test]
    fn fog_volumes_and_triggers_agree_with_the_sky() {
        let mut doc = Document::new_empty();
        doc.create_point_entity("env_fog_controller", DVec3::ZERO, &[kv("targetname", "outside"), kv("fogenable", "1"), kv("fogend", "4000"), kv("fogcolor", "200 200 200"), kv("farz", "4000")])
            .expect("world");
        let cave = doc
            .create_point_entity("env_fog_controller", DVec3::ZERO, &[kv("targetname", "cave"), kv("fogenable", "1"), kv("fogend", "800"), kv("fogcolor", "20 20 20"), kv("farz", "800")])
            .expect("cave");
        let sky = doc
            .create_point_entity("sky_camera", DVec3::splat(-3000.0), &[kv("fogenable", "1"), kv("fogend", "4000"), kv("fogcolor", "200 200 200")])
            .expect("sky");
        let vol = doc.create_point_entity("fog_volume", DVec3::ZERO, &[kv("FogName", "cave")]).expect("vol");
        let bad = doc.create_point_entity("fog_volume", DVec3::ZERO, &[kv("FogName", "nowhere")]).expect("bad");
        let p = check_snapshot(&MapSnapshot::capture(&doc), &NoKnowledge, &CheckOptions::default());
        let m = p.iter().find(|x| x.code == "fog_controller_missing").expect("missing");
        assert_eq!(m.objects, vec![ObjRef::Entity(bad)]);
        let s: Vec<_> = p.iter().filter(|x| x.code == "fog_volume_sky_differs").collect();
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].objects, vec![ObjRef::Entity(cave), ObjRef::Entity(sky)]);
        assert!(s[0].args[2].contains("fogcolor") && s[0].args[2].contains("fogend"));
        let _ = vol;
    }
}
