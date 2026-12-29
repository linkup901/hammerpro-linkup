//! CSEET: the mounted two-texture blend materials (WorldVertexTransition), found by either of their textures.

use std::sync::Arc;

use ahash::AHashMap;
use hp_vmt::{Material, ShaderKind};
use rayon::prelude::*;

use crate::fs::GameFs;
use crate::path::strip_extension;
use crate::source::Source;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlendMaterial {
    pub name: String,
    /// $basetexture (alpha 0) and $basetexture2 (alpha 255), normalized.
    pub textures: [String; 2],
    pub surface_props: [Option<String>; 2],
    pub bump: bool,
    pub env_map: bool,
}

#[derive(Debug, Default)]
pub struct BlendIndex {
    list: Vec<BlendMaterial>,
    by_texture: AHashMap<String, Vec<usize>>,
}

impl BlendIndex {
    fn new(mut list: Vec<BlendMaterial>) -> Self {
        list.sort_by(|a, b| a.name.cmp(&b.name));
        let mut by_texture: AHashMap<String, Vec<usize>> = AHashMap::new();
        for (i, m) in list.iter().enumerate() {
            for t in &m.textures {
                by_texture.entry(t.clone()).or_default().push(i);
            }
        }
        Self { list, by_texture }
    }

    /// The blends that show this texture on one of their two sides.
    pub fn with_texture(&self, texture: &str) -> impl Iterator<Item = &BlendMaterial> {
        let key = hp_vmt::normalize_texture_path(texture);
        self.by_texture.get(key.as_str()).into_iter().flatten().filter_map(|i| self.list.get(*i))
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

/// Whether the material shows its textures with the plain face mapping (no texture transform, no world mapping),
/// so another material of the same texture lands on the same place.
pub fn plain_mapping(mat: &Material) -> bool {
    let identity = |v: &str| {
        let words: Vec<String> =
            v.replace(['"', '[', ']'], " ").split_whitespace().map(str::to_ascii_lowercase).collect();
        let is = |key: &str, count: usize, want: f64| {
            words.iter().position(|w| w == key).is_none_or(|at| {
                (1..=count).all(|k| {
                    words.get(at + k).and_then(|n| n.parse::<f64>().ok()).is_some_and(|n| (n - want).abs() < 1e-6)
                })
            })
        };
        words.first().is_some_and(|w| w == "center" || w == "scale")
            && is("scale", 2, 1.0)
            && is("rotate", 1, 0.0)
            && is("translate", 2, 0.0)
    };
    ["$basetexturetransform", "$basetexturetransform2"].iter().all(|k| mat.get(k).is_none_or(identity))
        && mat.get_f32("$seamless_scale").is_none_or(|s| s == 0.0)
}

fn blend_of(name: &str, mat: &Material) -> Option<BlendMaterial> {
    if mat.shader_kind() != ShaderKind::WorldVertexTransition || !plain_mapping(mat) {
        return None;
    }
    let textures = [mat.base_texture()?, mat.base_texture2()?];
    (textures[0] != textures[1]).then(|| BlendMaterial {
        name: name.to_owned(),
        textures,
        surface_props: [mat.surface_prop().map(str::to_owned), mat.surface_prop2().map(str::to_owned)],
        bump: mat.bump_map().is_some(),
        env_map: mat.env_map().is_some(),
    })
}

fn has(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

impl GameFs {
    /// The blend index when it was already built for the content mounted now.
    pub fn material_blends_ready(&self) -> Option<Arc<BlendIndex>> {
        let generation = self.generation();
        self.inner.assets.blends.lock().as_ref().filter(|(g, _)| *g == generation).map(|(_, i)| Arc::clone(i))
    }

    /// The blend index of the mounted content. The first call after a mount reads every material (call it off
    /// the UI thread where possible); a second caller waits for the first.
    pub fn material_blends(&self) -> Arc<BlendIndex> {
        let _one = self.inner.assets.blends_build.lock();
        if let Some(i) = self.material_blends_ready() {
            return i;
        }
        let generation = self.generation();
        let index = Arc::new(self.build_blends());
        *self.inner.assets.blends.lock() = Some((generation, Arc::clone(&index)));
        index
    }

    fn build_blends(&self) -> BlendIndex {
        let materials = self.materials();
        let winner: AHashMap<&str, u32> = materials.iter().map(|e| (e.name.as_str(), e.source)).collect();
        let snapshot = self.snapshot();
        let blend_in = |source: &Source, path: &str| -> Option<BlendMaterial> {
            let name = strip_extension(path.strip_prefix("materials/").unwrap_or(path));
            let bytes = source.read_cow(path)?;
            let head = bytes.get(..bytes.len().min(512)).unwrap_or(&bytes);
            if has(head, b"patch") && has(&bytes, b"include") {
                blend_of(name, &*self.material(name)?)
            } else if has(&bytes, b"$basetexture2") {
                blend_of(name, &hp_vmt::parse_bytes(&bytes).ok()?)
            } else {
                None
            }
        };
        let found: Vec<Vec<BlendMaterial>> = snapshot
            .par_iter()
            .filter(|s| s.is_enabled())
            .map(|source| {
                let mut paths: Vec<String> = Vec::new();
                source.for_each_path("materials", Some("vmt"), &mut |path| {
                    let name = strip_extension(path.strip_prefix("materials/").unwrap_or(path));
                    // materials/maps holds the compiler's own copies of a map's materials.
                    if !name.starts_with("maps/") && winner.get(name) == Some(&source.id) {
                        paths.push(path.to_owned());
                    }
                });
                paths.par_iter().filter_map(|p| blend_in(source, p)).collect()
            })
            .collect();
        BlendIndex::new(found.into_iter().flatten().collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::GameFs;
    use crate::test_util::TempDir;

    #[test]
    fn blends_are_found_by_either_texture_and_through_patches() {
        let tmp = TempDir::new("blends");
        let put = |name: &str, text: &str| tmp.write(&format!("g/materials/{name}.vmt"), text.as_bytes());
        put("n/dirt", "LightmappedGeneric { $basetexture n/dirt }");
        put("n/a", "WorldVertexTransition { $basetexture N\\Dirt $basetexture2 n/grass $surfaceprop2 grass }");
        put("n/b", "patch { include materials/n/a.vmt replace { $basetexture n/rock $basetexture2 n/dirt } }");
        let moved = |s: u32| format!("$basetexturetransform \"center .5 .5 scale {s} {s} rotate 0 translate 0 0\"");
        put("n/moved", &format!("WorldVertexTransition {{ $basetexture n/dirt $basetexture2 n/x {} }}", moved(2)));
        put("n/fine", &format!("WorldVertexTransition {{ $basetexture n/x $basetexture2 n/y {} }}", moved(1)));
        put("maps/m/n/a_1_2_3", "WorldVertexTransition { $basetexture n/dirt $basetexture2 n/grass }");
        let fs = GameFs::empty();
        fs.add_game_dir(&tmp.path().join("g")).unwrap();
        assert!(fs.material_blends_ready().is_none());
        let i = fs.material_blends();
        assert_eq!(i.with_texture("n/dirt").map(|b| b.name.as_str()).collect::<Vec<_>>(), ["n/a", "n/b"]);
        assert_eq!(i.with_texture("n/y").count(), 1);
        assert_eq!(i.with_texture("n/dirt").next().unwrap().surface_props[1].as_deref(), Some("grass"));
        assert!(std::sync::Arc::ptr_eq(&i, &fs.material_blends()));
        fs.refresh();
        assert!(fs.material_blends_ready().is_none());
    }
}
