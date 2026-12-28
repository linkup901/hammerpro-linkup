//! The node graph files of the game (`maps/graphs/<map>.ain`) and routes over them.
//!
//! The format is the one `CAI_NetworkManager::SaveNetworkGraph` writes (SDK 2013 singleplayer,
//! `ai_networkmanager.cpp:209`), a packed little-endian stream:
//!
//! - `i32` format version (37), `i32` map version, `i32` node count;
//! - per node: `f32` x, y, z, yaw; `f32` height offset for each of the 10 hulls; `u8` type; `u16` info bits;
//!   `i16` zone (61 bytes);
//! - `i32` link count; per link: `i16` source, `i16` destination, `u8` accepted moves for each hull (14 bytes);
//! - per node: `i32` id of the node in Hammer.
//!
//! A map without nodes gives a file of 16 bytes: a graph with no nodes, which is not an error.
//!
//! Routes follow `CAI_Pathfinder::BuildRoute`: a straight walk when that is clear, else the nearest node that can be
//! reached at both ends and the cheapest way between those two. What the file does not hold (hint groups, stale links,
//! a hull test at the nodes) is not simulated.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::DVec3;

/// `AINET_VERSION_NUMBER`, `ai_networkmanager.cpp:33`.
pub const AINET_VERSION: i32 = 37;
/// `MAX_NODES`, `ai_network.h:36`.
pub const MAX_NODES: usize = 1500;
/// `AI_MAX_NODE_LINKS`, `ai_network.h:35`: the game drops links past this on either node.
const MAX_NODE_LINKS: usize = 30;
/// `NUM_HULLS`, `ai_hull.h`.
pub const NUM_HULLS: usize = 10;
/// How far from a point the game looks for a node, on each axis (`MAX_NODE_LINK_DIST`, `ai_node.h`).
const NODE_SEARCH_GROUND: f64 = 720.0;
/// The same for NPCs that fly (`MAX_AIR_NODE_LINK_DIST`).
const NODE_SEARCH_AIR: f64 = 1440.0;
/// How many near nodes the game tries (`MAX_NEAR_NODES`, `ai_network.cpp`).
const NEAR_NODES: usize = 10;
/// How far ahead the game looks for a shorter way (`fullScanParams`, `ai_navigator.cpp:2889`).
const SIMPLIFY_DISTANCE: f64 = 384.0;
/// `NODE_CLIMB_OFFSET`, `ai_node.h`.
const CLIMB_OFFSET: f64 = 8.0;

const NODE_BYTES: usize = 61;
const LINK_BYTES: usize = 14;

/// `AI_NODE_ZONE_SOLO`: a node linked to nothing.
const ZONE_SOLO: i16 = 1;
/// `AI_NODE_ZONE_UNIVERSAL`: counts as connected to everything.
const ZONE_UNIVERSAL: i16 = 3;

/// Why a node graph file could not be read.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AinError {
    #[error("the node graph file ends too early ({0})")]
    Truncated(&'static str),
    #[error("the node graph is in the old text format")]
    OldText,
    #[error("the node graph has format version {0}, the game reads version 37")]
    Version(i32),
    #[error("the node graph says it has {0} nodes, the game allows 0 to 1500")]
    NodeCount(i32),
    #[error("the node graph says it has {0} links, more than the file can hold")]
    LinkCount(i32),
    #[error("node {0} of the node graph has no valid position")]
    BadNode(usize),
}

/// The size classes of NPCs, in the order of the file (`Hull_t`, `ai_hull.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hull {
    Human,
    SmallCentered,
    WideHuman,
    Tiny,
    WideShort,
    Medium,
    TinyCentered,
    Large,
    LargeCentered,
    MediumTall,
}

impl Hull {
    pub const ALL: [Hull; NUM_HULLS] = [
        Hull::Human,
        Hull::SmallCentered,
        Hull::WideHuman,
        Hull::Tiny,
        Hull::WideShort,
        Hull::Medium,
        Hull::TinyCentered,
        Hull::Large,
        Hull::LargeCentered,
        Hull::MediumTall,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// The name the game uses (`ai_hull.cpp`).
    pub fn name(self) -> &'static str {
        match self {
            Hull::Human => "HUMAN_HULL",
            Hull::SmallCentered => "SMALL_CENTERED_HULL",
            Hull::WideHuman => "WIDE_HUMAN_HULL",
            Hull::Tiny => "TINY_HULL",
            Hull::WideShort => "WIDE_SHORT_HULL",
            Hull::Medium => "MEDIUM_HULL",
            Hull::TinyCentered => "TINY_CENTERED_HULL",
            Hull::Large => "LARGE_HULL",
            Hull::LargeCentered => "LARGE_CENTERED_HULL",
            Hull::MediumTall => "MEDIUM_TALL_HULL",
        }
    }

