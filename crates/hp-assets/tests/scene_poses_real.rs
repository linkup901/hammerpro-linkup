//! CSEET Sequence Preview on the content of a real game, read only:
//! `CSEET_SEQ_GAME=<mod folder> [CSEET_SEQ_MODEL=models/...mdl] [CSEET_SEQ_ATTACH=zipline] [CSEET_SEQ_OUT=<folder>]
//! cargo test -p hp-assets --test scene_poses_real -- --ignored --nocapture`. Prints the animation facts of the model
//! and renders two of them mid-walk, the first with a searchlight on its attachment.
mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{DMat4, DVec3};
use hp_app::AssetsApi;
use hp_app::state::{Gfx, SceneOptions, ScenePlay};
use hp_assets::AssetManager;
use hp_editor::Document;
use hp_render::{Overlay, RenderMode, ViewKind, ViewParams};
use hp_seq::actor::{ActorPose, AnimSource};

fn gfx() -> Option<Gfx> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .ok()?;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let egui_renderer = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());
    Some(Gfx::new(&egui_wgpu::RenderState {
        adapter,
        available_adapters: Vec::new(),
        instance,
        device,
        queue,
        target_format: format,
        renderer: Arc::new(egui::mutex::RwLock::new(egui_renderer)),
    }))
}

fn block(id: u32, lo: DVec3, hi: DVec3, material: &str) -> hp_vmf::Solid {
    let p = DVec3::new;
    let (x, y, z) = ((DVec3::X, DVec3::NEG_Y), (DVec3::Y, DVec3::NEG_Z), (DVec3::X, DVec3::NEG_Z));
    let faces = [
        ([p(lo.x, hi.y, hi.z), p(hi.x, hi.y, hi.z), p(hi.x, lo.y, hi.z)], x),
        ([p(lo.x, lo.y, lo.z), p(hi.x, lo.y, lo.z), p(hi.x, hi.y, lo.z)], x),
        ([p(lo.x, hi.y, hi.z), p(lo.x, lo.y, hi.z), p(lo.x, lo.y, lo.z)], y),
        ([p(hi.x, hi.y, lo.z), p(hi.x, lo.y, lo.z), p(hi.x, lo.y, hi.z)], y),
        ([p(hi.x, hi.y, hi.z), p(lo.x, hi.y, hi.z), p(lo.x, hi.y, lo.z)], z),
        ([p(hi.x, lo.y, lo.z), p(lo.x, lo.y, lo.z), p(lo.x, lo.y, hi.z)], z),
    ];
    let side = |(k, (plane, (u, v))): (usize, &([DVec3; 3], (DVec3, DVec3)))| hp_vmf::Side {
        id: id * 10 + k as u32,
        plane: *plane,
        material: material.to_owned(),
        uaxis: hp_vmf::TexAxis { axis: *u, shift: 0.0, scale: 0.25 },
        vaxis: hp_vmf::TexAxis { axis: *v, shift: 0.0, scale: 0.25 },
        ..Default::default()
    };
    hp_vmf::Solid { id, sides: faces.iter().enumerate().map(side).collect(), ..Default::default() }
}

fn facts(source: &dyn AnimSource, all: &hp_assets::AnimFacts, model: &str, attachment: &str) {
    eprintln!("== {model}: {} sequences, idle {:?}", all.sequences(model).len(), source.idle(model));
    eprintln!("attachments: {:?}", all.attachments(model));
    for run in [false, true] {
        let gait = source.gait(model, run);
        let clip = gait.as_ref().and_then(|g| source.clip(model, &g.sequence));
        eprintln!("{}: {gait:?} {clip:?}", if run { "run" } else { "walk" });
        for cycle in [0.0, 0.5] {
            let at = gait.as_ref().and_then(|g| source.attachment(model, &g.sequence, cycle, attachment));
            eprintln!(
                "  {attachment} at {cycle}: {:?} forward {:?}",
                at.map(|m| m.w_axis.truncate()),
                at.map(|m| m.x_axis.truncate())
            );
        }
    }
    for name in all.sequences(model) {
        let Some(clip) = source.clip(model, &name).filter(|c| !c.movement.is_empty()) else { continue };
        let last = clip.movement.last().copied().unwrap_or_default();
        eprintln!(
            "  moves: {name}: {:.3} s, looping {}, {} points, ends at {:.2} {:.2} {:.2} yaw {:.1}",
            clip.seconds,
            clip.looping,
            clip.movement.len(),
            last.1.x,
            last.1.y,
            last.1.z,
            last.2
        );
    }
}

