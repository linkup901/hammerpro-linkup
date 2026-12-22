//! Depth readback for cinematic captures (depth of field): a compute pass copies a view's depth buffer
//! (single or multisampled, sample 0) into a storage buffer of f32 that is mapped and returned. The values
//! are reversed-Z NDC depth (1 at the near plane, 0 at the far plane); `hp_cine::dof::linear_depth` turns
//! them into distances along the view axis.

use crate::{RenderError, Renderer};

pub(crate) struct DepthReader {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

const SHADER_SINGLE: &str = "
@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var<storage, read_write> out_buf: array<f32>;
@group(0) @binding(2) var<uniform> dims: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= dims.x || id.y >= dims.y) { return; }
    out_buf[id.y * dims.x + id.x] = textureLoad(depth_tex, vec2<i32>(id.xy), 0);
}
";

const SHADER_MS: &str = "
@group(0) @binding(0) var depth_tex: texture_depth_multisampled_2d;
@group(0) @binding(1) var<storage, read_write> out_buf: array<f32>;
@group(0) @binding(2) var<uniform> dims: vec4<u32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= dims.x || id.y >= dims.y) { return; }
    out_buf[id.y * dims.x + id.x] = textureLoad(depth_tex, vec2<i32>(id.xy), 0);
}
";

fn make(device: &wgpu::Device, multisampled: bool) -> DepthReader {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("hp-render depth read"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("hp-render depth read"),
        source: wgpu::ShaderSource::Wgsl((if multisampled { SHADER_MS } else { SHADER_SINGLE }).into()),
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("hp-render depth read"),
        bind_group_layouts: &[&layout],
        push_constant_ranges: &[],
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("hp-render depth read"),
        layout: Some(&pl),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    DepthReader { layout, pipeline }
}

impl Renderer {
    /// The depth buffer of the last render of `view_id` (row-major, reversed-Z NDC depth: 1 near, 0 far).
    /// Read it right after `render_view`: views of the same size share one depth buffer.
    pub fn read_view_depth(&self, view_id: u32) -> Result<(u32, u32, Vec<f32>), RenderError> {
        let view = self.views.get(&view_id).ok_or(RenderError::UnknownView(view_id))?;
        let [w, h] = view.size;
        let ms = view.samples > 1;
        let mut readers = self.depth_readers.lock().map_err(|_| RenderError::Readback("depth reader lock".into()))?;
        let slot = &mut readers[usize::from(ms)];
        if slot.is_none() {
            *slot = Some(make(&self.device, ms));
        }
        let Some(reader) = slot.as_ref() else { return Err(RenderError::Readback("no depth reader".into())) };
        let bytes = u64::from(w) * u64::from(h) * 4;
        let storage = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hp-render depth out"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hp-render depth readback"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dims = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hp-render depth dims"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut d = [0u8; 16];
        d[0..4].copy_from_slice(&w.to_le_bytes());
        d[4..8].copy_from_slice(&h.to_le_bytes());
        self.queue.write_buffer(&dims, 0, &d);
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hp-render depth read"),
            layout: &reader.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view.depth_view) },
                wgpu::BindGroupEntry { binding: 1, resource: storage.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: dims.as_entire_binding() },
            ],
        });
        let mut enc =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("hp-render depth read") });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("hp-render depth read"), timestamp_writes: None });
            pass.set_pipeline(&reader.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
        enc.copy_buffer_to_buffer(&storage, 0, &readback, 0, bytes);
        self.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| RenderError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| RenderError::Readback(e.to_string()))?
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        let out = {
            let mapped = readback.slice(..).get_mapped_range().map_err(|e| RenderError::Readback(e.to_string()))?;
            mapped.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
        };
        readback.unmap();
        Ok((w, h, out))
    }
}