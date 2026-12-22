//! CSEET Cinematic Mode (View > Cinematic): shots with keyframed camera paths, preview playback in the 3D
//! view, the path layer in the 2D/3D views, clean capture and the offline render queue. The math is in
//! `hp_cine`, the state in `hp_app::cinematic`; everything is also driven over MCP (tools_cinematic).
//! Shots live in a `*.cine.json` project file, never in the VMF.

use hp_app::Action;
use hp_app::i18n::TrTable;
use hp_app::state::RightTab;
use hp_app::{AppState, t, tf};
use hp_cine::{CineProject, Interp, Keyframe, Shot};

use super::{DockTab, Package};
use crate::app::HammerProApp;

pub(crate) mod effects;
pub(crate) mod ingame;
pub(crate) mod jobs;
pub(crate) mod produce;
pub(crate) mod render;
pub(crate) mod scout;
pub(crate) mod workspace;

pub(crate) const TAB: &str = "cinematic";

pub(crate) struct Cinematic;

const HANDLED: &[Action] = &[Action::ShowCinematic, Action::CinematicWorkspace];

impl Package for Cinematic {
    fn handled(&self) -> &'static [Action] {
        HANDLED
    }

    fn handle(&self, app: &mut HammerProApp, ctx: &egui::Context, action: Action) -> bool {
        match action {
            Action::ShowCinematic => show_panel(&mut app.state, None),
            Action::CinematicWorkspace => {
                workspace::open(&mut app.state, None);
            }
            _ => return false,
        }
        ctx.request_repaint();
        true
    }

    fn tick(&self, app: &mut HammerProApp, ctx: &egui::Context) {
        render::set_ctx(ctx);
        let state = &mut app.state;
        let now = state.frame.time;
        // Cinematic undo: one step per finished edit (a drag is one step).
        let busy = ctx.input(|i| i.pointer.any_down());
        state.runtime.cine.commit_history(busy);
        let before = (state.runtime.cine.playing.is_some(), state.runtime.cine.playhead);
        if state.runtime.cine.tick_playback(now) {
            // Keep the music with the picture: restart it when playback loops, stop it at the end.
            let rt = &state.runtime.cine;
            if rt.playing.is_none() {
                produce::music_sync(state, None);
            } else if before.0 && rt.playhead + 1e-3 < before.1 {
                let seq = rt.shot_start() + rt.playhead;
                produce::music_sync(state, Some(seq));
            }
            if state.runtime.cine.drive_camera
                && let Some(p) = state.runtime.cine.pose()
            {
                hp_app::cinematic::drive_camera(state, &p);
            }
            ctx.request_repaint();
        }
        if state.runtime.cine.queue.busy() {
            jobs::pump(state);
            ctx.request_repaint();
        }
    }

    fn dock_tabs(&self, app: &HammerProApp, tabs: &mut Vec<DockTab>) {
        if app.state.runtime.cine.show_panel {
            tabs.push(DockTab { id: TAB, label: t!("action.show_cinematic").to_owned() });
        }
    }

    fn dock_ui(&self, app: &mut HammerProApp, ui: &mut egui::Ui, id: &'static str) -> bool {
        if id != TAB {
            return false;
        }
        panel_ui(ui, &mut app.state);
        true
    }

    fn translations(&self) -> TrTable {
        TR
    }
}

/// Actions the Cinematic workspace takes over while it is open (true: handled here).
pub(crate) fn workspace_action(state: &mut AppState, action: Action) -> bool {
    match action {
        Action::Undo => {
            if let Some(l) = state.runtime.cine.undo() {
                state.runtime.cine.status = tf!("cine.undone", l);
            }
            true
        }
        Action::Redo => {
            if let Some(l) = state.runtime.cine.redo() {
                state.runtime.cine.status = tf!("cine.redone", l);
            }
            true
        }
        Action::Delete => {
            workspace::delete_selected(state);
            true
        }
        _ => false,
    }
}
/// Shows (true), hides (false) or toggles (None) the panel.
pub(crate) fn show_panel(state: &mut AppState, show: Option<bool>) {
    let tab = RightTab::Package(TAB);
    let rt = &mut state.runtime.cine;
    let on = show.unwrap_or(!(rt.show_panel && state.ui.right_tab == tab));
    rt.show_panel = on;
    if on {
        state.ui.right_tab = tab;
        rt.layer = true;
    }
}

