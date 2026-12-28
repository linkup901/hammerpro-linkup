//! CSEET: every user-facing action and setting must have an MCP path, so an AI can drive all of CSEET.
//! These tests fail when a new action or setting key is added without one.

use hp_app::Action;
use hp_app::settings::Settings;
use serde_json::Value;

use super::tools::all_specs;

/// Actions that open an interactive tool or a dialog: run_action alone cannot finish them, so each has
/// tools that do the whole job.
const ACTION_TOOLS: &[(&str, &[&str])] = &[
    ("nodraw_hidden_faces", &["auto_nodraw", "find_hidden_faces", "apply_nodraw"]),
    ("tool_knife", &["knife_cut"]),
    ("deform_mode", &["show_deform", "set_deform", "get_deform", "clear_deform", "bake_deform"]),
    ("tool_deform", &["set_deform", "get_deform", "get_tool_options"]),
    ("tool_loop_cut", &["insert_edge_loop", "select_edge_loop"]),
    ("add_trims", &["add_trims"]),
    ("bridge_faces", &["bridge_faces"]),
    ("insert_edge_loop", &["insert_edge_loop"]),
    ("extend_face_to_plane", &["extend_face_to_plane"]),
    ("drop_to_ground", &["drop_to_ground", "smart_ground"]),
    ("add_mod", &["add_mod_profile", "confirm_add_mod", "analyse_mod"]),
    ("mod_health", &["mod_health", "fix_mod_problem"]),
    ("smart_seamless", &["seamless_survey", "smart_sew", "seamless_tiling", "seamless_settings"]),
    ("audio_audit", &["audio_report", "audio_qa", "footstep_check", "acoustic_probes", "sound_occlusion", "sound_zoning",
        "ambient_suggest", "loudness_report", "audio_audit_settings"]),
    ("show_workshop", &["show_workshop", "workshop_targets", "workshop_audit", "workshop_report", "workshop_decide",
        "workshop_apply_fixes", "workshop_checklist"]),
    ("show_cinematic", &["cinematic_show", "cinematic_create_project", "cinematic_get_project"]),
    ("cinematic_workspace", &["cinematic_workspace", "cinematic_select_shot", "cinematic_set_timeline_view", "cinematic_select_keyframes",
        "cinematic_move_keyframes", "cinematic_undo", "cinematic_redo"]),
    ("show_review", &["list_proposals", "get_proposal", "preview_proposal", "set_proposal_items", "approve_proposal",
        "reject_proposal", "review_history", "stage_tool_call", "set_review_settings"]),
    ("sprinkle_types", &["list_sprinkle_types", "edit_sprinkle_type"]),
    ("browse_textures", &["search_materials", "set_current_material", "describe_ui"]),
    ("lighting_audit", &["show_lighting_audit", "lighting_audit", "audit_lights", "light_consistency", "light_usage", "glow_sprites", "tonemap_report"]),
    ("show_precision", &["contact_report", "precise_place", "flush_faces", "extend_to_meet", "contact_inspector", "contact_points"]),
    ("precise_make_contact", &["precise_place"]),
    ("precise_remove_intersection", &["precise_place"]),
    ("precise_seat", &["precise_place"]),
    ("extend_to_meet", &["extend_to_meet"]),
    ("sky_alignment", &["show_sky_alignment"]),
    ("scene_timeline", &["scene_timeline"]),
    ("toggle_test_player", &["test_player"]),
];

