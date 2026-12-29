use std::path::PathBuf;

#[derive(Debug, Default)]
pub struct LabRuntime {
    pub logic_open: bool,
    pub open_bsp: Option<PathBuf>,
    pub decompiled_from: Option<PathBuf>,
    pub nav_file: Option<PathBuf>,
    pub nav_summary: Option<(PathBuf, usize, usize)>,
    pub nav_generating: bool,
    pub nav_generated: Option<Result<(PathBuf, usize, u128), String>>,
    pub decompiling: Option<String>,
    pub player: PlayerState,
    pub unprop_open: bool,
    pub propper_options_open: bool,
    pub propper_create_open: bool,
    pub propper_create_confirmed: bool,
    pub propper_create_request: Option<Box<PropCreationRequest>>,
    pub propper_lod_view: usize,
    pub propper_lod_levels: Vec<(usize, f64)>,
    pub propper_lod_camera: Option<f64>,
    pub propper_lod_camera_request: Option<f64>,
    pub propper_collision_info: Option<PropperCollisionInfo>,
    pub propper_collision_commands: Vec<PropperCollisionCommand>,
    pub combine_open: bool,
    pub combine_request: Option<Box<CombineRequest>>,
    pub combine_busy: bool,
    pub combine_target: Option<CombineTarget>,
    /// Combine cables waiting for their model compile (run one at a time after combine_request).
    pub cable_queue: Vec<Box<CombineRequest>>,
    pub particles: ParticleReport,
    pub particle_preview: ParticlePreviewRuntime,
    pub fly_texture: FlyTextureRuntime,
    pub sniffer: SnifferRuntime,
    pub sound_color: super::soundcolor::SoundColorRuntime,
    pub soundscape: super::soundscape::SoundscapeRuntime,
    /// CSEET Deform mode: panel, bake requests and the background bake status.
    pub deform: DeformRuntime,
}