/// A new project next to the map (not saved until asked).
pub(crate) fn new_project(state: &mut AppState, name: Option<&str>) {
    let map = state.doc.path().map(std::path::Path::to_path_buf);
    let mut p = CineProject { map: map.clone(), ..CineProject::default() };
    p.name = name.map(str::to_owned).unwrap_or_else(|| {
        map.as_ref().and_then(|m| m.file_stem()).map_or_else(|| "Untitled".to_owned(), |s| s.to_string_lossy().into_owned())
    });
    let c = &state.cameras.cam3d;
    p.camera.position = c.pos;
    p.camera.pitch = c.pitch_deg;
    p.camera.yaw = c.yaw_deg;
    let rt = &mut state.runtime.cine;
    rt.path = map.as_deref().map(hp_cine::project::default_path_for);
    rt.project = Some(p);
    rt.selected = None;
    rt.selected_key = None;
    rt.playhead = 0.0;
    rt.playing = None;
    rt.dirty = true;
    rt.reset_history();
}

/// A keyframe at the editor's 3D camera.
pub(crate) fn key_from_camera(state: &AppState, time: f64) -> Keyframe {
    let c = &state.cameras.cam3d;
    Keyframe { time, position: c.pos, rotation: Some([c.pitch_deg, c.yaw_deg]), ..Keyframe::default() }
}

fn save(state: &mut AppState) {
    let rt = &mut state.runtime.cine;
    let (Some(p), Some(path)) = (rt.project.as_ref(), rt.path.clone()) else {
        rt.status = t!("cine.save_where").to_owned();
        return;
    };
    match p.save(&path) {
        Ok(()) => {
            rt.dirty = false;
            rt.status = tf!("cine.saved", path.display());
        }
        Err(e) => rt.status = e,
    }
}

fn panel_ui(ui: &mut egui::Ui, state: &mut AppState) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        project_row(ui, state);
        if state.runtime.cine.project.is_none() {
            return;
        }
        ui.separator();
        shot_list(ui, state);
        ui.separator();
        if state.runtime.cine.shot().is_some() {
            shot_editor(ui, state);
            ui.separator();
            transport(ui, state);
            ui.separator();
        }
        render_row(ui, state);
    });
}

fn project_row(ui: &mut egui::Ui, state: &mut AppState) {
    ui.horizontal_wrapped(|ui| {
        if ui.button(t!("cine.new_project")).clicked() {
            new_project(state, None);
        }
        let can_save = state.runtime.cine.project.is_some();
        if ui.add_enabled(can_save, egui::Button::new(t!("cine.save"))).clicked() {
            save(state);
        }
        if let Some(path) = state.runtime.cine.path.clone()
            && path.is_file()
            && ui.button(t!("cine.reload")).clicked()
        {
            match CineProject::load(&path) {
                Ok(p) => {
                    state.runtime.cine.project = Some(p);
                    state.runtime.cine.dirty = false;
                }
                Err(e) => state.runtime.cine.status = e,
            }
        }
        ui.checkbox(&mut state.runtime.cine.layer, t!("cine.layer"));
    });
    let rt = &state.runtime.cine;
    match (&rt.project, &rt.path) {
        (Some(p), path) => {
            let file = path.as_ref().map_or_else(|| t!("cine.unsaved").to_owned(), |p| p.display().to_string());
            ui.label(format!("{}{}  ({file})", p.name, if rt.dirty { " *" } else { "" }));
        }
        (None, _) => {
            ui.label(t!("cine.intro"));
        }
    }
    if !rt.status.is_empty() {
        ui.small(rt.status.clone());
    }
}

fn shot_list(ui: &mut egui::Ui, state: &mut AppState) {
    ui.horizontal(|ui| {
        ui.strong(t!("cine.shots"));
        if ui.button(t!("cine.new_shot")).clicked() {
            let key = key_from_camera(state, 0.0);
            let rt = &mut state.runtime.cine;
            if let Some(p) = rt.project.as_mut() {
                let id = p.new_shot_id();
                let mut s = Shot::new(id.clone(), id.clone());
                s.keyframes.push(key);
                p.shots.push(s);
                rt.selected = Some(id);
                rt.selected_key = Some(0);
                rt.playhead = 0.0;
                rt.dirty = true;
            }
        }
    });
    let rt = &mut state.runtime.cine;
    let Some(p) = rt.project.as_ref() else { return };
    let rows: Vec<(String, String)> = p
        .shots
        .iter()
        .map(|s| (s.id.clone(), tf!("cine.shot_row", s.name, s.interpolation.id(), format!("{:.1}", s.duration()), s.keyframes.len())))
        .collect();
    for (id, label) in rows {
        let sel = rt.selected.as_deref() == Some(id.as_str());
        if ui.selectable_label(sel, label).clicked() && !sel {
            rt.selected = Some(id);
            rt.selected_key = None;
            rt.playhead = 0.0;
            rt.playing = None;
        }
    }
}

