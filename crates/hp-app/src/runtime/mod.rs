mod blender;
mod brush;
pub mod collaboration;
mod compile;
pub mod contact_live;
mod content;
mod cubemaps;
mod discord;
mod entities;
pub mod fade;
pub mod fog;
mod gpu;
mod health;
pub mod helpers;
pub mod instances;
mod lab;
mod soundcolor;
pub use soundcolor::SoundColorRuntime;
pub mod soundscape;
pub use soundscape::SoundscapeRuntime;
pub mod adapter;
mod launch;
pub mod light_origin;
mod lighting;
mod livelink;
mod mcp;
mod mesh;
mod mesh_disp;
mod optimize;
pub mod perf;
mod placement;
mod precision;
pub mod primitive_scene;
pub mod primitives;
pub mod render;
mod roadside;
mod scene_design;
mod selection;
mod shader;
pub mod shadow;
mod sky_align;
mod startup;
pub mod update;
mod visibility;
mod vtf;
pub mod wind;
mod workflow;

pub use blender::{BlenderLink, BlenderNote, BlenderRuntime, BlenderTarget, DispSent};
pub use brush::BrushRuntime;
pub use compile::{CompileBadge, CompileBrowse, CompileProgress, CompileRuntime};
pub use contact_live::{ContactLiveRuntime, ContactState, Landing, LiveReport, LiveScene};
pub use content::{
    AssetCollectRequest, AssetCollectSummary, CaptureState, CapturedImage, ChecklistRow, ContentRuntime,
    MapAssetsRuntime, MissingCounts, ReleaseReport,
};
pub use cubemaps::CubemapRuntime;
pub use discord::{DiscordRuntime, DiscordStatus};
pub use entities::{AssetKind, AssetPick, EntitiesRuntime, KeyvalueClip};
pub use gpu::{
    GpuHardware, GpuRelease, GpuReleased, GpuRuntime, MemoryTier, TextureStreaming, VramBreakdown, VramPressure,
    VramSource,
};
pub use precision::{
    AcceptedContacts, ContactPoints, InspectFinding, InspectGroup, InspectKind, InspectRuntime, PrecisionGhost, PrecisionRuntime,
};
pub use health::{BudgetMute, HealthRuntime, LeakResult, SmartGroundMute, SmartOffer, SmartOfferAction};
pub use helpers::HelpersRuntime;
pub use instances::InstancesRuntime;
pub use lab::{
    CollisionElement, CombineRequest, CombineTarget, DEFAULT_CAMERA_DISTANCE, DeformBakeRequest, DeformBakeStatus, DeformRuntime, DEFAULT_PLAYER_MODEL, FlyTextureOp, FlyTextureRuntime,
    LabRuntime, LightStyleReport, ParticlePreviewRuntime, PlayerPlace, PlayerState, SceneInput, SceneNpc, SceneReport, SceneRing, PropCreationRequest,
    PropperCollisionCommand, PropperCollisionInfo, PropperPieceInfo, TrainReport,
};
pub use launch::{ContentUse, GameState, LaunchRuntime, MapLoadReport, content_use};
pub use lighting::{
    BakeKind, BakePhase, BakeProgress, BakeSummary, BudgetEntry, BudgetSummary, IndirectPhase, IndirectStatus,
    LightCostEntry, LightingRuntime, PreparedStatus, PreviewStats, RayTracingStatus, RelightStats, SkyboxShadeStatus,
};
pub use livelink::{FireForm, LiveLinkRuntime};
pub use mcp::{AiActionEntry, AiAnswer, FolderAsk, McpClientRow, McpRuntime, PendingAiCall};
pub use mesh::{DispLoopRequest, EdgeRequest, ErosionDialog, MeshRuntime, TerrainPreview};
pub use mesh_disp::MeshDispRuntime;
pub use optimize::{ANALYSIS_PORTALS, AutoItem, AutoKind, AutoPreview, OptimizeRuntime};
pub use perf::{
    BenchFrame, BenchRequest, BenchResult, FRAME_PHASES, FramePhases, GpuPasses, LONG_FRAME_MS, LONG_FRAMES_KEPT,
    LOW_END_VRAM, LongFrame, LowEnd, PerfLevel, PerfPlan, PerfRuntime, PerfSample, REDRAW_REASONS, Reflections,
    RepaintCount, Span, ViewCost, main_spans, mark_main_thread, take_spans,
};
pub use placement::{
    CreatePrefabRequest, FileStamp, PlacementRuntime, PrefabCache, PrefabLoad, PrefabTokens, RealDims, UnitDims,
    file_stamp, placement_unit_text, real_num,
};
pub use render::RenderRuntime;
pub use scene_design::{RangeHandle, RangeTune, SceneDesign, SceneFrame, SceneMove, TestPlayer, Verdict, WalkPoint};
pub use roadside::{PreviewLine, PreviewTri, RoadPreview, RoadsideRuntime};
pub use selection::{DragTransform, LiftedFace, SelectionRuntime};
pub use shader::{LiveGraph, ShaderRequest, ShaderRuntime};
pub use sky_align::{CheckKey, FixPreview, SkyAlignRuntime};
pub use startup::{OpeningStatus, PreloadMaterial, PreloadResource, PreloadResult, ResourceLoading, StartupRuntime};
pub use update::{UpdateFailure, UpdateInfo, UpdateRuntime, UpdateStatus};
pub use visibility::VisibilityRuntime;
pub use vtf::{VtfRequest, VtfRuntime};
pub use workflow::{MAX_DROPPED, MapTabInfo, TabRequest, WorkflowMapMemory, WorkflowRuntime};