/// CSEET Deform mode runtime.
#[derive(Debug, Default)]
pub struct DeformRuntime {
    pub panel_open: bool,
    /// Bakes asked for (the newest request for a prop replaces an older one and cancels its running bake).
    pub bake_requests: Vec<DeformBakeRequest>,
    /// The running or last bake per prop.
    pub status: Vec<DeformBakeStatus>,
    /// Prop being dragged in the panel or with a handle (its preview is not in the document yet).
    pub dragging: Option<hp_editor::Id>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeformBakeRequest {
    pub prop: hp_editor::Id,
    /// Content folder the model is exported to (default the game folder).
    pub destination: Option<PathBuf>,
    /// Swap the prop to the baked model when it is done (one undo step).
    pub swap: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeformBakeStatus {
    pub prop: hp_editor::Id,
    /// models/cseet_deform/....mdl
    pub model: String,
    pub hash: u64,
    pub stage: String,
    pub fraction: f32,
    pub running: bool,
    pub swapped: bool,
    pub error: Option<String>,
    pub triangles_before: usize,
    pub triangles_after: usize,
    pub pieces_before: usize,
    pub pieces_after: usize,
    pub collision: String,
    pub warnings: Vec<String>,
    pub destination: Option<PathBuf>,
    pub seconds: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropperCollisionInfo {
    pub mode: String,
    pub pieces: Vec<PropperPieceInfo>,
    pub piece: usize,
    pub element: String,
    pub selected: Option<usize>,
    pub modelname: String,
    pub cdmaterials: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropperPieceInfo {
    pub vertices: Vec<[f64; 3]>,
    pub edges: Vec<[usize; 2]>,
    pub faces: Vec<Vec<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollisionElement {
    Vertex,
    Edge,
    Face,
}

impl CollisionElement {
    pub fn id(self) -> &'static str {
        match self {
            CollisionElement::Vertex => "vertex",
            CollisionElement::Edge => "edge",
            CollisionElement::Face => "face",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PropperCollisionCommand {
    Mode(String),
    Move { piece: usize, element: CollisionElement, index: usize, delta: glam::DVec3, snap: bool },
    AddBox,
    RemovePiece(usize),
    ModelName(String),
    CdMaterials(String),
}

#[derive(Clone, Debug)]
pub struct CombineRequest {
    pub props: Vec<hp_editor::Id>,
    pub creation: PropCreationRequest,
    pub keys: Vec<(String, String)>,
    pub keep_originals: bool,
    pub draw_calls: (usize, usize),
    pub warnings: Vec<String>,
    pub target: Option<CombineTarget>,
}

/// Where a combine comes from when a tool (the spline fence) asks for it: the model name to
/// propose, the hidden visgroup of the originals and the object that owns the merged prop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CombineTarget {
    pub model: String,
    pub visgroup: String,
    pub owner: Option<hp_editor::Id>,
}

#[derive(Clone, Debug)]
pub struct PropCreationRequest {
    pub source_serial: u64,
    pub solid_ids: Vec<hp_editor::Id>,
    pub geometry: hp_editor::prop_export::PropGeometry,
    pub options: hp_editor::prop_export::PropOptions,
    pub directives: hp_editor::prop_export::PropDirectives,
    pub model: String,
    pub source_dir: PathBuf,
    pub destination: PathBuf,
    pub surface_prop: String,
    pub reuse_materials: bool,
    pub lod: crate::settings::ModelLodSettings,
    /// Generated files (materials/... .vmt and .vtf) packed with the model, used before the game content.
    pub generated: Vec<(String, Vec<u8>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParticlePreviewRuntime {
    pub open: bool,
    pub selected: Option<String>,
    pub search: String,
    pub fx_active: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlyTextureRuntime {
    pub active: bool,
    pub view: usize,
    pub target: Option<hp_editor::FaceRef>,
    pub material: String,
    pub key: Option<(glam::DVec3, f64, f64, u64)>,
    pub last: Option<FlyTextureOp>,
    pub free_cursor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlyTextureOp {
    Apply,
    ApplyBrush,
    Pick,
    Align,
}

#[derive(Debug, Default)]
pub struct SnifferRuntime {
    pub open: bool,
    pub consent_open: bool,
    pub handle: Option<std::sync::Arc<hp_sniffer::session::SnifferHandle>>,
    pub log: Vec<hp_sniffer::session::LogLine>,
    pub log_cursor: usize,
    pub open_vmf: Option<PathBuf>,
    pub open_content: Option<PathBuf>,
    pub opened: Option<PathBuf>,
    pub outcome: Option<std::sync::Arc<hp_sniffer::session::Outcome>>,
    pub error: Option<String>,
    pub show_settings: bool,
    pub show_log: bool,
    pub follow_log: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParticleReport {
    pub playing: Vec<(u32, String)>,
    pub particles: usize,
    pub loaded: std::collections::BTreeMap<String, String>,
    pub missing: std::collections::BTreeSet<String>,
    pub unsupported: std::collections::BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    pub active: bool,
    pub start_request: bool,
    pub feet: glam::DVec3,
    pub velocity: glam::DVec3,
    pub on_ground: bool,
    pub crouched: bool,
    pub duck: f64,
    pub third_person: bool,
    pub noclip: bool,
    pub wireframe: u8,
    pub hide_counters: bool,
    /// CSEET Sequence Preview: hides the view cones, rings and routes of the scene.
    pub hide_scene: bool,
    pub scene: std::sync::Arc<SceneReport>,
    /// Inputs to send into the running scene at the next frame.
    pub scene_inputs: Vec<SceneInput>,
    pub hide_tools: bool,
    pub editor_world: bool,
    pub model: String,
    pub saved_camera: Option<crate::view::Camera3d>,
    pub camera_distance: f64,
    pub anim: String,
    pub anim_time: f64,
    pub air_time: f64,
    pub in_teleport: bool,
    pub light_requests: Vec<(String, Option<bool>)>,
    pub place_request: Option<PlayerPlace>,
    pub light_styles: LightStyleReport,
    pub fires: Vec<(hp_vmf::Id, bool)>,
    pub train_requests: Vec<(Option<String>, Option<bool>)>,
    pub trains: Vec<TrainReport>,
}

/// CSEET Sequence Preview: an input sent into the scene of the player view, like `ent_fire`: to one entity, or to
/// every entity named `target`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneInput {
    pub id: Option<u32>,
    pub target: String,
    pub input: String,
    pub param: String,
}

impl SceneInput {
    pub fn to(id: u32, input: &str, param: &str) -> Self {
        Self { id: Some(id), target: String::new(), input: input.to_owned(), param: param.to_owned() }
    }
}

/// CSEET Sequence Preview: what the player view draws over a running scene. The texts are translated.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneReport {
    pub npcs: Vec<SceneNpc>,
    pub rings: Vec<SceneRing>,
    pub notes: Vec<String>,
    /// The name of the `point_viewcontrol` the player looks through.
    pub camera: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneNpc {
    pub id: u32,
    pub name: String,
    /// What it does: its script, attacking...
    pub doing: String,
    /// Why it sees the player or not.
    pub sight: String,
    pub seen: bool,
    /// How the light it carries turns, when it has one.
    pub light: String,
    /// The light turns too fast, or points away from where the NPC faces.
    pub light_wrong: bool,
    pub attacks: bool,
    pub origin: glam::DVec3,
    pub eye: glam::DVec3,
    pub yaw: f64,
    /// The view cone: degrees to each side, and how far.
    pub half_angle: f64,
    pub distance: f64,
    /// Where something is in the way of its eyes.
    pub blocked: Option<glam::DVec3>,
    pub ahead: Vec<glam::DVec3>,
    /// The way is a straight guess: no node graph.
    pub guess: bool,
    /// Without its view cone and with a short label.
    pub quiet: bool,
}

/// A distance an `ai_script_conditions` tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneRing {
    pub center: glam::DVec3,
    pub radius: f64,
    /// The test passes now.
    pub passed: bool,
    pub text: String,
    /// The `ai_script_conditions` and the keyvalue the distance comes from, and the value with its sign.
    pub entity: u32,
    pub key: &'static str,
    pub value: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerPlace {
    pub feet: Option<glam::DVec3>,
    pub eye: Option<glam::DVec3>,
    pub yaw: Option<f64>,
    pub pitch: Option<f64>,
    pub noclip: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrainReport {
    pub id: u32,
    pub name: String,
    pub class: String,
    pub active: bool,
    pub moving: bool,
    pub speed: f64,
    pub max_speed: f64,
    pub origin: glam::DVec3,
    pub angles: glam::DVec3,
    pub node: String,
    pub next: String,
    pub user_control: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightStyleReport {
    pub time: f64,
    pub styles: Vec<(u8, String, f32)>,
    pub lights: Vec<(String, u8, bool, String)>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            active: false,
            start_request: false,
            feet: glam::DVec3::ZERO,
            velocity: glam::DVec3::ZERO,
            on_ground: false,
            crouched: false,
            duck: 0.0,
            third_person: false,
            noclip: false,
            wireframe: 0,
            hide_counters: false,
            hide_scene: false,
            scene: Default::default(),
            hide_tools: true,
            editor_world: false,
            model: DEFAULT_PLAYER_MODEL.to_owned(),
            saved_camera: None,
            camera_distance: DEFAULT_CAMERA_DISTANCE,
            anim: String::new(),
            anim_time: 0.0,
            air_time: 0.0,
            in_teleport: false,
            light_requests: Vec::new(),
            place_request: None,
            light_styles: LightStyleReport::default(),
            fires: Vec::new(),
            scene_inputs: Vec::new(),
            train_requests: Vec::new(),
            trains: Vec::new(),
        }
    }
}

pub const DEFAULT_PLAYER_MODEL: &str = "models/player/group01/male_07.mdl";

pub const DEFAULT_CAMERA_DISTANCE: f64 = 200.0;