fn shot_editor(ui: &mut egui::Ui, state: &mut AppState) {
    let cam_key_time = state.runtime.cine.playhead;
    let from_cam = key_from_camera(state, cam_key_time);
    let rt = &mut state.runtime.cine;
    let mut changed = false;
    let mut sel_key = rt.selected_key;
    let Some(shot) = rt.shot_mut() else { return };
    ui.horizontal(|ui| {
        ui.label(t!("cine.name"));
        changed |= ui.text_edit_singleline(&mut shot.name).changed();
    });
    ui.horizontal(|ui| {
        ui.label(t!("cine.interpolation"));
        egui::ComboBox::from_id_salt("cine_interp").selected_text(shot.interpolation.id()).show_ui(ui, |ui| {
            for i in Interp::ALL {
                changed |= ui.selectable_value(&mut shot.interpolation, i, i.id()).changed();
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label(t!("cine.fov"));
        changed |= ui.add(egui::DragValue::new(&mut shot.lens.fov).range(5.0..=150.0).speed(0.5)).changed();
        ui.label(t!("cine.aspect"));
        egui::ComboBox::from_id_salt("cine_aspect").selected_text(shot.lens.aspect.id()).show_ui(ui, |ui| {
            for id in hp_cine::Aspect::IDS {
                if let Some(a) = hp_cine::Aspect::from_id(id) {
                    changed |= ui.selectable_value(&mut shot.lens.aspect, a, id).changed();
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label(t!("cine.ease"));
        changed |= ui.add(egui::DragValue::new(&mut shot.ease.ease_in).range(0.0..=0.5).speed(0.01)).changed();
        changed |= ui.add(egui::DragValue::new(&mut shot.ease.ease_out).range(0.0..=0.5).speed(0.01)).changed();
    });
    ui.horizontal(|ui| {
        ui.strong(t!("cine.keyframes"));
        if ui.button(t!("cine.add_key")).clicked() {
            let mut k = from_cam.clone();
            if shot.keyframes.iter().any(|x| (x.time - k.time).abs() < 1e-3) {
                k.time = shot.duration() + 2.0;
            }
            shot.keyframes.push(k);
            shot.sort();
            changed = true;
        }
        if let Some(i) = sel_key.filter(|i| *i < shot.keyframes.len()) {
            if ui.button(t!("cine.key_to_camera")).clicked() {
                let t = shot.keyframes[i].time;
                shot.keyframes[i] = Keyframe { time: t, ..from_cam.clone() };
                changed = true;
            }
            if ui.button(t!("cine.delete_key")).clicked() {
                shot.keyframes.remove(i);
                sel_key = None;
                changed = true;
            }
        }
    });
    for (i, k) in shot.keyframes.iter().enumerate() {
        let label = format!("{:>5.2}s  ({:.0}, {:.0}, {:.0})", k.time, k.position.x, k.position.y, k.position.z);
        if ui.selectable_label(sel_key == Some(i), label).clicked() {
            sel_key = Some(i);
        }
    }
    if let Some(k) = sel_key.and_then(|i| shot.keyframes.get_mut(i)) {
        ui.horizontal(|ui| {
            ui.label(t!("cine.time"));
            changed |= ui.add(egui::DragValue::new(&mut k.time).range(0.0..=3600.0).speed(0.05)).changed();
        });
        ui.horizontal(|ui| {
            ui.label(t!("cine.position"));
            for v in [&mut k.position.x, &mut k.position.y, &mut k.position.z] {
                changed |= ui.add(egui::DragValue::new(v).speed(1.0)).changed();
            }
        });
        let mut rot = k.rotation.unwrap_or([0.0, 0.0]);
        let mut roll = k.roll.unwrap_or(0.0);
        ui.horizontal(|ui| {
            ui.label(t!("cine.pitch_yaw_roll"));
            let a = ui.add(egui::DragValue::new(&mut rot[0]).range(-89.0..=89.0).speed(0.2)).changed();
            let b = ui.add(egui::DragValue::new(&mut rot[1]).speed(0.5)).changed();
            let c = ui.add(egui::DragValue::new(&mut roll).range(-180.0..=180.0).speed(0.2)).changed();
            if a || b {
                k.rotation = Some(rot);
                changed = true;
            }
            if c {
                k.roll = Some(roll);
                changed = true;
            }
        });
    }
    if changed {
        shot.sort();
    }
    rt.selected_key = sel_key;
    if changed {
        rt.dirty = true;
    }
}

fn transport(ui: &mut egui::Ui, state: &mut AppState) {
    let now = state.frame.time;
    let rt = &mut state.runtime.cine;
    let d = rt.shot().map_or(0.0, Shot::duration);
    let mut scrubbed = false;
    ui.horizontal(|ui| {
        if rt.playing.is_some() {
            if ui.button(t!("cine.pause")).clicked() {
                rt.playing = None;
            }
        } else if ui.button(t!("cine.play")).clicked() {
            let from = if rt.playhead >= d { 0.0 } else { rt.playhead };
            rt.playing = Some(hp_app::cinematic::Playback { started: now, from, looping: false });
        }
        scrubbed = ui.add(egui::Slider::new(&mut rt.playhead, 0.0..=d.max(0.01)).suffix(" s")).changed();
    });
    ui.checkbox(&mut rt.drive_camera, t!("cine.drive_camera"));
    if scrubbed {
        rt.playing = None;
        if rt.drive_camera
            && let Some(p) = rt.pose()
        {
            hp_app::cinematic::drive_camera(state, &p);
        }
    }
}

fn render_row(ui: &mut egui::Ui, state: &mut AppState) {
    ui.horizontal_wrapped(|ui| {
        let sel = state.runtime.cine.selected.clone();
        if ui.add_enabled(sel.is_some(), egui::Button::new(t!("cine.render_shot"))).clicked()
            && let Some(id) = sel
        {
            let r = jobs::submit(state, &[id.clone()], &id, None, None, true, None);
            if let Err(e) = r {
                state.runtime.cine.status = e;
            }
        }
        if ui.button(t!("cine.render_all")).clicked()
            && let Err(e) = jobs::submit(state, &[], "sequence", None, None, true, None)
        {
            state.runtime.cine.status = e;
        }
    });
    let mut cancel = None;
    for j in state.runtime.cine.queue.jobs.iter().rev().take(8) {
        ui.horizontal(|ui| {
            ui.add(egui::ProgressBar::new(j.progress() as f32).desired_width(120.0).text(format!("{}/{}", j.next_frame, j.total_frames)));
            ui.label(format!("{} {} ({})", j.id, j.take, j.status.id()));
            if j.status.active() && ui.small_button(t!("cine.cancel")).clicked() {
                cancel = Some(j.id.clone());
            }
        });
    }
    if let Some(id) = cancel {
        let _ = state.runtime.cine.queue.cancel(&id);
    }
}

const TR: TrTable = &[
    ("cine.intro", "Make a project to keep shots (saved as a .cine.json file next to the map, never in the map).",
        "Cr\u{e9}ez un projet pour garder des plans (enregistr\u{e9} dans un fichier .cine.json \u{e0} c\u{f4}t\u{e9} de la carte, jamais dans la carte)."),
    ("cine.new_project", "New project", "Nouveau projet"),
    ("cine.save", "Save", "Enregistrer"),
    ("cine.reload", "Reload", "Recharger"),
    ("cine.layer", "Show paths in the views", "Afficher les trajectoires dans les vues"),
    ("cine.unsaved", "not saved yet", "pas encore enregistr\u{e9}"),
    ("cine.save_where", "Save the map first: the project goes next to it", "Enregistrez d'abord la carte : le projet est plac\u{e9} \u{e0} c\u{f4}t\u{e9}"),
    ("cine.saved", "Saved {0}", "{0} enregistr\u{e9}"),
    ("cine.shots", "Shots", "Plans"),
    ("cine.new_shot", "New shot at the camera", "Nouveau plan \u{e0} la cam\u{e9}ra"),
    ("cine.shot_row", "{0}  ({1}, {2} s, {3} keys)", "{0}  ({1}, {2} s, {3} cl\u{e9}s)"),
    ("cine.name", "Name", "Nom"),
    ("cine.interpolation", "Interpolation", "Interpolation"),
    ("cine.fov", "FOV", "Champ"),
    ("cine.aspect", "Aspect", "Format"),
    ("cine.ease", "Ease in / out", "Acc\u{e9}l\u{e9}ration / d\u{e9}c\u{e9}l\u{e9}ration"),
    ("cine.keyframes", "Keyframes", "Images cl\u{e9}s"),
    ("cine.add_key", "Add at the camera", "Ajouter \u{e0} la cam\u{e9}ra"),
    ("cine.key_to_camera", "Set to the camera", "Placer \u{e0} la cam\u{e9}ra"),
    ("cine.delete_key", "Delete", "Supprimer"),
    ("cine.time", "Time", "Temps"),
    ("cine.position", "Position", "Position"),
    ("cine.pitch_yaw_roll", "Pitch, yaw, roll", "Tangage, lacet, roulis"),
    ("cine.play", "Play", "Lecture"),
    ("cine.pause", "Pause", "Pause"),
    ("cine.drive_camera", "Move the 3D view with the shot", "D\u{e9}placer la vue 3D avec le plan"),
    ("cine.render_shot", "Render shot", "Rendre le plan"),
    ("cine.render_all", "Render all shots", "Rendre tous les plans"),
    ("cine.cancel", "Cancel", "Annuler"),
    ("cine.undone", "Undone: {0}", "Annul\u{e9} : {0}"),
    ("cine.redone", "Redone: {0}", "R\u{e9}tabli : {0}"),
    ("cine.ws_exit", "Leave the workspace", "Quitter l'espace de travail"),
    ("cine.ws_exit_tip", "Back to the normal editor layout (Ctrl+Alt+K)", "Retour \u{e0} la disposition normale de l'\u{e9}diteur (Ctrl+Alt+K)"),
    ("cine.ws_no_shot", "No shot selected: make one in the shot library", "Aucun plan s\u{e9}lectionn\u{e9} : cr\u{e9}ez-en un dans la biblioth\u{e8}que"),
    ("cine.loop", "Loop", "Boucle"),
    ("cine.undo", "Undo", "Annuler"),
    ("cine.redo", "Redo", "R\u{e9}tablir"),
    ("cine.snap", "Snap", "Magn\u{e9}tisme"),
    ("cine.guides", "Safe frames", "Cadres de s\u{e9}curit\u{e9}"),
    ("cine.preview_mb", "Motion blur in preview", "Flou de mouvement dans l'aper\u{e7}u"),
    ("cine.music_on", "Play music", "Jouer la musique"),
    ("cine.new_from_preset", "New from preset", "Nouveau depuis un pr\u{e9}r\u{e9}glage"),
    ("cine.new_from_preset_tip", "A shot from the preset, placed at the editor's 3D camera", "Un plan du pr\u{e9}r\u{e9}glage, plac\u{e9} \u{e0} la cam\u{e9}ra 3D de l'\u{e9}diteur"),
    ("cine.take_count", "{0} takes", "{0} prises"),
    ("cine.move_up", "Earlier in the sequence", "Plus t\u{f4}t dans la s\u{e9}quence"),
    ("cine.move_down", "Later in the sequence", "Plus tard dans la s\u{e9}quence"),
    ("cine.rename", "Rename", "Renommer"),
    ("cine.duplicate", "Duplicate", "Dupliquer"),
    ("cine.delete_shot", "Delete the shot", "Supprimer le plan"),
    ("cine.no_takes", "No takes yet: render the shot", "Pas encore de prise : rendez le plan"),
    ("cine.select_take", "Use this take in the sequence", "Utiliser cette prise dans la s\u{e9}quence"),
    ("cine.take_notes", "Notes", "Notes"),
    ("cine.path_top", "Top view", "Vue de dessus"),
    ("cine.path_side", "Side view", "Vue de c\u{f4}t\u{e9}"),
    ("cine.path_hint", "Drag keys (white) and Bezier tangents (blue)", "Glissez les cl\u{e9}s (blanc) et les tangentes B\u{e9}zier (bleu)"),
    ("cine.inspector", "Camera", "Cam\u{e9}ra"),
    ("cine.motion", "Motion", "Mouvement"),
    ("cine.timing", "Timing", "Minutage"),
    ("cine.rotation_interp", "Rotation", "Rotation"),
    ("cine.handheld", "Handheld", "Cam\u{e9}ra \u{e0} l'\u{e9}paule"),
    ("cine.lens", "Lens", "Objectif"),
    ("cine.focal", "Focal length", "Focale"),
    ("cine.near", "Near clip", "Plan proche"),
    ("cine.dof", "Depth of field", "Profondeur de champ"),
    ("cine.dof_on", "Depth of field", "Profondeur de champ"),
    ("cine.aperture", "Aperture", "Ouverture"),
    ("cine.focus", "Focus", "Mise au point"),
    ("cine.autofocus", "Autofocus on the target", "Autofocus sur la cible"),
    ("cine.dof_quality", "Quality", "Qualit\u{e9}"),
    ("cine.max_blur", "Largest blur", "Flou maximal"),
    ("cine.focus_key", "Key focus here", "Cl\u{e9} de mise au point ici"),
    ("cine.focus_key_tip", "Keys the focus distance at the playhead (focus pulls are keys on the Focus track)", "Pose la distance de mise au point \u{e0} la t\u{ea}te de lecture (les bascules de point sont des cl\u{e9}s de la piste Mise au point)"),
    ("cine.motion_blur", "Motion blur", "Flou de mouvement"),
    ("cine.motion_blur_on", "Motion blur", "Flou de mouvement"),
    ("cine.shutter", "Shutter angle", "Angle d'obturation"),
    ("cine.samples", "Sub-frames", "Sous-images"),
    ("cine.keyframe", "Keyframe", "Image cl\u{e9}"),
    ("cine.select_a_key", "Select a keyframe on the timeline or in the path view", "S\u{e9}lectionnez une image cl\u{e9} dans la chronologie ou la vue de trajectoire"),
    ("cine.look_here", "Look at the editor camera", "Viser la cam\u{e9}ra de l'\u{e9}diteur"),
    ("cine.look_here_tip", "This key aims at the 3D camera's position", "Cette cl\u{e9} vise la position de la cam\u{e9}ra 3D"),
    ("cine.pitch_yaw", "Pitch, yaw", "Tangage, lacet"),
    ("cine.roll", "Roll", "Roulis"),
    ("cine.look_targets", "Look targets", "Cibles de vis\u{e9}e"),
    ("cine.add_look", "Add a target at the editor camera", "Ajouter une cible \u{e0} la cam\u{e9}ra de l'\u{e9}diteur"),
    ("cine.add_look_tip", "From the playhead the camera turns to the 3D camera's position", "Depuis la t\u{ea}te de lecture la cam\u{e9}ra se tourne vers la position de la cam\u{e9}ra 3D"),
    ("cine.environment", "Environment", "Environnement"),
    ("cine.env_intro", "Keys on the cinematic clock: wind, water and fog for this shot only (the map is not changed).", "Cl\u{e9}s sur l'horloge cin\u{e9}matique : vent, eau et brouillard pour ce plan seulement (la carte n'est pas modifi\u{e9}e)."),
    ("cine.wind_strength", "Wind strength", "Force du vent"),
    ("cine.wind_speed", "Wind speed", "Vitesse du vent"),
    ("cine.wind_dir", "Wind direction", "Direction du vent"),
    ("cine.water_speed", "Water speed", "Vitesse de l'eau"),
    ("cine.fog_density", "Fog density", "Densit\u{e9} du brouillard"),
    ("cine.fog_color", "Fog colour", "Couleur du brouillard"),
    ("cine.add_env", "Add an environment key at the playhead", "Ajouter une cl\u{e9} d'environnement \u{e0} la t\u{ea}te de lecture"),
    ("cine.collisions", "Path collisions", "Collisions de la trajectoire"),
    ("cine.collisions_intro", "Props are tested by their model triangles, so paths can pass through gaps in foliage.", "Les props sont test\u{e9}s par leurs triangles, la trajectoire peut passer entre les feuillages."),
    ("cine.check_path", "Check the path", "V\u{e9}rifier la trajectoire"),
    ("cine.nudge", "Nudge out of collisions", "\u{c9}carter des collisions"),
    ("cine.nudge_tip", "Moves keyframes until the path keeps 16 units from surfaces", "D\u{e9}place les cl\u{e9}s jusqu'\u{e0} ce que la trajectoire reste \u{e0} 16 unit\u{e9}s des surfaces"),
    ("cine.nudged", "{0} keys moved, {1} spots still close", "{0} cl\u{e9}s d\u{e9}plac\u{e9}es, {1} points encore proches"),
    ("cine.check_result", "{0} collisions, {1} spots too close", "{0} collisions, {1} points trop proches"),
    ("cine.timeline", "Timeline", "Chronologie"),
    ("cine.fit", "Fit", "Ajuster"),
    ("cine.add_key_here", "Add key", "Ajouter une cl\u{e9}"),
    ("cine.add_key_here_tip", "A keyframe on the path at the playhead (K)", "Une image cl\u{e9} sur la trajectoire \u{e0} la t\u{ea}te de lecture (K)"),
    ("cine.delete_keys", "Delete keys", "Supprimer les cl\u{e9}s"),
    ("cine.add_marker", "Add marker", "Ajouter un marqueur"),
    ("cine.fit_cuts", "Cuts to markers", "Coupes sur les marqueurs"),
    ("cine.fit_cuts_tip", "Retimes the shots so each cut lands on the nearest music marker", "Reminute les plans pour que chaque coupe tombe sur le marqueur le plus proche"),
    ("cine.cuts_fitted", "{0} cuts moved to markers", "{0} coupes d\u{e9}plac\u{e9}es sur les marqueurs"),
    ("cine.sequence", "Sequence", "S\u{e9}quence"),
    ("cine.track_position", "Position", "Position"),
    ("cine.track_rotation", "Rotation", "Rotation"),
    ("cine.track_fov", "FOV", "Champ"),
    ("cine.track_focus", "Focus", "Mise au point"),
    ("cine.track_environment", "Environment", "Environnement"),
    ("cine.track_music", "Music", "Musique"),
    ("cine.no_music", "No music: import one (cinematic_import_audio)", "Pas de musique : importez-en une (cinematic_import_audio)"),
    ("cine.render_queue", "Render queue", "File de rendu"),
    ("cine.render_each", "Render every shot", "Rendre chaque plan"),
    ("cine.render_each_tip", "One take per shot, in sequence order", "Une prise par plan, dans l'ordre de la s\u{e9}quence"),
    ("cine.export_sequence", "Export sequence", "Exporter la s\u{e9}quence"),
    ("cine.export_sequence_tip", "The selected takes in order with the music, to final/sequence.mp4 (needs ffmpeg)", "Les prises choisies dans l'ordre avec la musique, vers final/sequence.mp4 (ffmpeg requis)"),
    ("cine.storyboard", "Storyboard", "Storyboard"),
    ("cine.manifest", "Export manifest", "Exporter le manifeste"),
    ("cine.written", "Wrote {0}", "{0} \u{e9}crit"),
    ("cine.export_ingame", "Export to game", "Exporter vers le jeu"),
    ("cine.export_ingame_tip", "Writes a cfg, a map instance and a camera file so the real game records the shots (writes ingame/RUN-PLAN.md; never starts the game)", "\u{c9}crit un cfg, une instance de carte et un fichier cam\u{e9}ra pour que le vrai jeu enregistre les plans (\u{e9}crit ingame/RUN-PLAN.md ; ne lance jamais le jeu)"),
    ("cine.import_ingame", "Import game take", "Importer la prise du jeu"),
    ("cine.import_ingame_tip", "Adds the game's recording (ingame/recorded) as one take per shot", "Ajoute l'enregistrement du jeu (ingame/recorded) comme une prise par plan"),
    ("cine.imported_ingame", "{0} in-game takes imported", "{0} prises du jeu import\u{e9}es"),
    ("cine.save_first", "Save the project first", "Enregistrez d'abord le projet"),
    ("cine.resume", "Resume", "Reprendre"),
    ("cine.open_output", "Open the take folder", "Ouvrir le dossier de la prise"),
];


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_clean() {
        let p = hp_app::i18n::lint_table(TR);
        assert!(p.is_empty(), "{p:#?}");
    }

    #[test]
    fn panel_project_and_keys() {
        let mut s = hp_app::testing::test_state();
        show_panel(&mut s, Some(true));
        assert!(s.runtime.cine.show_panel && s.runtime.cine.layer);
        new_project(&mut s, Some("demo"));
        assert_eq!(s.runtime.cine.project.as_ref().unwrap().name, "demo");
        let k = key_from_camera(&s, 1.0);
        assert_eq!(k.position, s.cameras.cam3d.pos);
        show_panel(&mut s, None);
        assert!(!s.runtime.cine.show_panel);
    }
}
