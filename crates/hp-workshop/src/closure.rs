//! The one place Prep for Workshop calls Hammer Pro's dependency resolver (`hp_fs::deps`).
//!
//! The audit reads what a compiled map names (BSP lumps and entity keys, see `scan::map_roots`) and asks the
//! resolver what those names need: VMT textures and include materials, model parts and include models, sky sides,
//! wave files. Keeping the call here means a change of `resolve_dependencies` upstream touches this file only.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use hp_fs::deps::{DepKind, DepRoot, DependencyGraph, DepsCache, ResolveOptions, RootKind};
use hp_fs::{GameFs, SourceMount, SourceMountKind, SourceOrigin};

use crate::rules::Target;
use crate::scan::{self, ModScan};

/// A file system of its own: the mod folder, the mod's VPKs and (when installed) the target's stock VPKs.
pub struct Resolver {
    fs: Option<GameFs>,
    cache: DepsCache,
    /// Whether the target game's stock VPKs are mounted under the mod.
    pub stock_mounted: bool,
    /// Why the resolver could not mount everything (the audit reports it).
    pub error: Option<String>,
}

/// What one map needs, as the resolver saw it.
#[derive(Default)]
pub struct Closure {
    /// Every file found or asked for, by virtual path (found in the mod, in stock, or nowhere).
    pub needed: BTreeSet<String>,
    /// Asked for and found in no mounted source.
    pub missing: BTreeSet<String>,
    /// Files the user unticked in Map assets for this map: neither needed nor missing.
    pub left_out: BTreeSet<String>,
    /// Material files the map uses that come from the mod (the audit reads their shaders).
    pub materials: Vec<String>,
}

fn mount(kind: SourceMountKind, label: &str, path: &Path, origin: SourceOrigin) -> SourceMount {
    SourceMount { kind, label: label.to_owned(), path: path.to_path_buf(), enabled: true, origin }
}

impl Resolver {
    pub fn new(scan: &ModScan, target: &Target, install: Option<&Path>) -> Resolver {
        let mut mounts = vec![mount(SourceMountKind::Dir, "mod", &scan.root, SourceOrigin::GameLoose)];
        for v in &scan.vpks {
            mounts.push(mount(SourceMountKind::Vpk, "mod VPK", v, SourceOrigin::Addon));
        }
        let own = mounts.len();
        if let Some(install) = install {
            for v in &target.stock_vpks {
                let p = install.join(v);
                if p.is_file() {
                    mounts.push(mount(SourceMountKind::Vpk, "stock", &p, SourceOrigin::BaseGame));
                }
            }
        }
        let open = |m: &[SourceMount]| GameFs::from_source_mounts(Some(scan.root.clone()), Some(scan.root.clone()), m);
        let done = |fs, stock_mounted, error| Resolver { fs, cache: DepsCache::new(), stock_mounted, error };
        match open(&mounts) {
            Ok(fs) => done(Some(fs), mounts.len() > own, None),
            Err(first) => match open(&mounts[..own]).or_else(|_| open(&mounts[..1])) {
                Ok(fs) => done(Some(fs), false, Some(first.to_string())),
                Err(e) => done(None, false, Some(e.to_string())),
            },
        }
    }

    /// Resolves the roots of one map. `left_out` is asked which files of the graph the user unticked.
    pub fn closure(
        &self,
        map: &str,
        roots: &[DepRoot],
        left_out: &dyn Fn(&DependencyGraph) -> HashSet<String>,
    ) -> Closure {
        let mut c = Closure::default();
        let Some(fs) = &self.fs else {
            return c;
        };
        let opts = ResolveOptions { map_name: map, ..ResolveOptions::default() };
        let graph = fs.resolve_dependencies(roots, &opts, &self.cache);
        let left: HashSet<String> = left_out(&graph).into_iter().map(|p| scan::norm(&p)).collect();
        for n in &graph.nodes {
            // The resolver writes this manifest itself; the mod's own copy (if any) is listed by the audit.
            if n.generated.is_some() {
                continue;
            }
            let v = scan::norm(&n.vpath);
            if left.contains(&v) {
                c.left_out.insert(v);
                continue;
            }
            if n.kind == DepKind::Material && matches!(n.origin, Some(SourceOrigin::GameLoose | SourceOrigin::Addon)) {
                c.materials.push(v.clone());
            }
            c.needed.insert(v);
        }
        for m in &graph.missing {
            // Names that are not files (a sound script entry, a particle system) are not file findings.
            let file_kind = matches!(
                m.kind,
                DepKind::Material | DepKind::Texture | DepKind::Model | DepKind::ModelPart | DepKind::Sound | DepKind::File
            );
            if !file_kind || !m.name.contains('.') {
                continue;
            }
            let v = scan::norm(&m.name);
            if left.contains(&v) {
                c.left_out.insert(v);
            } else {
                c.needed.insert(v.clone());
                c.missing.insert(v);
            }
        }
        c
    }
}

pub fn root(kind: RootKind, name: &str, why: &str) -> DepRoot {
    DepRoot { kind, name: name.to_owned(), why: why.to_owned() }
}

/// Per map: the ticks of the Map assets tab, given to the audit by the editor (hp-workshop has no UI).
pub type LeftOutFn<'a> = &'a dyn Fn(&str, &DependencyGraph) -> HashSet<String>;

pub fn nothing_left_out(_map: &str, _graph: &DependencyGraph) -> HashSet<String> {
    HashSet::new()
}

/// Entry names (as the Map assets tab stores them) expanded to files without the editor's asset tree: an unticked
/// name takes its own file and every file only it leads to. Used by the command line example and the tests; the
/// editor passes the tab's own expansion instead.
pub fn expand_unticked(graph: &DependencyGraph, unticked: &BTreeSet<String>) -> HashSet<String> {
    if unticked.is_empty() {
        return HashSet::new();
    }
    let un: HashSet<String> = unticked.iter().map(|u| scan::norm(u)).collect();
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (p, ch) in &graph.links {
        children.entry(p.as_str()).or_default().push(ch.as_str());
    }
    let mut kept: HashSet<&str> = HashSet::new();
    let mut stack: Vec<&str> = children.get("").into_iter().flatten().copied().collect();
    while let Some(v) = stack.pop() {
        if un.contains(&scan::norm(v)) || !kept.insert(v) {
            continue;
        }
        stack.extend(children.get(v).into_iter().flatten().copied());
    }
    let mut out: HashSet<String> =
        graph.nodes.iter().filter(|n| !kept.contains(n.vpath.as_str())).map(|n| n.vpath.clone()).collect();
    out.extend(graph.missing.iter().filter(|m| !kept.contains(m.name.as_str())).map(|m| m.name.clone()));
    out
}
