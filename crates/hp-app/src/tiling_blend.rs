//! CSEET: the blend fix for visible terrain tiling, content side: which ground materials really blend by
//! displacement alpha, and which mounted blend materials a plain one can be swapped for (best first).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hp_editor::limits::integrity::TILING_MIN_FACES;
use hp_editor::seamless::tiling::{BlendContent, BlendSwap, BlendUse};
use hp_editor::{Document, FaceRef};
use hp_fs::{BlendIndex, GameFs};

use crate::state::{AppState, AssetStatus, AssetsApi};

/// A mounted blend material that shows the texture of a plain one on one of its sides.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendCandidate {
    pub material: String,
    /// The texture that gets mixed in, and its surface property.
    pub other_texture: String,
    pub surface_prop: Option<String>,
    /// How far the average colours of the two textures are apart (0: the same).
    pub colour_difference: Option<f64>,
    /// The map uses this material already.
    pub in_map: bool,
    pub swap: BlendSwap,
    /// A test, sky or wet copy (listed only when there is nothing better).
    pub copy: bool,
    score: f64,
}

/// A ground material with one texture, its displacements in scope and what it can be swapped for.
#[derive(Clone, Debug, PartialEq)]
pub struct PlainGround {
    pub material: String,
    pub displacements: usize,
    pub candidates: Vec<BlendCandidate>,
}

/// What the blend fix knows: the shaders of the ground materials in scope and the swaps of the plain ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlendPlan {
    pub content: BlendContent,
    pub plain: Vec<PlainGround>,
}

/// Whether the shader mixes $basetexture and $basetexture2 by the displacement's vertex alpha.
pub fn blends_by_alpha(mat: &hp_vmt::Material) -> bool {
    mat.is_blend() || mat.shader.eq_ignore_ascii_case("BS2_SSTTerrain") && mat.base_texture2().is_some()
}

/// Words that mark a generated, test, sky or wet copy of a material.
const COPY_WORDS: &[&str] = &[
    "sst", "review", "sky", "skyns", "skybox", "wet", "test", "tests", "tmp", "temp", "copy", "backup", "bak", "old", "dev",
    "preview", "debug", "noprop",
];

fn is_copy(name: &str) -> bool {
    name.split(['/', '_', '-', '.', ' ']).any(|w| {
        // Numbered pieces of a split material: name_p00, name_p01.
        if w.len() > 2 && w.strip_prefix('p').is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())) {
            return true;
        }
        let w = w.trim_end_matches(|c: char| c.is_ascii_digit());
        COPY_WORDS.iter().any(|x| w.eq_ignore_ascii_case(x))
    })
}

/// Surfaces that lie next to each other in nature or in a street, by surface property.
fn family(prop: &str) -> u8 {
    let p = prop.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| p.contains(w));
    if any(&["dirt", "grass", "gravel", "mud", "sand", "foliage", "leaves", "earth"]) {
        1
    } else if any(&["snow", "ice"]) {
        2
    } else if any(&["rock", "boulder", "stone"]) {
        3
    } else if any(&["concrete", "asphalt", "tile", "brick", "plaster"]) {
        4
    } else {
        5
    }
}

fn family_step(a: u8, b: u8) -> f64 {
    match (a.min(b), a.max(b)) {
        (x, y) if x == y => 0.0,
        (1, 3) | (2, 3) | (3, 4) => 0.3,
        _ => 0.6,
    }
}

/// Average colour as shown on screen (the VTF header stores it linear).
fn colour(fs: &GameFs, texture: &str) -> Option<[f64; 3]> {
    let r = fs.texture_info(texture)?.reflectivity;
    r.iter().all(|c| c.is_finite() && *c > 0.0).then(|| r.map(|c| f64::from(c).powf(1.0 / 2.2)))
}

