//! CSEET Sequence Preview: the map as the NPCs of a scene see it and walk through it.

use std::collections::HashSet;
use std::sync::Arc;

use glam::DVec3;
use hp_app::AppState;
use hp_seq::actor::{AnimSource, Blocker, ClipInfo, Gait, Route, SceneWorld};
use hp_seq::ain::{Currency, Mover, NodeGraph, bsp_map_version};
use hp_vmf::Id;

use crate::player::{self, Collider, DocCollider, Doors, PropBodies};

/// Whether the map has a node graph the game would use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphState {
    #[default]
    Missing,
    /// The map was compiled again since: the game makes a new one, and the routes can change.
    Old,
    Current,
}

/// No game content: nothing is known about any model.
struct NoAnims;

impl AnimSource for NoAnims {
    fn clip(&self, _: &str, _: &str) -> Option<ClipInfo> {
        None
    }
    fn gait(&self, _: &str, _: bool) -> Option<Gait> {
        None
    }
    fn idle(&self, _: &str) -> Option<String> {
        None
    }
    fn attachment(&self, _: &str, _: &str, _: f32, _: &str) -> Option<glam::DMat4> {
        None
    }
}

/// What a scene needs to know of the map, collected now and then because it needs the content system.
pub struct Surroundings {
    pub anim: Arc<dyn AnimSource + Send + Sync>,
    pub graph: Option<NodeGraph>,
    pub graph_state: GraphState,
    map: Option<String>,
    props: PropBodies,
    /// Materials an NPC looks through: glass, grates.
    see_through: HashSet<String>,
    materials: (u64, usize, u64),
    wait: f64,
    /// Everything but the props was collected before.
    frozen: bool,
}

impl Default for Surroundings {
    fn default() -> Self {
        Surroundings {
            anim: Arc::new(NoAnims),
            graph: None,
            graph_state: GraphState::Missing,
            map: None,
            props: PropBodies::default(),
            see_through: HashSet::new(),
            materials: (u64::MAX, 0, 0),
            wait: 0.0,
            frozen: false,
        }
    }
}

impl std::fmt::Debug for Surroundings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Surroundings").field("graph", &self.graph_state).finish_non_exhaustive()
    }
}

impl Surroundings {
    /// Uses the animations of the mounted game.
    pub fn connect(&mut self, state: &AppState) {
        if let Some(anim) = state.assets.anim_source() {
            self.anim = anim;
        }
    }

    /// Brings everything up to date around `centers`, four times a second at most.
    pub fn refresh(
        &mut self,
        state: &mut AppState,
        doors: &Doors,
        trains: &crate::trains::Trains,
        hidden: &HashSet<Id>,
        centers: &[DVec3],
        dt: f64,
    ) {
        self.wait -= dt;
        if self.wait > 0.0 {
            return;
        }
        self.wait = 0.25;
        if !self.frozen {
            self.collect(state);
        }
        self.props.update_around(state, centers, doors, trains, hidden);
    }

    /// All but the props.
    pub fn collect(&mut self, state: &mut AppState) {
        self.connect(state);
        self.load_graph(state);
        self.load_materials(state);
    }

    /// The content system has told about every material.
    pub fn complete(&self, state: &AppState) -> bool {
        let scene = state.doc.scene();
        self.materials == (state.doc.scene_revision(), scene.solids().len(), state.assets.generation())
    }

    /// For a copy of the map on another thread, where there is nothing left to ask.
    pub fn freeze(&mut self) {
        self.frozen = true;
    }

    fn load_materials(&mut self, state: &mut AppState) {
        let scene = state.doc.scene();
        let key = (state.doc.scene_revision(), scene.solids().len(), state.assets.generation());
        if self.materials == key {
            return;
        }
        let names: HashSet<String> = scene
            .solids()
            .values()
            .flat_map(|n| n.solid.sides.iter())
            .map(|s| s.material.to_ascii_lowercase().replace('\\', "/"))
            .collect();
        let mut all = true;
        self.see_through = names
            .into_iter()
            .filter(|m| {
                let Some(info) = state.assets.material_info(m) else {
                    all = false;
                    return false;
                };
                info.translucent || info.alpha_test || info.additive
            })
            .collect();
        if all {
            self.materials = key;
        }
    }

