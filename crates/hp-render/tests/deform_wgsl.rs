//! CSEET Deform mode: the WGSL deform (crates/hp-deform/src/deform.wgsl, used by the model vertex
//! shaders) must match the Rust deform (hp_deform::math) that drives picking, bounds, 2D work and the
//! bake. Runs both on random parameters (scale, taper, twist, bend) and points and compares positions,
//! normals and tangents.

use glam::DVec3;
use hp_deform::math::Prepared;
use hp_deform::{Axis, DeformParams};

const SHADER: &str = r"
struct Case { d0: vec4<f32>, d1: vec4<f32>, d2: vec4<f32>, d3: vec4<f32>, p: vec4<f32>, n: vec4<f32>, t: vec4<f32> };
@group(0) @binding(0) var<storage, read> cases: array<Case>;
@group(0) @binding(1) var<storage, read_write> outs: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= arrayLength(&cases) {
        return;
    }
    let c = cases[i];
    let r = deform_apply(c.d0, c.d1, c.d2, c.d3, c.p.xyz, c.n.xyz, c.t.xyz);
    outs[i * 3u] = vec4<f32>(r.pos, 0.0);
    outs[i * 3u + 1u] = vec4<f32>(r.normal, 0.0);
    outs[i * 3u + 2u] = vec4<f32>(r.tangent, 0.0);
}
";

fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

struct Rng(u64);

impl Rng {
    fn f(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f()
    }
    fn vec(&mut self, r: f64) -> DVec3 {
        DVec3::new(self.range(-r, r), self.range(-r, r), self.range(-r, r))
    }
}

fn params(rng: &mut Rng, i: usize) -> DeformParams {
    let axis = Axis::from_index(i % 3).unwrap();
    let bend_axis = Axis::from_index((i % 3 + 1 + (i / 3) % 2) % 3).unwrap();
    let lo = rng.range(-80.0, 0.0);
    DeformParams {
        axis,
        bend_axis,
        bend_negative: rng.f() < 0.5,
        center: rng.vec(20.0),
        lo,
        hi: lo + rng.range(5.0, 120.0),
        scale: DVec3::new(rng.range(0.5, 2.0), rng.range(0.5, 2.0), rng.range(0.5, 2.0)),
        taper: if i % 4 == 0 { 0.0 } else { rng.range(-0.8, 1.5) },
        bend: match i % 5 {
            0 => 0.0,
            1 => rng.range(-0.01, 0.01),
            _ => rng.range(-270.0, 270.0),
        },
        // Twist on most cases (alone when the bend is 0), all frames and both bend sides.
        twist: match i % 7 {
            0 => 0.0,
            1 => rng.range(-0.01, 0.01),
            _ => rng.range(-540.0, 540.0),
        },
        twist_pivot: if i % 3 == 0 { DVec3::ZERO } else { rng.vec(15.0) },
        ..Default::default()
    }
    .clamped()
}

#[test]
fn wgsl_deform_matches_the_rust_deform_on_random_points() {
    let Some((device, queue)) = gpu() else {
        eprintln!("no GPU adapter: skipped");
        return;
    };
    let mut rng = Rng(0x5eed);
    let mut cases: Vec<[[f32; 4]; 7]> = Vec::new();
    let mut want: Vec<(DVec3, DVec3, DVec3, bool)> = Vec::new();
    for i in 0..4000 {
        let p = params(&mut rng, i / 20);
        let prep = Prepared::new(&p);
        let v = p.center + rng.vec(100.0);
        let n = rng.vec(1.0).normalize();
        let t = n.any_orthonormal_vector();
        let (pos, nn, tt) = prep.apply(v, n, t);
        // Points within a hair of a limit sit on the kink: f32 may pick the other side.
        let a = (v - p.center)[prep.a] * prep.scale.x;
        let near_kink = (a - prep.lo).abs() < 0.05 || (a - prep.hi).abs() < 0.05;
        let g = p.gpu();
        let f = |d: DVec3| [d.x as f32, d.y as f32, d.z as f32, 0.0];
        cases.push([g[0], g[1], g[2], g[3], f(v), f(n), f(t)]);
        want.push((pos, nn, tt, near_kink));
    }
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("deform test"),
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{SHADER}", hp_deform::WGSL).into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("deform test"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    let input: &[u8] = bytemuck::cast_slice(&cases);
    let in_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: input.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&in_buf, 0, input);
    let out_size = (cases.len() * 3 * 16) as u64;
    let out_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: out_size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: out_size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: in_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: out_buf.as_entire_binding() },
        ],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&out_buf, 0, &read, 0, out_size);
    queue.submit([enc.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device
        .poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(30)) })
        .expect("poll");
    let data = read.slice(..).get_mapped_range().expect("mapped range");
    let got: &[[f32; 4]] = bytemuck::cast_slice(&data);
    let v3 = |x: [f32; 4]| DVec3::new(f64::from(x[0]), f64::from(x[1]), f64::from(x[2]));
    let mut worst_pos = 0.0f64;
    let mut worst_dir = 0.0f64;
    let mut checked = 0;
    for (i, (pos, n, t, kink)) in want.iter().enumerate() {
        if *kink {
            continue;
        }
        checked += 1;
        let (gp, gn, gt) = (v3(got[i * 3]), v3(got[i * 3 + 1]), v3(got[i * 3 + 2]));
        let err = (gp - *pos).length() / (1.0 + pos.length());
        worst_pos = worst_pos.max(err);
        worst_dir = worst_dir.max(1.0 - gn.dot(*n)).max(1.0 - gt.dot(*t));
        assert!(err < 2e-5, "case {i}: position {gp} vs {pos} ({err})");
        assert!(gn.dot(*n) > 0.9999, "case {i}: normal {gn} vs {n}");
        assert!(gt.dot(*t) > 0.9999, "case {i}: tangent {gt} vs {t}");
    }
    assert!(checked > 3500);
    eprintln!("deform WGSL vs Rust: {checked} points, worst relative position error {worst_pos:e}, worst 1-cos {worst_dir:e}");
}
