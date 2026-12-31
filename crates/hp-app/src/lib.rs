pub mod actions;
pub mod automation;
pub mod budget;
pub mod audio_content;
pub mod anchors;
pub mod checks;
pub mod chrome;
pub mod cinematic;
pub mod console;
pub mod data_colors;
pub mod deform;
pub mod dialog_keys;
pub mod dnd;
pub mod extend;
pub mod fgd_scan;
pub mod foliage;
pub mod fonts;
pub mod games;
pub mod grid;
pub mod grid_rotate;
pub mod hover;
pub mod i18n;
pub mod layout;
pub mod links;
pub mod model_compiler;
pub mod mod_profiles;
/// CSEET: shared by the Lighting audit window and the lighting audit MCP tools.
pub mod lighting_audit;
pub mod sky_align;
pub mod model_inventory;
pub mod native_window;
pub mod os;
pub mod pick;
pub mod raytracing_ui;
pub mod review;
pub mod runtime;
pub mod scatter;
pub mod settings;
/// CSEET: several windows share one settings.toml (save only what changed, take in the others' changes).
pub mod settings_sync;
pub mod sidecar;
/// CSEET: the 3D skybox alignment check on screen (Sky in place, overlay, walk).
pub mod sky_view;
pub mod source_filter;
pub mod state;
pub mod storage;
pub mod strings;
pub mod testing;
pub mod theme;
/// CSEET: which blend materials the terrain tiling fix can use.
pub mod tiling_blend;
pub mod tool;
pub mod tour;
pub mod transition_sync;
pub mod world_mode;
pub mod view;
pub mod view_overlays;
pub mod vtf_external;
pub mod widgets;

pub use actions::Action;
pub use console::Severity;
pub use state::{AppState, AssetsApi, FgdReport, Gfx};
pub use tool::{Tool, ToolFlow, ToolId, ToolMenuEntry, ViewInput};
pub use view::{QuadrantView, ViewInfo, ViewKind};

pub fn register_translations() {
    i18n::register(strings::TR);
    i18n::register(settings_sync::TR); // CSEET
    i18n::register(games::TR);
    i18n::register(chrome::TR);
    i18n::register(runtime::fog::TR);
    i18n::register(runtime::light_origin::TR); // CSEET
    i18n::register(runtime::update::TR);
    i18n::register(storage::TR);
    i18n::register(sky_view::TR); // CSEET
    for table in actions::TABLES {
        i18n::register(table);
    }
}