    /// `maps/graphs/<map>.ain`, which the game writes when it first loads a compiled map.
    fn load_graph(&mut self, state: &AppState) {
        let name = state.doc.path().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_ascii_lowercase());
        if name == self.map {
            return;
        }
        self.graph = None;
        self.graph_state = GraphState::Missing;
        let Some(fs) = state.assets.fs() else { return };
        self.map = name;
        let Some(name) = &self.map else { return };
        let file = format!("maps/graphs/{name}.ain");
        let Some(data) = fs.read(&file) else { return };
        let graph = match NodeGraph::parse(&data) {
            Ok(g) if !g.is_empty() => g,
            Ok(_) => return,
            Err(e) => {
                log::warn!("{file}: {e}");
                return;
            }
        };
        let time = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let bsp = fs.disk_path(&format!("maps/{name}.bsp"));
        let newer = bsp.as_deref().and_then(time) > fs.disk_path(&file).as_deref().and_then(time);
        let version = bsp.and_then(|p| {
            let mut head = [0; 1036];
            std::io::Read::read_exact(&mut std::fs::File::open(p).ok()?, &mut head).ok()?;
            bsp_map_version(&head)
        });
        let current = version.is_some_and(|v| graph.is_current(v, newer) == Currency::Current);
        self.graph_state = if current { GraphState::Current } else { GraphState::Old };
        self.graph = Some(graph);
    }
}

/// The map at one moment, for the scripts.
pub struct MapWorld<'a> {
    pub state: &'a AppState,
    pub around: &'a Surroundings,
    pub doors: &'a Doors,
    pub hidden: &'a HashSet<Id>,
}

/// Tool textures that stop bodies, not eyes.
fn clear_tool(material: &str) -> bool {
    matches!(
        material,
        "tools/toolsclip" | "tools/toolsplayerclip" | "tools/toolsnpcclip" | "tools/toolsgrenadeclip" | "tools/toolsinvisible"
    )
}

impl MapWorld<'_> {
    fn collider(&self) -> DocCollider<'_> {
        DocCollider {
            state: self.state,
            props: Some(&self.around.props),
            except: None,
            doors: Some(self.doors),
            hidden: Some(self.hidden),
            trains: None,
        }
    }

    /// Whether a person can walk straight from one point to another. Doors do not count: NPCs open them.
    pub fn walks(&self, from: DVec3, to: DVec3) -> bool {
        let way = to - from;
        let length = way.length();
        if length < 1.0 {
            return true;
        }
        let dir = way / length;
        let side = DVec3::new(-dir.y, dir.x, 0.0).normalize_or_zero() * 13.0;
        let c = self.collider();
        for up in [player::STEP + 4.0, player::HEIGHT - 8.0] {
            for across in [DVec3::ZERO, side, -side] {
                if c.trace(from + across + DVec3::Z * up, dir, length).is_some_and(|t| !self.a_door(from + dir * t)) {
                    return false;
                }
            }
        }
        let steps = (length / 48.0).ceil().clamp(1.0, 200.0) as usize;
        (1..steps).all(|i| self.ground(from.lerp(to, i as f64 / steps as f64) + DVec3::Z * 24.0, 72.0).is_some())
    }

    /// The first floor under a point. When the point is inside something solid, that is no floor.
    pub fn floor(&self, at: DVec3, down: f64) -> Option<f64> {
        self.ground(at, down)
    }

    /// What is in the way of an NPC that stands here: a name for the text.
    pub fn crowded(&self, feet: DVec3, hull: hp_seq::ain::Hull) -> Option<String> {
        let (lo, hi) = hull.bounds();
        let half = hi.x.min(hi.y).max(-lo.x) - 1.0;
        let c = self.collider();
        let low = player::STEP + 2.0;
        for up in [low, low.midpoint(hi.z), hi.z - 2.0] {
            let from = feet + DVec3::Z * up;
            for i in 0..8 {
                let (s, co) = (f64::from(i) * std::f64::consts::FRAC_PI_4).sin_cos();
                let dir = DVec3::new(co, s, 0.0);
                if c.trace(from, dir, half).is_some_and(|t| !self.a_door(from + dir * t)) {
                    let seen = self.blocks_sight(from, from + dir * half).and_then(|b| b.object);
                    return Some(super::scene::report::thing_or(self.state, seen));
                }
            }
        }
        None
    }

    fn a_door(&self, at: DVec3) -> bool {
        let near = |o: DVec3| o.truncate().distance(at.truncate()) < 72.0 && (o.z - at.z).abs() < 128.0;
        self.state.doc.scene().entities().values().any(|n| {
            n.entity.classname.eq_ignore_ascii_case("prop_door_rotating") && n.entity.origin().is_some_and(near)
        })
    }

    /// The way of an NPC of this class: over the node graph when there is one.
    pub fn route(&self, class: &str, from: DVec3, to: DVec3) -> Route {
        let up = DVec3::Z;
        let walk = |a: DVec3, b: DVec3| self.walks(a + up, b + up);
        let graph = self.around.graph.as_ref().zip(Mover::of_class(class));
        if let Some((g, mover)) = graph {
            if let Some(points) = g.route_for(from, to, &mover, &walk) {
                return Route { points, from_graph: true };
            }
            // No node sees the goal: over the graph as near as it goes, and straight on from there.
            let near = g.closest_node(to).map(|n| g.nodes[n].position(mover.hull));
            if let Some(mut points) = near.and_then(|near| g.route_for(from, near, &mover, &walk)) {
                let clear = points.last().is_some_and(|last| walk(*last, to));
                points.push(to);
                return Route { points, from_graph: clear };
            }
        }
        Route { points: vec![from, to], from_graph: false }
    }
}