/// The CSEET features and the MCP tools that cover them (read, change, act, answer prompts, results).
pub(crate) const CSEET_COVERAGE: &[(&str, &[&str])] = &[
    ("engine hunk / edicts / limits", &["get_map_limits", "get_problems", "recheck_map"]),
    ("budget near-limit popup", &["budget_popup", "get_automation", "set_automation"]),
    ("budget panel / in-game performance budget / heatmap", &["get_budget_panel", "set_budget_panel", "get_view_cost",
        "get_cost_heatmap", "set_perf_thresholds", "set_setting"]),
    ("Cinematic Mode: projects, shots, keyframes, lens, playback", &["cinematic_create_project", "cinematic_open_project",
        "cinematic_save_project", "cinematic_get_project", "cinematic_list_shots", "cinematic_create_shot", "cinematic_delete_shot",
        "cinematic_set_sequence", "cinematic_set_camera", "cinematic_add_keyframe", "cinematic_update_keyframe",
        "cinematic_remove_keyframe", "cinematic_set_interpolation", "cinematic_set_look_target", "cinematic_set_lens",
        "cinematic_seek", "cinematic_play", "cinematic_pause", "cinematic_show"]),
    ("Cinematic Mode: clean capture, scouting, validation", &["cinematic_render_preview", "cinematic_capture",
        "cinematic_render_contact_sheet", "cinematic_validate_shot", "cinematic_validate_scene", "cinematic_map_overview",
        "cinematic_get_landmarks", "cinematic_find_ground", "cinematic_raycast", "cinematic_check_visibility",
        "cinematic_capture_grid", "cinematic_capture_panorama", "cinematic_check_path"]),
    ("Cinematic Mode: offline render queue", &["cinematic_set_render_settings", "cinematic_render_shot", "cinematic_render_queue",
        "cinematic_get_progress", "cinematic_cancel_render", "cinematic_resume_render", "cinematic_get_frame",
        "cinematic_export_manifest"]),
    ("Cinematic workspace: shot library, timeline, inspector, cinematic undo", &["cinematic_workspace", "cinematic_select_shot",
        "cinematic_reorder_shots", "cinematic_duplicate_shot", "cinematic_rename_shot", "cinematic_set_timeline_view",
        "cinematic_select_keyframes", "cinematic_move_keyframes", "cinematic_delete_keyframes", "cinematic_retime_shot",
        "cinematic_undo", "cinematic_redo", "cinematic_history"]),
    ("Cinematic music and production: audio, waveform, markers, beats, takes, storyboard, sequence", &["cinematic_import_audio",
        "cinematic_set_music", "cinematic_get_waveform", "cinematic_import_markers", "cinematic_set_markers",
        "cinematic_detect_beats", "cinematic_fit_cuts_to_markers", "cinematic_list_takes", "cinematic_update_take",
        "cinematic_export_project_manifest", "cinematic_export_storyboard", "cinematic_export_sequence"]),
    ("Cinematic in-game recording: export shots for the game to record, import the recording as takes", &["cinematic_export_ingame",
        "cinematic_import_ingame", "cinematic_list_takes"]),
    ("Cinematic advanced camera: depth of field, focus pulls, motion blur, environment, presets, path nudge", &["cinematic_set_dof",
        "cinematic_set_focus_key", "cinematic_set_motion_blur", "cinematic_set_environment", "cinematic_list_presets",
        "cinematic_apply_preset", "cinematic_save_preset", "cinematic_nudge_path", "cinematic_check_path"]),
    ("auto-nodraw modes", &["auto_nodraw", "get_automation", "set_automation", "get_problems"]),
    ("nodraw sliver / player view", &["get_problems", "review_visgroup", "player_view", "play_replay", "fix_problems"]),
    ("Sequence Preview: scripted scenes, what NPCs see, scene cameras", &["play_scene", "play_replay", "player_view"]),
    ("Sequence Preview: condition distances, test player, Scene timeline", &["test_player", "scene_timeline", "set_keyvalue",
        "edit_connection"]),
    ("spline fence merge / corners", &["generate_along_spline", "combine_props"]),
    ("Combine cables (spline cable style combine)", &["create_cable", "edit_cable", "rebuild_cable", "import_cables",
        "get_spline"]),
    ("repeat any model (scale handles: Repeat instead of scale)", &["repeat_model", "reflow_repeat", "set_tool_options",
        "set_setting"]),
    ("repeat keep level (Transform > Keep level)", &["repeat_model", "reflow_repeat", "set_setting"]),
    ("Deform mode (scale, taper, twist, bend a prop; budget readout; preview, round-trip gate, bake, swap)", &["set_deform", "get_deform",
        "clear_deform", "bake_deform", "deform_roundtrip", "show_deform", "get_tool_options", "undo"]),
    ("mesh tools", &["bridge_faces", "insert_edge_loop", "knife_cut", "extend_face_to_plane", "get_tool_options", "set_tool_options"]),
    ("grounding / smart ground", &["drop_to_ground", "smart_ground", "smart_ground_prompt"]),
    ("model inventory / review visgroups", &["model_inventory", "review_visgroup"]),
    ("integrity / repair ids / terrain tiling", &["get_problems", "fix_problems", "fix_terrain_tiling"]),
    ("transitions / map order", &["world_graph", "world_retarget", "transition_pairs", "transition_compare", "transition_copy_from_other", "map_order"]),
    ("fog", &["get_problems"]),
    ("Smart Seamless", &["seamless_survey", "smart_sew", "seamless_tiling", "fix_terrain_tiling", "seamless_settings"]),
    ("lighting audit", &["lightmap_cost", "suggest_lightmap_scales", "light_consistency", "light_usage", "compile_log_report",
        "tonemap_report", "glow_sprites", "lightmap_topdown", "lighting_audit_settings", "visgroup_check"]),
    ("model fixer / UV / edict optimizer", &["model_fix_problems", "model_fix_apply", "fit_face_texture", "continue_texture"]),
    ("checks and automation", &["get_automation", "set_automation"]),
    ("view overlays / tours / hints", &["list_view_overlays", "set_view_overlay", "apply_hammerpp_overlay_defaults",
        "show_overlays_panel", "list_tutorials", "start_tutorial", "step_tutorial", "stop_tutorial", "set_tutorial_options"]),
    ("layouts", &["get_layout", "set_layout", "list_layout_groups", "set_layout_group", "set_hammerpp_only"]),
    ("privacy / offline / AI permissions (read only)", &["get_ai_permissions"]),
    ("parallel batch compile", &["set_compile_options", "dispatch_batch", "get_batch_status", "cancel_batch"]),
    ("audio audit", &["audio_report", "audio_qa", "footstep_check", "acoustic_probes", "sound_occlusion", "sound_zoning",
        "ambient_suggest", "loudness_report", "audio_audit_settings", "get_automation", "set_automation"]),
    ("review and approvals", &["list_proposals", "get_proposal", "preview_proposal", "set_proposal_items",
        "approve_proposal", "reject_proposal", "review_history", "stage_tool_call", "set_review_settings"]),
    ("named compile presets", &["list_compile_presets", "get_compile_preset", "set_compile_preset", "delete_compile_preset",
        "apply_compile_preset", "assign_compile_preset", "export_compile_preset", "import_compile_preset"]),
    ("lighting compiler Auto (best for this PC)", &["get_lighting_auto", "set_lighting_auto", "select_compiler",
        "set_compile_preset", "dispatch_batch"]),
    ("mod profiles", &["list_mod_profiles", "get_mod_profile", "switch_mod_profile", "read_gameinfo", "analyse_mod",
        "add_mod_profile", "confirm_add_mod", "update_mod_profile", "remove_mod_profile", "import_hammer_configs", "build_mod_fgds",
        "mod_health", "fix_mod_problem", "find_mods", "answer_mod_prompt", "pick_mod_for_map", "choose_mod_for_map",
        "export_mod_profile", "import_mod_profile", "get_automation", "set_automation"]),
    ("new FGD detection", &["list_detected_fgds", "use_detected_fgds", "ignore_detected_fgds", "rescan_fgds",
        "get_automation", "set_automation", "add_fgd", "remove_fgd"]),
    ("Prep for Workshop", &["workshop_targets", "workshop_audit", "workshop_report", "workshop_decide",
        "workshop_apply_fixes", "workshop_checklist", "show_workshop"]),
    ("LAN workers", &["list_workers", "add_worker", "remove_worker", "set_workers", "discover_workers", "get_worker_status"]),
    ("Lighting audit window (one window, sections; merged with audit_lights)", &["show_lighting_audit", "lighting_audit", "audit_lights", "light_usage", "glow_sprites", "lighting_audit_settings"]),
    ("Prep for Workshop tab and ticks", &["open_release_window", "workshop_ticks", "list_map_assets"]),
    ("user-added mods and the new maps indicator", &["find_mods", "answer_mod_prompt", "list_new_maps", "mark_maps_seen",
        "update_mod_profile", "get_settings", "set_setting"]),
    ("privacy settings changed outside Settings (read only: only the user answers the start-up warning)", &["get_ai_permissions"]),
    ("World Mode live copies", &["world_stamp", "world_stamp_undo"]),
    ("Precision Placement: contacts, commands, beams, inspector", &["contact_report", "precise_place", "flush_faces",
        "extend_to_meet", "contact_inspector", "contact_inspector_fix", "contact_points"]),
    ("Sky alignment on screen: window, overlay, 3D skybox in place, walk the edge", &["show_sky_alignment", "preview_sky_camera",
        "set_view_overlay", "set_setting"]),
    ("3D skybox alignment", &["sky_alignment", "sky_alignment_fix", "get_problems", "get_automation", "set_automation"]),
];