    pub fn from_name(name: &str) -> Option<Hull> {
        Hull::ALL.into_iter().find(|h| h.name().eq_ignore_ascii_case(name))
    }

    /// Lowest and highest corner around the origin of the NPC (`ai_hull.cpp`, the HL2 half of the table).
    pub fn bounds(self) -> (DVec3, DVec3) {
        let (half, low, high) = match self {
            Hull::Human => (13.0, 0.0, 72.0),
            Hull::SmallCentered => (20.0, -20.0, 20.0),
            Hull::WideHuman => (15.0, 0.0, 72.0),
            Hull::Tiny => (12.0, 0.0, 24.0),
            Hull::WideShort => (35.0, 0.0, 32.0),
            Hull::Medium => (16.0, 0.0, 64.0),
            Hull::TinyCentered => (8.0, -4.0, 4.0),
            Hull::Large => (40.0, 0.0, 100.0),
            Hull::LargeCentered => (38.0, -38.0, 38.0),
            Hull::MediumTall => (18.0, 0.0, 100.0),
        };
        (DVec3::new(-half, -half, low), DVec3::new(half, half, high))
    }
}

/// A set of ways to move (`bits_CAP_MOVE_*`, `ai_basenpc.h` / `basecombatcharacter.h`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moves(pub u8);

impl Moves {
    pub const NONE: Moves = Moves(0);
    pub const GROUND: Moves = Moves(0x01);
    pub const JUMP: Moves = Moves(0x02);
    pub const FLY: Moves = Moves(0x04);
    pub const CLIMB: Moves = Moves(0x08);

    /// True when the two sets share at least one move.
    pub fn intersects(self, other: Moves) -> bool {
        self.0 & other.0 != 0
    }
}

impl std::ops::BitOr for Moves {
    type Output = Moves;
    fn bitor(self, other: Moves) -> Moves {
        Moves(self.0 | other.0)
    }
}

impl std::ops::BitAnd for Moves {
    type Output = Moves;
    fn bitand(self, other: Moves) -> Moves {
        Moves(self.0 & other.0)
    }
}

/// How far an NPC may jump along a link (`IsJumpLegal`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JumpLimits {
    pub rise: f64,
    pub drop: f64,
    pub distance: f64,
}

impl Default for JumpLimits {
    /// `ai_basenpc_movement.cpp:319`.
    fn default() -> Self {
        JumpLimits { rise: 80.0, drop: 192.0, distance: 250.0 }
    }
}

impl JumpLimits {
    fn allows(&self, from: DVec3, to: DVec3) -> bool {
        to.z - from.z <= self.rise + 0.1 && from.z - to.z <= self.drop + 0.1 && from.distance(to) <= self.distance + 0.1
    }
}

/// What the pathfinder needs to know about an NPC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mover {
    pub hull: Hull,
    pub moves: Moves,
    pub jump: JumpLimits,
}

impl Mover {
    pub fn new(hull: Hull, moves: Moves) -> Mover {
        Mover { hull, moves, jump: JumpLimits::default() }
    }

    /// The hull and moves of a stock NPC class, from the `Spawn` of each class; None for a class not in the table.
    pub fn of_class(class: &str) -> Option<Mover> {
        let class = class.to_ascii_lowercase();
        let ground = |hull| Some(Mover::new(hull, Moves::GROUND));
        match class.as_str() {
            // npc_combine.cpp:306 and :322 (jumping is commented out there), npc_metropolice.cpp:626 and :656.
            "npc_combine_s" | "npc_combine" | "npc_metropolice" => ground(Hull::Human),
            // npc_playercompanion.cpp:204 and :224.
            "npc_citizen" | "npc_alyx" | "npc_barney" | "npc_fisherman" => ground(Hull::Human),
            // npc_vortigaunt_episodic.cpp:1102.
            "npc_vortigaunt" => ground(Hull::WideHuman),
            "npc_monk" | "npc_eli" | "npc_kleiner" | "npc_mossman" | "npc_breen" | "npc_gman" | "npc_magnusson"
            | "npc_stalker" => ground(Hull::Human),
            // npc_dog.cpp:460.
            "npc_dog" => ground(Hull::WideHuman),
            // npc_zombie.cpp:491, npc_PoisonZombie.cpp:509, npc_zombine.cpp:258.
            "npc_zombie" | "npc_poisonzombie" | "npc_zombine" => ground(Hull::Human),
            // npc_zombie.cpp:486, npc_fastzombie.cpp:758.
            "npc_zombie_torso" | "npc_fastzombie_torso" => ground(Hull::Tiny),
            // npc_fastzombie.cpp:763, :677 and :1570.
            "npc_fastzombie" => Some(Mover {
                hull: Hull::Human,
                moves: Moves::GROUND | Moves::JUMP | Moves::CLIMB,
                jump: JumpLimits { rise: 220.0, drop: 384.0, distance: 512.0 },
            }),
            // npc_headcrab.cpp:243 and :274.
            "npc_headcrab" | "npc_headcrab_fast" | "npc_headcrab_black" | "npc_headcrab_poison" => ground(Hull::Tiny),
            // npc_antlion.cpp:291, :319 and :1934.
            "npc_antlion" => Some(Mover {
                hull: Hull::Medium,
                moves: Moves::GROUND | Moves::JUMP,
                jump: JumpLimits { rise: 512.0, drop: 512.0, distance: 1024.0 },
            }),
            // npc_antlionguard.cpp:788.
            "npc_antlionguard" => ground(Hull::Large),
            // npc_hunter.cpp:1745; jumping is off by default (hunter_allow_nav_jump, :153).
            "npc_hunter" => ground(Hull::MediumTall),
            // npc_manhack.cpp:2373 and :2414, npc_basescanner.cpp:94 and :140.
            "npc_manhack" | "npc_cscanner" | "npc_clawscanner" => Some(Mover::new(Hull::TinyCentered, Moves::FLY)),
            // npc_strider.cpp:496 and :527.
            "npc_strider" => Some(Mover::new(Hull::LargeCentered, Moves::FLY)),
            _ => None,
        }
    }
}