impl SceneWorld for MapWorld<'_> {
    fn blocks_sight(&self, from: DVec3, to: DVec3) -> Option<Blocker> {
        let way = to - from;
        let length = way.length();
        if length < 1e-6 {
            return None;
        }
        let dir = way / length;
        let ray = hp_geom::Ray::new(from, dir);
        let doc = &self.state.doc;
        let scene = doc.scene();
        let clear = |m: &str| {
            let m = m.to_ascii_lowercase().replace('\\', "/");
            player::non_solid_material(&m) || clear_tool(&m) || self.around.see_through.contains(&m)
        };
        let solid = |o: hp_editor::ObjRef| match o {
            hp_editor::ObjRef::Solid(id) => scene.solid(id).is_some_and(|n| {
                let owner = match n.owner {
                    hp_editor::Owner::World => true,
                    hp_editor::Owner::Entity(e) => {
                        !self.hidden.contains(&e)
                            && !self.doors.moved(e)
                            && scene.entity(e).is_none_or(|en| {
                                !player::non_solid_class(&en.entity.classname)
                                    && en.entity.get("Solidity").is_none_or(|v| v.trim() != "1")
                            })
                    }
                };
                owner && !player::no_surface_left(n) && !n.solid.sides.iter().any(|s| clear(&s.material))
            }),
            hp_editor::ObjRef::Entity(_) => false,
        };
        let opts = hp_editor::PickOptions {
            include_entities: false,
            max_distance: length,
            filter: Some(&solid),
            ..hp_editor::PickOptions::default()
        };
        let mut best = doc
            .pick_ray(&ray, &opts, &|e| self.state.entity_bounds(e))
            .filter(|h| h.t.is_finite() && h.t <= length)
            .map(|h| match h.obj {
                hp_editor::ObjRef::Solid(id) => (h.t, Some(id)),
                hp_editor::ObjRef::Entity(id) => (h.t, Some(id)),
            });
        if let Some(t) = self.doors.trace(&ray, best.map_or(length, |b| b.0)) {
            best = Some((t, None));
        }
        if let Some((t, id, _)) = self.around.props.trace(&ray, best.map_or(length, |b| b.0), None) {
            best = Some((t, Some(id)));
        }
        best.map(|(t, object)| Blocker { point: from + dir * t, object })
    }

    fn ground(&self, at: DVec3, down: f64) -> Option<f64> {
        self.collider().trace(at, -DVec3::Z, down).map(|t| at.z - t)
    }
}