/// The mounted blends of a plain material's texture, best first: same kind of surface, similar average colour, used
/// in the map already, short path.
pub fn candidates(fs: &GameFs, index: &BlendIndex, material: &str, used: &HashSet<String>) -> Vec<BlendCandidate> {
    let Some(mat) = fs.material(material).filter(|m| hp_fs::plain_mapping(m)) else { return Vec::new() };
    let Some(texture) = mat.base_texture() else { return Vec::new() };
    let Some(size) = fs.texture_size(&texture).filter(|s| s.0 > 0 && s.1 > 0) else { return Vec::new() };
    let own_colour = colour(fs, &texture);
    let own_prop = mat.surface_prop().unwrap_or("default").to_owned();
    let mut out: Vec<BlendCandidate> = index
        .with_texture(&texture)
        .filter_map(|b| {
            let second = b.textures[1] == texture;
            let other = if second { &b.textures[0] } else { &b.textures[1] };
            let other_size = fs.texture_size(other).filter(|s| s.0 > 0 && s.1 > 0)?;
            let first = if second { other_size } else { size };
            let prop = b.surface_props[usize::from(!second)].clone().or_else(|| b.surface_props[0].clone());
            let apart = own_colour.zip(colour(fs, other)).map(|(a, b)| {
                a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f64>().sqrt()
            });
            let in_map = used.contains(&b.name);
            let mut score = 2.0 * apart.unwrap_or(0.3);
            score += prop.as_deref().map_or(0.3, |p| family_step(family(p), family(&own_prop)));
            score += 0.003 * b.name.len() as f64;
            score += if b.env_map && mat.env_map().is_none() { 0.3 } else { 0.0 };
            score += if !b.bump && mat.bump_map().is_some() { 0.15 } else { 0.0 };
            score -= if in_map { 0.2 } else { 0.0 };
            Some(BlendCandidate {
                material: b.name.clone(),
                other_texture: other.clone(),
                surface_prop: prop,
                colour_difference: apart,
                in_map,
                swap: BlendSwap {
                    material: b.name.clone(),
                    second,
                    size_ratio: [
                        f64::from(first.0) / f64::from(size.0),
                        f64::from(first.1) / f64::from(size.1),
                    ],
                },
                copy: is_copy(&b.name),
                score,
            })
        })
        .collect();
    if out.iter().any(|c| !c.copy) {
        out.retain(|c| !c.copy);
    }
    out.sort_by(|a, b| a.score.total_cmp(&b.score).then_with(|| a.material.cmp(&b.material)));
    out
}

/// Looks up the ground materials of these faces (None: the whole map, where a plain material counts only from the
/// number of displacements the tiling check starts at). `pick`: the blend material to use instead of the best one.
pub fn plan(
    fs: &GameFs,
    index: &BlendIndex,
    doc: &Document,
    faces: Option<&[FaceRef]>,
    pick: Option<&str>,
) -> Result<BlendPlan, String> {
    let only: Option<HashSet<FaceRef>> = faces.map(|f| f.iter().copied().collect());
    let mut ground: BTreeMap<String, usize> = BTreeMap::new();
    let mut used: HashSet<String> = HashSet::new();
    for (id, node) in doc.scene().solids() {
        for (i, side) in node.solid.sides.iter().enumerate() {
            let key = hp_vmt::normalize_material_name(&side.material);
            if side.disp.is_some() && only.as_ref().is_none_or(|o| o.contains(&FaceRef::new(*id, i))) {
                *ground.entry(key.clone()).or_default() += 1;
            }
            used.insert(key);
        }
    }
    let pick = pick.map(hp_vmt::normalize_material_name).filter(|p| !p.is_empty());
    let mut out = BlendPlan::default();
    let mut picked = pick.is_none();
    for (material, displacements) in ground {
        let real = fs.material(&material).is_some_and(|m| blends_by_alpha(&m));
        if real {
            out.content.set(&material, BlendUse::Real);
            continue;
        }
        if faces.is_none() && displacements < TILING_MIN_FACES {
            out.content.set(&material, BlendUse::Plain(None));
            continue;
        }
        let list = candidates(fs, index, &material, &used);
        let mut swap = list.first().map(|c| c.swap.clone());
        if let Some(p) = &pick {
            let hit = list.iter().find(|c| c.material == *p).map(|c| c.swap.clone()).or_else(|| copy_pick(fs, index, &material, p));
            if let Some(hit) = hit {
                swap = Some(hit);
                picked = true;
            }
        }
        out.content.set(&material, BlendUse::Plain(swap));
        out.plain.push(PlainGround { material, displacements, candidates: list });
    }
    if !picked {
        let p = pick.unwrap_or_default();
        let all: Vec<&str> =
            out.plain.iter().flat_map(|g| g.candidates.iter().map(|c| c.material.as_str())).take(20).collect();
        return Err(if all.is_empty() {
            format!("{p} is not a mounted blend material with the texture of this ground, and there is none")
        } else {
            format!("{p} is not a mounted blend material with the texture of this ground; these are: {}", all.join(", "))
        });
    }
    Ok(out)
}