/// The hull of a stock NPC class.
pub fn hull_of_class(class: &str) -> Option<Hull> {
    Mover::of_class(class).map(|m| m.hull)
}

/// `NodeType_e`, `ai_node.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Ground,
    Air,
    Climb,
    Water,
    /// Deleted nodes and values the game does not know.
    Other(u8),
}

impl NodeKind {
    fn from_byte(b: u8) -> NodeKind {
        match b {
            2 => NodeKind::Ground,
            3 => NodeKind::Air,
            4 => NodeKind::Climb,
            5 => NodeKind::Water,
            other => NodeKind::Other(other),
        }
    }
}

/// One node.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub origin: DVec3,
    /// Degrees.
    pub yaw: f64,
    /// Added to the height for each hull, see [`Node::position`].
    pub hull_offsets: [f32; NUM_HULLS],
    pub kind: NodeKind,
    /// `NodeInfoBits_e`.
    pub info: u16,
    /// Nodes in different zones are not connected.
    pub zone: i16,
    /// The `nodeid` of the node entity in the map.
    pub editor_id: Option<i32>,
    /// Links that start or end here, as indices into [`NodeGraph::links`].
    pub links: Vec<usize>,
}

impl Node {
    /// Where an NPC with this hull stands on the node (`CAI_Node::GetPosition`, `ai_node.cpp:201`).
    pub fn position(&self, hull: Hull) -> DVec3 {
        let lift = DVec3::Z * f64::from(self.hull_offsets[hull.index()]);
        match self.kind {
            NodeKind::Ground => self.origin + lift,
            NodeKind::Climb => {
                let (lo, hi) = hull.bounds();
                let shift = 0.5 * (hi.x - lo.x) + CLIMB_OFFSET;
                let yaw = self.yaw.to_radians();
                let forward = DVec3::new(yaw.cos(), yaw.sin(), 0.0);
                // The game calls this one "leftDir".
                let side = forward.cross(DVec3::Z);
                let at = if self.info & (1 << 2) != 0 {
                    shift * forward
                } else if self.info & (1 << 3) != 0 {
                    -2.0 * shift * side - shift * forward
                } else if self.info & (1 << 4) != 0 {
                    2.0 * shift * side - shift * forward
                } else {
                    -shift * forward
                };
                self.origin + at + lift
            }
            _ => self.origin,
        }
    }

    /// `CNodeFilter::NodeIsValid`, `ai_network.cpp`.
    fn suits(&self, moves: Moves) -> bool {
        match self.kind {
            NodeKind::Ground => moves.intersects(Moves::GROUND),
            NodeKind::Air => moves.intersects(Moves::FLY),
            NodeKind::Climb | NodeKind::Water => true,
            NodeKind::Other(_) => false,
        }
    }
}

/// A connection. It works both ways.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub src: usize,
    pub dest: usize,
    /// For each hull, the moves that get it across.
    pub moves: [Moves; NUM_HULLS],
    /// Switched off by an `info_node_link`. Not in the file: see [`NodeGraph::set_link`].
    pub off: bool,
}

impl Link {
    pub fn other_end(&self, node: usize) -> usize {
        if node == self.src { self.dest } else { self.src }
    }
}

/// Whether the game would use a graph file with a map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Currency {
    Current,
    /// Made for another version of the map (`LoadNetworkGraph`, `ai_networkmanager.cpp:475`).
    OtherMapVersion {
        graph: i32,
        map: i32,
    },
    /// The BSP file was written after the graph file (`IsAIFileCurrent`, `ai_networkmanager.cpp:964`).
    MapIsNewer,
}