/// Setting tables only the user may change (AI permissions, the MCP server, game paths...).
const USER_ONLY: &[&str] = &["privacy", "mcp", "game", "recent_files", "language_chosen", "revision", "content.game_session",
    "content.open_folder", "compile.profiles", "keybindings"];

/// Tables added by CSEET: their keys must be settable through set_setting or name the MCP tool that sets them.
const CSEET_TABLES: &[&str] = &["automation", "transitions", "layout", "overlays", "tour", "seamless", "compile.workers",
    "compile.parallel_jobs", "compile.parallel_ram_cap_mb", "compile.named_presets", "compile.named_preset",
    "compile.preset_step_args", "compile.lighting_auto_order", "placement.smart_ground_interval", "placement.drop_mode",
    "placement.smart_ground_visgroup", "placement.smart_tall_ratio", "placement.ground_tolerance", "health.fixed_visgroup",
    "mod_profiles", "budget", "sky_align"];

fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.starts_with(&format!("{prefix}."))
}

fn tool_names() -> Vec<&'static str> {
    // Retired names (aliases.rs) still count: they stay callable.
    super::aliases::callable_specs().iter().map(|s| s.name).collect()
}

#[test]
fn cseet_features_have_their_tools() {
    let names = tool_names();
    for (feature, tools) in CSEET_COVERAGE.iter().chain(ACTION_TOOLS) {
        for t in *tools {
            assert!(names.contains(t), "{feature}: MCP tool {t} is missing");
        }
    }
}