#[test]
#[ignore = "needs CSEET_SEQ_GAME and its content"]
fn scene_poses_on_real_content() {
    let Some(game) = std::env::var_os("CSEET_SEQ_GAME") else { return };
    let model = std::env::var("CSEET_SEQ_MODEL").unwrap_or_else(|_| "models/combine_super_soldier.mdl".into());
    let attachment = std::env::var("CSEET_SEQ_ATTACH").unwrap_or_else(|_| "zipline".into());
    hp_app::register_translations();
    hp_assets::register_translations();
    let mut settings = hp_app::settings::Settings::default();
    settings.game.game = "hl2".into();
    settings.game.game_dirs.insert("hl2".into(), game.into());
    let mut am = AssetManager::new(&settings);
    assert!(am.wait_until_mounted(Duration::from_secs(120)), "mount timed out");
    eprintln!("{:?}", am.status());
    let source = am.anim_source().expect("mounted");
    let fs = am.fs().expect("mounted").clone();
    let start = Instant::now();
    let walk = source.gait(&model, false).expect("a walk");
    eprintln!("first question {:?}", start.elapsed());
    let start = Instant::now();
    for i in 0..1000 {
        source.attachment(&model, &walk.sequence, i as f32 / 1000.0, &attachment);
    }
    eprintln!("1000 attachment questions {:?}", start.elapsed());
    facts(&*source, &hp_assets::AnimFacts::new(move |p| fs.read(p)), &model, &attachment);

    let Some(out) = std::env::var_os("CSEET_SEQ_OUT").map(std::path::PathBuf::from) else { return };
    let mut gfx = gfx().expect("a GPU");
    let mut map = hp_vmf::Map::new_empty();
    let (lo, hi) = (DVec3::new(-400.0, -260.0, -16.0), DVec3::new(160.0, 260.0, 0.0));
    map.world.solids.push(block(1, lo, hi, "concrete/concretefloor001a"));
    let wall = |a: DVec3, b: DVec3, id| block(id, a, b, "concrete/concretewall001a");
    map.world.solids.push(wall(DVec3::new(-400.0, -276.0, -16.0), DVec3::new(176.0, -260.0, 200.0), 2));
    map.world.solids.push(wall(DVec3::new(160.0, -260.0, -16.0), DVec3::new(176.0, 260.0, 200.0), 3));
    let mut doc = Document::from_map(map);
    let mut add = |class: &str, at: DVec3, keys: &[(&str, &str)]| {
        let keys: Vec<(String, String)> = keys.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        doc.create_point_entity(class, at, &keys).expect("create")
    };
    let far = DVec3::new(0.0, 4000.0, 0.0);
    let soldiers = [(); 2].map(|()| add("npc_combine_s", far, &[("model", &model)]));
    let keys = [("lightfov", "50"), ("farz", "900"), ("lightcolor", "255 240 200 255"), ("lightstrength", "4")];
    let lamp = add("env_projectedtexture", far, &keys);
    add("light", DVec3::new(-200.0, 0.0, 190.0), &[("_light", "200 215 255 60")]);

    let mut play = ScenePlay::default();
    let mut poses = Vec::new();
    for (entity, y, cycle) in [(soldiers[0], 20.0, 0.1f32), (soldiers[1], 130.0, 0.6)] {
        poses.push(ActorPose {
            entity,
            origin: DVec3::new(0.0, y, 0.0),
            angles: DVec3::new(0.0, -90.0, 0.0),
            sequence: Some(walk.sequence.clone()),
            cycle,
            visible: true,
        });
    }
    let body = DMat4::from_translation(poses[0].origin) * DMat4::from_rotation_z((-90.0f64).to_radians());
    let hand = body * source.attachment(&model, &walk.sequence, poses[0].cycle, &attachment).expect("the attachment");
    poses.push(ActorPose {
        entity: lamp,
        origin: hand.w_axis.truncate() + DVec3::new(0.0, -14.0, 0.0),
        angles: DVec3::new(0.0, -90.0, 0.0),
        sequence: None,
        cycle: 0.0,
        visible: true,
    });
    play.set(poses);
    let opts = SceneOptions {
        show_models: true,
        show_helpers: false,
        show_tool_textures: true,
        lighting_preview: true,
        model_lods: false,
    };
    let ctx = egui::Context::default();
    let start = Instant::now();
    let mut quiet = 0;
    while quiet < 20 {
        am.begin_frame(&ctx, Some(&mut gfx));
        am.set_scene_poses(&play);
        am.sync_scene(&mut doc, &mut gfx, &opts);
        quiet = if am.busy() || am.models_waiting() > 0 || am.pending_work() > 0 { 0 } else { quiet + 1 };
        assert!(start.elapsed() < Duration::from_secs(90), "still loading");
        std::thread::sleep(Duration::from_millis(5));
    }
    let picture = |gfx: &mut Gfx, name: &str| {
        let eye = DVec3::new(-250.0, 40.0, 64.0);
        let view = ViewParams {
            game_pixel_grid: false,
            size: [1280, 720],
            kind: ViewKind::Perspective {
                eye: eye.as_vec3().to_array(),
                forward: (DVec3::new(0.0, -20.0, 52.0) - eye).normalize().as_vec3().to_array(),
                up: [0.0, 0.0, 1.0],
                fov_y_deg: 50.0,
                near: 4.0,
                far: 9000.0,
            },
            mode: RenderMode::Lit,
            grid: None,
            background: [0.02, 0.03, 0.05],
            selection_color: [0.0; 4],
            show_sprites: false,
            show_models: true,
            msaa: true,
        };
        for _ in 0..4 {
            gfx.renderer.render_view(0, &view, &Overlay::default());
        }
        let (w, h, px) = gfx.renderer.read_view_rgba8(0).expect("read the picture");
        let path = out.join(name);
        image::RgbaImage::from_raw(w, h, px).expect("the size").save(&path).expect("write the picture");
        eprintln!("wrote {}", path.display());
    };
    std::fs::create_dir_all(&out).expect("create the folder");
    picture(&mut gfx, "soldiers_mid_walk.png");

    let start = Instant::now();
    for i in 0..60 {
        let mut next = play.poses.clone();
        for p in &mut next {
            p.origin.y -= 0.5;
            p.cycle = (p.cycle + i as f32 / 60.0) % 1.0;
        }
        play.set(next);
        am.begin_frame(&ctx, Some(&mut gfx));
        am.set_scene_poses(&play);
        am.sync_scene(&mut doc, &mut gfx, &opts);
    }
    eprintln!("60 moving frames of the scene sync (debug build): {:?}", start.elapsed());
    picture(&mut gfx, "soldiers_later.png");
}