/// A node graph file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeGraph {
    pub version: i32,
    /// Version of the map the graph was built for.
    pub map_version: i32,
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
    /// Links the game would refuse too: unknown nodes, a node linked to itself, more than 30 links on a node.
    pub skipped_links: usize,
}

struct Reader<'a> {
    data: &'a [u8],
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self, what: &'static str) -> Result<[u8; N], AinError> {
        let (head, rest) = self.data.split_first_chunk::<N>().ok_or(AinError::Truncated(what))?;
        self.data = rest;
        Ok(*head)
    }
    fn i32(&mut self, what: &'static str) -> Result<i32, AinError> {
        self.take(what).map(i32::from_le_bytes)
    }
    fn f32(&mut self, what: &'static str) -> Result<f32, AinError> {
        self.take(what).map(f32::from_le_bytes)
    }
    fn i16(&mut self, what: &'static str) -> Result<i16, AinError> {
        self.take(what).map(i16::from_le_bytes)
    }
}

/// The version number inside a BSP file (`mapRevision`), to compare with [`NodeGraph::map_version`]. The first 1036
/// bytes of the file are enough.
pub fn bsp_map_version(bsp: &[u8]) -> Option<i32> {
    if bsp.get(..4)? != b"VBSP" {
        return None;
    }
    let bytes = bsp.get(1032..1036)?;
    Some(i32::from_le_bytes(bytes.try_into().ok()?))
}

impl NodeGraph {
    pub fn parse(data: &[u8]) -> Result<NodeGraph, AinError> {
        if data.starts_with(b"Ver") {
            return Err(AinError::OldText);
        }
        let mut r = Reader { data };
        let version = r.i32("header")?;
        if version != AINET_VERSION {
            return Err(AinError::Version(version));
        }
        let map_version = r.i32("header")?;
        let count = r.i32("header")?;
        let node_count = usize::try_from(count).ok().filter(|&n| n <= MAX_NODES).ok_or(AinError::NodeCount(count))?;
        if r.data.len() < node_count * NODE_BYTES {
            return Err(AinError::Truncated("nodes"));
        }
        let mut nodes = Vec::with_capacity(node_count);
        for i in 0..node_count {
            let mut head = [0.0f32; 4];
            for v in &mut head {
                *v = r.f32("nodes")?;
            }
            let mut hull_offsets = [0.0f32; NUM_HULLS];
            for v in &mut hull_offsets {
                *v = r.f32("nodes")?;
            }
            if head.iter().chain(&hull_offsets).any(|v| !v.is_finite()) {
                return Err(AinError::BadNode(i));
            }
            let [kind] = r.take::<1>("nodes")?;
            let info = u16::from_le_bytes(r.take("nodes")?);
            let zone = r.i16("nodes")?;
            nodes.push(Node {
                origin: DVec3::new(head[0].into(), head[1].into(), head[2].into()),
                yaw: head[3].into(),
                hull_offsets,
                kind: NodeKind::from_byte(kind),
                info,
                zone,
                editor_id: None,
                links: Vec::new(),
            });
        }

        let count = r.i32("links")?;
        let link_count = usize::try_from(count)
            .ok()
            .filter(|&n| n <= r.data.len() / LINK_BYTES)
            .ok_or(AinError::LinkCount(count))?;
        let mut graph = NodeGraph { version, map_version, nodes, links: Vec::new(), skipped_links: 0 };
        for _ in 0..link_count {
            let (src, dest) = (r.i16("links")?, r.i16("links")?);
            let moves = r.take::<NUM_HULLS>("links")?.map(Moves);
            if !graph.add_link(src, dest, moves) {
                graph.skipped_links += 1;
            }
        }
        // The ids only serve the editor: a file cut off here still gives good routes.
        for node in &mut graph.nodes {
            let Ok(id) = r.i32("ids") else { break };
            node.editor_id = (id != -1).then_some(id);
        }
        Ok(graph)
    }

    /// `CAI_Network::CreateLink`, `ai_network.cpp:556`.
    fn add_link(&mut self, src: i16, dest: i16, moves: [Moves; NUM_HULLS]) -> bool {
        let (Ok(src), Ok(dest)) = (usize::try_from(src), usize::try_from(dest)) else { return false };
        let has_room = |n: usize| self.nodes.get(n).is_some_and(|n| n.links.len() < MAX_NODE_LINKS);
        if src == dest || !has_room(src) || !has_room(dest) {
            return false;
        }
        let index = self.links.len();
        self.links.push(Link { src, dest, moves, off: false });
        self.nodes[src].links.push(index);
        self.nodes[dest].links.push(index);
        true
    }