#[derive(Debug, Default)]
pub struct Runtime {
    pub collaboration: collaboration::CollaborationRuntime,
    pub primitives: primitives::PrimitivesRuntime,
    pub fade: fade::FadePreview,
    pub selection: SelectionRuntime,
    pub brush: BrushRuntime,
    pub workflow: WorkflowRuntime,
    pub instances: InstancesRuntime,
    pub visibility: VisibilityRuntime,
    pub helpers: HelpersRuntime,
    pub mesh: MeshRuntime,
    pub mesh_disp: MeshDispRuntime,
    pub entities: EntitiesRuntime,
    pub render: RenderRuntime,
    pub lighting: LightingRuntime,
    pub placement: PlacementRuntime,
    pub precision: PrecisionRuntime,
    /// CSEET Precision Placement: Contact Assist, the live mode.
    pub contact_live: ContactLiveRuntime,
    pub roadside: RoadsideRuntime,
    pub compile: CompileRuntime,
    pub startup: StartupRuntime,
    pub launch: LaunchRuntime,
    pub content: ContentRuntime,
    pub health: HealthRuntime,
    /// CSEET: the Budget panel and the in-game performance budget.
    pub budget: crate::budget::BudgetRuntime,
    /// CSEET: Cinematic Mode (shots, preview playback, render queue).
    pub cine: crate::cinematic::CineRuntime,
    pub optimize: OptimizeRuntime,
    pub cubemaps: CubemapRuntime,
    pub lab: LabRuntime,
    pub mcp: McpRuntime,
    pub discord: DiscordRuntime,
    pub update: UpdateRuntime,
    pub blender: BlenderRuntime,
    pub gpu: GpuRuntime,
    pub storage: crate::storage::StorageRuntime,
    pub shader: ShaderRuntime,
    pub vtf: VtfRuntime,
    pub livelink: LiveLinkRuntime,
    pub review: crate::review::ReviewRuntime,
    /// CSEET: mod profiles (start-up mod scan, prompts, confirmation, health page).
    pub mod_profiles: crate::mod_profiles::discover::ModRuntime,
    /// CSEET: new FGD detection (start-up scan, prompt).
    pub fgd_scan: crate::fgd_scan::FgdScanRuntime,
    /// CSEET: several windows share one settings.toml.
    pub settings_sync: crate::settings_sync::SyncRuntime,
    /// CSEET: the 3D skybox alignment check.
    pub sky_align: SkyAlignRuntime,
    /// CSEET Sequence Preview: ranges, test player and timeline moment of the editor views.
    pub scene_design: SceneDesign,
}