/// A copy that the list leaves out can still be asked for by name.
fn copy_pick(fs: &GameFs, index: &BlendIndex, material: &str, pick: &str) -> Option<BlendSwap> {
    let mat = fs.material(material).filter(|m| hp_fs::plain_mapping(m))?;
    let texture = mat.base_texture()?;
    let b = index.with_texture(&texture).find(|b| b.name == pick)?;
    let (w, h) = fs.texture_size(&texture).filter(|s| s.0 > 0 && s.1 > 0)?;
    let first = fs.texture_size(&b.textures[0])?;
    Some(BlendSwap {
        material: b.name.clone(),
        second: b.textures[1] == texture,
        size_ratio: [f64::from(first.0) / f64::from(w), f64::from(first.1) / f64::from(h)],
    })
}

/// The mounted content, when it is ready.
pub fn content(assets: &dyn AssetsApi) -> Option<&GameFs> {
    assets.fs().filter(|_| assets.status() == AssetStatus::Ready)
}

/// How long a fix waits for the blend index. A mod with thousands of loose materials takes longer the first time.
const INDEX_WAIT: Duration = Duration::from_millis(1500);

/// The plan of a fix that is about to run. Without mounted content the plan is empty and the names decide; an error
/// when the blend index is still being read (see [`warm`]).
pub fn plan_of(state: &AppState, faces: Option<&[FaceRef]>, pick: Option<&str>) -> Result<BlendPlan, String> {
    let Some(fs) = content(&*state.assets) else {
        return match pick {
            Some(p) => Err(format!("{p}: no game content is mounted, so blend materials are not known")),
            None => Ok(BlendPlan::default()),
        };
    };
    let started = Instant::now();
    let index = loop {
        if let Some(i) = fs.material_blends_ready() {
            break i;
        }
        warm(fs);
        if started.elapsed() > INDEX_WAIT {
            return Err("the mounted blend materials are still being read, try again in a few seconds".to_owned());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    plan(fs, &index, &state.doc, faces, pick)
}

/// Builds the blend index in the background (once per content), so the fix and its list open at once.
pub fn warm(fs: &GameFs) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if fs.material_blends_ready().is_some() || BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let fs = fs.clone();
    let spawned = std::thread::Builder::new().name("hp-blends".into()).spawn(move || {
        hp_sched::lower_current_thread(hp_sched::Level::BelowNormal);
        let t = Instant::now();
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fs.material_blends()));
        match done {
            Ok(i) => log::info!("blend materials: {} found in {} ms", i.len(), t.elapsed().as_millis()),
            Err(_) => log::error!("reading the blend materials failed (panic)"),
        }
        BUSY.store(false, Ordering::Release);
    });
    if let Err(e) = spawned {
        BUSY.store(false, Ordering::Release);
        log::error!("cannot start the blend material reader: {e}");
    }
}

/// The plan for a menu that is open now: None while the blend index is still being read.
pub fn plan_ready(assets: &dyn AssetsApi, doc: &Document, faces: Option<&[FaceRef]>) -> Option<Arc<BlendPlan>> {
    let Some(fs) = content(assets) else { return Some(Arc::default()) };
    let Some(index) = fs.material_blends_ready() else {
        warm(fs);
        return None;
    };
    Some(Arc::new(plan(fs, &index, doc, faces, None).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::var_os("HP_SCRATCH").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let dir = root.join("hammerpro-tiling-blend").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn candidates_are_ranked_and_copies_left_out() {
        let fs = crate::testing::blend_content(&scratch("rank"));
        let index = fs.material_blends();
        let names = |used: &HashSet<String>| -> Vec<String> {
            candidates(&fs, &index, "N/DIRT", used).into_iter().map(|c| c.material).collect()
        };
        let none = HashSet::new();
        assert_eq!(names(&none), ["n/patched", "n/grassdirt", "n/dirt_glow"]);
        assert_eq!(names(&HashSet::from(["n/grassdirt".to_owned()])), ["n/grassdirt", "n/patched", "n/dirt_glow"]);
        let list = candidates(&fs, &index, "n/dirt", &none);
        assert!(list[0].swap.second && !list[2].swap.second);
        assert_eq!(list[0].swap.size_ratio, [0.5, 0.5], "the mapping counts in texels of the 32 grass");
        assert_eq!(list[2].swap.size_ratio, [1.0, 1.0]);
        assert_eq!(list[0].surface_prop.as_deref(), Some("grass"));
        assert!(list[0].colour_difference.unwrap() < list[2].colour_difference.unwrap());
        assert!(copy_pick(&fs, &index, "n/dirt", "n/dirt_grass_wet").is_some());
        assert!(is_copy("nature/trail_p01") && !is_copy("nature/pine_path"));
        assert!(is_copy("sst_sky/a") && is_copy("nature/dirt_review2") && !is_copy("nature/blendsand"));
        assert!(candidates(&fs, &index, "n/lonely", &none).is_empty());
    }
}