    /// True for a map without nodes: NPCs there only walk straight.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Whether the game would use this graph with a map of this version (see [`bsp_map_version`]). `map_is_newer`: the
    /// BSP file has a later time than the graph file. When it is not current the game builds a new graph as the map
    /// loads.
    pub fn is_current(&self, map_version: i32, map_is_newer: bool) -> Currency {
        if self.map_version != map_version {
            Currency::OtherMapVersion { graph: self.map_version, map: map_version }
        } else if map_is_newer {
            Currency::MapIsNewer
        } else {
            Currency::Current
        }
    }

    /// The node with this `nodeid` in the map.
    pub fn node_by_editor_id(&self, id: i32) -> Option<usize> {
        self.nodes.iter().position(|n| n.editor_id == Some(id))
    }

    /// Switches the link between two nodes (by their `nodeid`) on or off, as an `info_node_link` does. False when
    /// there is no such link.
    pub fn set_link(&mut self, a: i32, b: i32, on: bool) -> bool {
        let (Some(a), Some(b)) = (self.node_by_editor_id(a), self.node_by_editor_id(b)) else { return false };
        let mut found = false;
        for link in &mut self.links {
            if (link.src, link.dest) == (a, b) || (link.src, link.dest) == (b, a) {
                link.off = !on;
                found = true;
            }
        }
        found
    }

    /// The closest node to a point, reachable or not.
    pub fn closest_node(&self, at: DVec3) -> Option<usize> {
        let d = |i: usize| self.nodes[i].origin.distance_squared(at);
        (0..self.nodes.len()).min_by(|&a, &b| d(a).total_cmp(&d(b)))
    }

    /// The nearest node this NPC can use and that `reachable` accepts (`CAI_Network::NearestNodeToPoint`,
    /// `ai_network.cpp`): the ten closest within 720 units on each axis are tried, or 1440 for a flier.
    ///
    /// The game checks that the hull fits at the node; here a node counts when some link lets the hull through.
    pub fn nearest_node(&self, at: DVec3, mover: &Mover, reachable: &dyn Fn(DVec3) -> bool) -> Option<usize> {
        let reach = if mover.moves.intersects(Moves::FLY) { NODE_SEARCH_AIR } else { NODE_SEARCH_GROUND };
        let mut near: Vec<(f64, usize)> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| (n.origin - at).abs().max_element() <= reach && n.suits(mover.moves))
            .map(|(i, n)| (n.position(mover.hull).distance_squared(at), i))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(NEAR_NODES);
        near.into_iter().map(|(_, i)| i).find(|&i| {
            self.nodes[i].links.iter().any(|&l| self.link_moves(l, mover) != Moves::NONE)
                && reachable(self.nodes[i].position(mover.hull))
        })
    }

    fn link_moves(&self, link: usize, mover: &Mover) -> Moves {
        let link = &self.links[link];
        if link.off { Moves::NONE } else { link.moves[mover.hull.index()] & mover.moves }
    }

    /// What it costs to cross a link from one end, or None when this NPC cannot (`IsLinkUsable`,
    /// `ai_pathfinder.cpp:595`, and `MovementCost`, `ai_navigator.cpp:3213`).
    fn link_cost(&self, link: usize, from: DVec3, to: DVec3, mover: &Mover) -> Option<f64> {
        let length = from.distance(to);
        match self.link_moves(link, mover) {
            Moves::NONE => None,
            Moves::JUMP => mover.jump.allows(from, to).then_some(length * 2.0),
            Moves::CLIMB => Some(length * 2.0),
            _ => Some(length),
        }
    }

    /// `CAI_Network::IsConnected`, `ai_network.cpp:603`.
    fn same_zone(&self, a: usize, b: usize) -> bool {
        let (za, zb) = (self.nodes[a].zone, self.nodes[b].zone);
        a == b || (za != ZONE_SOLO && zb != ZONE_SOLO && (za == zb || za == ZONE_UNIVERSAL || zb == ZONE_UNIVERSAL))
    }

    /// The cheapest way between two nodes, both included (`CAI_Pathfinder::FindBestPath`, `ai_pathfinder.cpp:279`).
    pub fn node_path(&self, start: usize, goal: usize, mover: &Mover) -> Option<Vec<usize>> {
        if start >= self.nodes.len() || goal >= self.nodes.len() || !self.same_zone(start, goal) {
            return None;
        }
        let at: Vec<DVec3> = self.nodes.iter().map(|n| n.position(mover.hull)).collect();
        let mut cost = vec![f64::INFINITY; at.len()];
        let mut parent = vec![start; at.len()];
        let mut open = BinaryHeap::new();
        cost[start] = 0.0;
        open.push(Open { total: at[start].distance(at[goal]), cost: 0.0, node: start });
        while let Some(Open { cost: so_far, node, .. }) = open.pop() {
            if node == goal {
                let mut path = vec![goal];
                let mut here = goal;
                while here != start {
                    here = parent[here];
                    path.push(here);
                }
                path.reverse();
                return Some(path);
            }
            if so_far > cost[node] {
                continue;
            }
            for &l in &self.nodes[node].links {
                let next = self.links[l].other_end(node);
                let Some(step) = self.link_cost(l, at[node], at[next], mover) else { continue };
                let total = so_far + step;
                if total < cost[next] {
                    cost[next] = total;
                    parent[next] = node;
                    open.push(Open { total: total + at[next].distance(at[goal]), cost: total, node: next });
                }
            }
        }
        None
    }

    /// The way an NPC takes, from the start to the goal with both included, or None when it finds none.
    ///
    /// `walk` says whether the NPC can go straight from one point to another. Give [`Moves::GROUND`] for a normal NPC
    /// and add [`Moves::JUMP`] or [`Moves::CLIMB`] for one that can.
    pub fn route(
        &self,
        from: DVec3,
        to: DVec3,
        hull: Hull,
        moves: Moves,
        walk: &dyn Fn(DVec3, DVec3) -> bool,
    ) -> Option<Vec<DVec3>> {
        self.route_for(from, to, &Mover::new(hull, moves), walk)
    }

    /// [`NodeGraph::route`] for an NPC with its own jump limits, see [`Mover::of_class`].
    pub fn route_for(
        &self,
        from: DVec3,
        to: DVec3,
        mover: &Mover,
        walk: &dyn Fn(DVec3, DVec3) -> bool,
    ) -> Option<Vec<DVec3>> {
        if !from.is_finite() || !to.is_finite() {
            return None;
        }
        // The game tries without nodes first (BuildRoute, ai_pathfinder.cpp:1422).
        if walk(from, to) {
            return Some(vec![from, to]);
        }
        let start = self.nearest_node(from, mover, &|p| walk(from, p))?;
        let goal = self.nearest_node(to, mover, &|p| walk(p, to))?;
        let path = self.node_path(start, goal, mover)?;

        let mut points = Vec::with_capacity(path.len() + 2);
        points.push(from);
        points.extend(path.iter().map(|&n| self.nodes[n].position(mover.hull)));
        points.push(to);
        // A jump or a climb has to be done from its own node, only the rest may be cut short.
        let mut plain = vec![true; points.len()];
        for (i, pair) in path.windows(2).enumerate() {
            plain[i + 1] = self.nodes[pair[0]].links.iter().any(|&l| {
                self.links[l].other_end(pair[0]) == pair[1]
                    && self.link_moves(l, mover).intersects(Moves::GROUND | Moves::FLY)
            });
        }
        Some(shorten(&points, &plain, walk))
    }
}