#[test]
fn every_action_has_an_mcp_path() {
    let reviewed: Vec<&str> = include_str!("mcp_reviewed_actions.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let mut missing = Vec::new();
    for a in Action::ALL.iter().filter(|a| a.is_ready()) {
        let id = a.id();
        if !reviewed.contains(&id) && !ACTION_TOOLS.iter().any(|(x, _)| *x == id) {
            missing.push(id);
        }
    }
    assert!(
        missing.is_empty(),
        "actions with no reviewed MCP path: {missing:?}. Give each an MCP tool (ACTION_TOOLS in \
         mcp_coverage_tests.rs) or check run_action drives it fully and add it to mcp_reviewed_actions.txt"
    );
    for id in &reviewed {
        assert!(Action::from_id(id).is_some(), "mcp_reviewed_actions.txt names an unknown action {id}");
    }
}

fn leaves(v: &Value, path: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(m) if !m.is_empty() => m.iter().for_each(|(k, c)| {
            leaves(c, &if path.is_empty() { k.clone() } else { format!("{path}.{k}") }, out)
        }),
        _ => out.push(path.to_owned()),
    }
}

#[test]
fn cseet_settings_without_files_are_settable() {
    for p in ["sky_align.in_place", "sky_align.tolerance", "overlays.path_lines", "compile.parallel_jobs", "placement.drop_mode", "health.fixed_visgroup"] {
        assert!(super::tools_settings::read_only(p).is_none(), "{p}");
    }
    assert!(super::tools_settings::read_only("compile.workers.password_file").unwrap().contains("set_workers"));
    assert!(super::tools_settings::read_only("privacy.ai_mode").is_some());
    for p in ["compile.named_presets", "compile.named_preset", "compile.preset_step_args.bsp"] {
        assert!(super::tools_settings::read_only(p).unwrap().contains("set_compile_preset"), "{p}");
    }
}

#[test]
fn every_setting_key_has_an_mcp_path() {
    let names = tool_names();
    let mut all = Vec::new();
    leaves(&super::tools_settings::settings_json(&Settings::default()), "", &mut all);
    assert!(all.len() > 200, "{}", all.len());
    let mut missing = Vec::new();
    for p in &all {
        let Some(why) = super::tools_settings::read_only(p) else { continue };
        if USER_ONLY.iter().any(|u| under(p, u)) {
            continue;
        }
        let names_a_tool = why
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|w| w.contains('_') && names.contains(&w));
        let cseet = CSEET_TABLES.iter().any(|t| under(p, t));
        // Outside CSEET's tables, files, folders and programs stay with the user (upstream rule).
        if !names_a_tool && cseet {
            missing.push(format!("{p} ({why})"));
        }
    }
    assert!(missing.is_empty(), "CSEET settings MCP cannot change: {missing:#?}");
}