/// Leaves out points while a straight walk past them is clear, looking at most 384 units ahead. `plain[i]`: the way
/// from point i to the next is a normal walk.
///
/// The game does this twice a second as the NPC walks (`CAI_Navigator::SimplifyPath`, `ai_navigator.cpp:3031`) and also
/// aims between nodes, so in the game corners are cut a little more smoothly.
fn shorten(points: &[DVec3], plain: &[bool], walk: &dyn Fn(DVec3, DVec3) -> bool) -> Vec<DVec3> {
    let mut out = Vec::with_capacity(points.len());
    let mut here = 0;
    while let Some(&at) = points.get(here) {
        out.push(at);
        let run = plain.iter().skip(here).take_while(|&&p| p).count();
        let last = (here + run).min(points.len() - 1);
        here = (here + 2..=last)
            .rev()
            .find(|&i| at.distance(points[i]) <= SIMPLIFY_DISTANCE && walk(at, points[i]))
            .unwrap_or(here + 1);
    }
    out
}

/// An entry of the open list: the smallest total comes out first, then the smallest node number as in the game.
struct Open {
    total: f64,
    cost: f64,
    node: usize,
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        other.total.total_cmp(&self.total).then(other.node.cmp(&self.node))
    }
}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Open {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with ground nodes at these places and human links with these moves.
    fn file(nodes: &[(f32, f32, f32)], links: &[(i16, i16, u8)]) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [AINET_VERSION, 7, nodes.len() as i32] {
            b.extend(v.to_le_bytes());
        }
        for &(x, y, z) in nodes {
            for v in [x, y, z, 90.0] {
                b.extend(v.to_le_bytes());
            }
            for h in 0..NUM_HULLS {
                b.extend((h as f32).to_le_bytes());
            }
            b.push(2);
            b.extend(0u16.to_le_bytes());
            b.extend(4i16.to_le_bytes());
        }
        b.extend((links.len() as i32).to_le_bytes());
        for &(s, d, m) in links {
            b.extend(s.to_le_bytes());
            b.extend(d.to_le_bytes());
            let mut moves = [0; NUM_HULLS];
            moves[0] = m;
            b.extend(moves);
        }
        for i in 0..nodes.len() {
            b.extend((100 + i as i32).to_le_bytes());
        }
        b
    }

    /// Only walks of up to 110 units are clear.
    fn short(a: DVec3, b: DVec3) -> bool {
        a.distance(b) <= 110.0
    }

    #[test]
    fn reads_every_field() {
        let g = NodeGraph::parse(&file(&[(1.0, 2.0, 3.0), (100.0, 0.0, 0.0)], &[(0, 1, 1)])).unwrap();
        assert_eq!((g.version, g.map_version, g.nodes.len(), g.links.len()), (37, 7, 2, 1));
        let n = &g.nodes[0];
        assert_eq!((n.origin, n.yaw, n.kind, n.zone), (DVec3::new(1.0, 2.0, 3.0), 90.0, NodeKind::Ground, 4));
        assert_eq!(n.position(Hull::Medium), DVec3::new(1.0, 2.0, 8.0));
        assert_eq!(g.node_by_editor_id(101), Some(1));
        assert_eq!(g.links[0].moves[0], Moves::GROUND);
        assert_eq!(g.links[0].moves[1], Moves::NONE);
        assert_eq!(g.closest_node(DVec3::new(90.0, 0.0, 0.0)), Some(1));
    }

    #[test]
    fn a_map_without_nodes_is_empty() {
        let data = file(&[], &[]);
        assert_eq!(data.len(), 16);
        let g = NodeGraph::parse(&data).unwrap();
        assert!(g.is_empty());
        let (a, b) = (DVec3::ZERO, DVec3::X * 500.0);
        assert_eq!(g.route(a, b, Hull::Human, Moves::GROUND, &short), None);
        assert_eq!(g.route(a, b, Hull::Human, Moves::GROUND, &|_, _| true), Some(vec![a, b]));
    }

    #[test]
    fn damaged_files_never_panic() {
        let good = file(&[(0.0, 0.0, 0.0), (100.0, 0.0, 0.0)], &[(0, 1, 1)]);
        for n in 0..good.len() {
            let _ = NodeGraph::parse(&good[..n]);
            for v in [0, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[n] = v;
                if let Ok(g) = NodeGraph::parse(&bad) {
                    let _ = g.route(DVec3::ZERO, DVec3::X * 200.0, Hull::Human, Moves::GROUND, &short);
                }
            }
        }
        assert_eq!(NodeGraph::parse(&[]), Err(AinError::Truncated("header")));
        assert_eq!(NodeGraph::parse(b"Version 37"), Err(AinError::OldText));
        let with = |at: usize, v: i32| {
            let mut b = good.clone();
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
            NodeGraph::parse(&b)
        };
        assert_eq!(with(0, 36), Err(AinError::Version(36)));
        assert_eq!(with(8, -1), Err(AinError::NodeCount(-1)));
        assert_eq!(with(8, 1501), Err(AinError::NodeCount(1501)));
        assert_eq!(with(8, 1500), Err(AinError::Truncated("nodes")));
        assert_eq!(with(12, i32::MAX), Err(AinError::BadNode(0)));
        assert_eq!(with(12 + 2 * NODE_BYTES, i32::MAX), Err(AinError::LinkCount(i32::MAX)));
    }

    #[test]
    fn bad_links_are_skipped() {
        let g = NodeGraph::parse(&file(&[(0.0, 0.0, 0.0)], &[(0, 0, 1), (0, 9, 1), (-1, 0, 1)])).unwrap();
        assert_eq!((g.links.len(), g.skipped_links), (0, 3));
    }

    #[test]
    fn follows_links_and_respects_moves() {
        // 0 - 1 - 2 in a line where 0 - 1 is a jump, and a walk around through 3.
        let nodes = [(0.0, 0.0, 0.0), (100.0, 0.0, 0.0), (200.0, 0.0, 0.0), (100.0, 90.0, 0.0)];
        let mut g = NodeGraph::parse(&file(&nodes, &[(0, 1, 2), (1, 2, 1), (0, 3, 1), (3, 2, 1)])).unwrap();
        let walker = Mover::new(Hull::Human, Moves::GROUND);
        let jumper = Mover::new(Hull::Human, Moves::GROUND | Moves::JUMP);
        assert_eq!(g.node_path(0, 2, &walker), Some(vec![0, 3, 2]));
        // The jump counts double, so even a jumper walks around (269 against 300).
        assert_eq!(g.node_path(0, 2, &jumper), Some(vec![0, 3, 2]));
        assert!(g.set_link(103, 102, false));
        assert_eq!(g.node_path(0, 2, &walker), None);
        assert_eq!(g.node_path(0, 2, &jumper), Some(vec![0, 1, 2]));
        // No other hull has links here.
        assert_eq!(g.node_path(0, 2, &Mover::new(Hull::Large, Moves::GROUND)), None);
        let short_legs = Mover { jump: JumpLimits { rise: 80.0, drop: 192.0, distance: 50.0 }, ..jumper };
        assert_eq!(g.node_path(0, 2, &short_legs), None);
    }

    #[test]
    fn route_uses_nodes_and_cuts_corners() {
        let nodes = [(100.0, 0.0, 0.0), (150.0, 0.0, 0.0), (200.0, 0.0, 0.0), (300.0, 0.0, 0.0)];
        let g = NodeGraph::parse(&file(&nodes, &[(0, 1, 1), (1, 2, 1), (2, 3, 1)])).unwrap();
        let x = |v: f64| DVec3::X * v;
        let route = g.route(DVec3::ZERO, x(400.0), Hull::Human, Moves::GROUND, &short).unwrap();
        // The node at 150 is skipped: 100 to 200 is a clear walk.
        assert_eq!(route, vec![x(0.0), x(100.0), x(200.0), x(300.0), x(400.0)]);
        // Too far from any node.
        assert_eq!(g.route(x(-900.0), x(400.0), Hull::Human, Moves::GROUND, &short), None);
    }

    #[test]
    fn jumps_are_not_cut_short() {
        let nodes = [(100.0, 0.0, 0.0), (200.0, 0.0, 0.0)];
        let g = NodeGraph::parse(&file(&nodes, &[(0, 1, 2)])).unwrap();
        let walk = |a: DVec3, b: DVec3| a.distance(b) < 250.0;
        let route = g.route(DVec3::ZERO, DVec3::X * 300.0, Hull::Human, Moves::GROUND | Moves::JUMP, &walk);
        assert_eq!(route.map(|r| r.len()), Some(4));
    }

    #[test]
    fn versions_are_compared() {
        let g = NodeGraph { map_version: 7, ..Default::default() };
        assert_eq!(g.is_current(7, false), Currency::Current);
        assert_eq!(g.is_current(7, true), Currency::MapIsNewer);
        assert_eq!(g.is_current(8, false), Currency::OtherMapVersion { graph: 7, map: 8 });
        let mut bsp = vec![0; 1036];
        bsp[..4].copy_from_slice(b"VBSP");
        bsp[1032] = 157;
        assert_eq!(bsp_map_version(&bsp), Some(157));
        assert_eq!(bsp_map_version(&bsp[..1035]), None);
    }

    #[test]
    fn hulls_have_names_and_classes() {
        for (i, h) in Hull::ALL.into_iter().enumerate() {
            assert_eq!((h.index(), Hull::from_name(h.name())), (i, Some(h)));
        }
        assert_eq!(hull_of_class("NPC_Combine_S"), Some(Hull::Human));
        assert_eq!(hull_of_class("npc_hunter"), Some(Hull::MediumTall));
        assert_eq!(hull_of_class("prop_physics"), None);
    }

    /// Set `HP_SEQ_AIN` to a graph file, and `HP_SEQ_BSP` to its map for the version check.
    #[test]
    #[ignore = "needs a real node graph file"]
    fn real_file() {
        let data = std::fs::read(std::env::var("HP_SEQ_AIN").unwrap()).unwrap();
        let g = NodeGraph::parse(&data).unwrap();
        println!("map version {}, {} nodes, {} links", g.map_version, g.nodes.len(), g.links.len());
        println!("skipped {}, ids {}", g.skipped_links, g.nodes.iter().filter(|n| n.editor_id.is_some()).count());
        for h in Hull::ALL {
            let n = g.links.iter().filter(|l| l.moves[h.index()].intersects(Moves::GROUND)).count();
            println!("{}: {n} ground links", h.name());
        }
        if let Ok(bsp) = std::env::var("HP_SEQ_BSP") {
            let version = bsp_map_version(&std::fs::read(bsp).unwrap()).unwrap();
            println!("BSP version {version}: {:?}", g.is_current(version, false));
        }
        let from = DVec3::new(5856.0, 4160.0, 324.0);
        let goal = g.nodes[g.closest_node(DVec3::new(5880.0, 7424.0, 328.0)).unwrap()].position(Hull::Human);
        // No world here: only short straight walks count as clear.
        let walk = |a: DVec3, b: DVec3| a.distance(b) < 200.0;
        let start = g.nearest_node(from, &Mover::new(Hull::Human, Moves::GROUND), &|_| true);
        println!("start node {start:?}, goal {goal}");
        let route = g.route(from, goal, Hull::Human, Moves::GROUND, &walk).unwrap();
        let length: f64 = route.windows(2).map(|p| p[0].distance(p[1])).sum();
        println!("{} points, {length:.0} units: {route:.0?}", route.len());
        assert!(g.nodes.len() > 1 && length >= from.distance(goal) - 1.0);
    }
}
