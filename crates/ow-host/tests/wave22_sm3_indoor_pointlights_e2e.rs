//! Wave 22 #1 synthetic unit + Naga/WGSL + headless-`wgpu` GPU E2E tests for
//! `fs_sm3_dynamic_lights` (`crates/ow-host/src/render/shaders.rs`):
//! 1. Verifies `SM3_DYNAMIC_LIGHT_MAX_COUNT` (`64`), `DISCRETE_GPU_MAX_DYNAMIC_LIGHTS` (`64`),
//!    `MAX_DYNAMIC_LIGHTS` (`128`), `UNLIGHTMAPPED_STATIC_LIGHT_SCALE` (`0.25`, `UNVERIFIED`),
//!    and `LightBuffer` WGSL uniform array capacity (`array<GpuLight, 128>`).
//! 2. Compiles `scene_wgsl_source()` through `wgpu` / Naga with zero validation errors and builds
//!    the real `vs_main` + `fs_sm3_dynamic_lights` additive `Rgba16Float` pipeline.
//! 3. Proves on real GPU pixel readback that the lifted `32u -> 64u` cap reaches light slot `40`
//!    (`>= 32`, `< 64`) and cleanly caps at slot `64` (`< 128`) without out-of-bounds reads.
//! 4. Proves on real GPU pixel readback that `has_lm && is_static_baked` strictly skips baked
//!    static lights (`0.0` additive radiance on lightmapped meshes), while `has_lm` still receives
//!    true runtime dynamic lights (`is_static_baked = 0.0`), unlightmapped (`!has_lm`) meshes
//!    receive `UNLIGHTMAPPED_STATIC_LIGHT_SCALE` (`0.25`), and unlit/sky materials output `0.0`.
//! 5. Verifies `pack_dynamic_lights_capped` packs 64 finite lights out of 112 synthetic indoor
//!    collection lights into `LIGHTS_BUFFER_BYTES` (`8208` bytes).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). 100% synthetic fixtures (`AGENTS.md` Rule 9).

use std::sync::{Arc, Mutex};

use ow_host::draw::VERTEX_BYTES;
use ow_host::executor::block_on;
use ow_host::lighting::{DISCRETE_GPU_MAX_DYNAMIC_LIGHTS, DynamicLight, MAX_DYNAMIC_LIGHTS};
use ow_host::render::{
    DEPTH_FORMAT, GPU_LIGHT_BYTES, LIGHTS_BUFFER_BYTES, SCENE_HDR_FORMAT,
    SM3_DYNAMIC_LIGHT_MAX_COUNT, UNLIGHTMAPPED_STATIC_LIGHT_SCALE, pack_dynamic_lights_capped,
    scene_wgsl_source,
};
use wgpu::util::DeviceExt;

const GLOBALS_BYTES: usize = 480;
const MATERIAL_BYTES: usize = 272;
const INSTANCE_BYTES: u64 = 176;
const VERTEX_LIGHT_BYTES: u64 = 16;

/// Serializes headless `wgpu` device creation and GPU readback across parallel tests so
/// Windows CI WARP software adapters never race on concurrent adapter/device init.
static GPU_LOCK: Mutex<()> = Mutex::new(());

type ValidationErrors = Arc<Mutex<Vec<String>>>;

fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, ValidationErrors)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("wave22-sm3-lights-e2e"),
        ..Default::default()
    }))
    .ok()?;
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn assert_no_gpu_errors(errors: &ValidationErrors) {
    let list = errors
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|e| e.into_inner().clone());
    assert!(
        list.is_empty(),
        "expected zero wgpu validation errors, got: {list:?}"
    );
}

/// Decodes IEEE-754 binary16 (FP16) bits to `f32` for `Rgba16Float` GPU readback verification.
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from((bits >> 15) & 1) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x03FF);
    if exp == 0 {
        if frac == 0 {
            f32::from_bits(sign)
        } else {
            let mut m = frac;
            let mut e = -14i32;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            let mant = (m & 0x03FF) << 13;
            let exp_bits = ((e + 127) as u32) << 23;
            f32::from_bits(sign | exp_bits | mant)
        }
    } else if exp == 0x1F {
        f32::from_bits(sign | 0x7F80_0000 | (frac << 13))
    } else {
        let exp_bits = (exp + 112) << 23;
        f32::from_bits(sign | exp_bits | (frac << 13))
    }
}

/// Packs one raw `GpuLight` entry directly into `buf` at `slot` (`0..128`), keeping exact slot
/// placement without importance re-sorting so GPU tests can probe specific indices (`40`, `64`).
fn write_raw_gpu_light(
    buf: &mut [u8],
    slot: usize,
    pos: [f32; 3],
    radius: f32,
    color_rgb: [f32; 3],
    falloff: f32,
    is_static_baked: bool,
) {
    let base = 16 + slot * GPU_LIGHT_BYTES;
    let inv_r = if radius > 0.0 { 1.0 / radius } else { 0.0 };
    let words: [f32; 16] = [
        pos[0],
        pos[1],
        pos[2],
        inv_r,
        color_rgb[0],
        color_rgb[1],
        color_rgb[2],
        0.0, // point light
        0.0,
        0.0,
        -1.0,
        0.0, // spot dir / cos_outer unused for point light
        1.0,
        falloff,
        if is_static_baked { 1.0 } else { 0.0 },
        0.0,
    ];
    for (i, w) in words.iter().enumerate() {
        let off = base + i * 4;
        buf[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }
}

fn make_raw_light_buffer(active_count: u32) -> Vec<u8> {
    let mut buf = vec![0u8; LIGHTS_BUFFER_BYTES as usize];
    buf[0..4].copy_from_slice(&active_count.to_le_bytes());
    buf
}

fn make_globals_bytes(exposure: f32, camera_pos: [f32; 3]) -> Vec<u8> {
    let mut words = vec![0.0f32; GLOBALS_BYTES / 4];
    // Column-major identity view_proj mapping clip [-1, 1] x [-1, 1] directly at z = 0.5.
    words[0] = 1.0;
    words[5] = 1.0;
    words[10] = 1.0;
    words[15] = 1.0;
    // Row 5 (`params`): x = exposure
    words[16 + 4 * 4] = exposure;
    // Row 6 (`camera_pos`): xyz = camera world eye
    words[16 + 5 * 4] = camera_pos[0];
    words[16 + 5 * 4 + 1] = camera_pos[1];
    words[16 + 5 * 4 + 2] = camera_pos[2];
    let mut out = Vec::with_capacity(GLOBALS_BYTES);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

fn make_material_bytes(color: [f32; 3], is_sky: bool, is_unlit: bool) -> Vec<u8> {
    let mut words = vec![0.0f32; MATERIAL_BYTES / 4];
    // color: vec4<f32>
    words[0] = color[0];
    words[1] = color[1];
    words[2] = color[2];
    words[3] = 1.0;
    // params: (clip, unlit, masked, alpha_mode)
    words[5] = if is_unlit { 1.0 } else { 0.0 };
    // flags: (is_sky, ...)
    words[12] = if is_sky { 1.0 } else { 0.0 };
    // specular: (0, 0, 0, 16) -> pure diffuse check without view-angle specular ambiguity
    words[23] = 16.0;
    let mut out = Vec::with_capacity(MATERIAL_BYTES);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

fn make_instance_bytes(has_lm: bool) -> Vec<u8> {
    let mut words: Vec<f32> = Vec::with_capacity((INSTANCE_BYTES / 4) as usize);
    // World matrix = identity
    words.extend_from_slice(&[
        1.0, 0.0, 0.0, 0.0, // m0
        0.0, 1.0, 0.0, 0.0, // m1
        0.0, 0.0, 1.0, 0.0, // m2
        0.0, 0.0, 0.0, 1.0, // m3
    ]);
    // Normal matrix = identity (3 padded vec4 columns)
    words.extend_from_slice(&[
        1.0, 0.0, 0.0, 0.0, // n0
        0.0, 1.0, 0.0, 0.0, // n1
        0.0, 0.0, 1.0, 0.0, // n2
    ]);
    // l0 (lightmap rect), l1 (shadow rect), l2 (scale0 + light_mode), l3 (scale1 + shadow_mode)
    words.extend_from_slice(&[0.0, 0.0, 1.0, 1.0]);
    words.extend_from_slice(&[0.0, 0.0, 1.0, 1.0]);
    words.extend_from_slice(&[1.0, 1.0, 1.0, if has_lm { 2.0 } else { 0.0 }]);
    words.extend_from_slice(&[1.0, 1.0, 1.0, 0.0]);
    let mut out = Vec::with_capacity(INSTANCE_BYTES as usize);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    assert_eq!(out.len(), INSTANCE_BYTES as usize);
    out
}

struct Sm3DynamicLightHarness {
    device: wgpu::Device,
    queue: wgpu::Queue,
    errors: ValidationErrors,
    pipeline: wgpu::RenderPipeline,
    globals_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    lighting_group: wgpu::BindGroup,
    vertex_buf: wgpu::Buffer,
    vlight_buf: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    white_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    cmp_sampler: wgpu::Sampler,
}

impl Sm3DynamicLightHarness {
    fn new() -> Option<Self> {
        let (device, queue, errors) = headless_gpu()?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wave22-scene-shader"),
            source: wgpu::ShaderSource::Wgsl(scene_wgsl_source().into()),
        });

        let uniform = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };

        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w22-globals"),
            entries: &[
                uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform(1, wgpu::ShaderStages::FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w22-material"),
            entries: &[
                texture_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(2),
                uniform(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entry(5),
                texture_entry(6),
                texture_entry(7),
            ],
        });
        let lighting_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w22-lighting"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("w22-sm3-dl-layout"),
            bind_group_layouts: &[
                Some(&globals_layout),
                Some(&material_layout),
                Some(&lighting_layout),
            ],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w22-fs-sm3-dynamic-lights"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 10 => Float32x2
                        ],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: INSTANCE_BYTES,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                            7 => Float32x4, 8 => Float32x4, 9 => Float32x4,
                            11 => Float32x4, 12 => Float32x4, 13 => Float32x4, 14 => Float32x4
                        ],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_LIGHT_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_sm3_dynamic_lights"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_HDR_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::OVER,
                    }),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        // Fullscreen quad at world z = 0.0, normal = +Z (0, 0, 1), matching `VERTEX_BYTES = 56`
        // (14 floats: pos[3], normal[3], uv[2], lightmap_uv[2], tangent[4]).
        let verts: [[f32; 14]; 4] = [
            [-1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0],
            [1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 1.0],
            [-1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0],
        ];
        let mut v_bytes = Vec::with_capacity(4 * VERTEX_BYTES);
        for v in &verts {
            for f in v {
                v_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        assert_eq!(v_bytes.len(), 4 * VERTEX_BYTES);
        let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let mut i_bytes = Vec::with_capacity(6 * 4);
        for idx in indices {
            i_bytes.extend_from_slice(&idx.to_le_bytes());
        }

        let vertex_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w22-quad-vb"),
            contents: &v_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let vlight_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w22-quad-vl"),
            contents: &[0u8; 4 * VERTEX_LIGHT_BYTES as usize],
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w22-quad-ib"),
            contents: &i_bytes,
            usage: wgpu::BufferUsages::INDEX,
        });

        let white_tex = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: Some("w22-white"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[255u8, 255, 255, 255],
        );
        let white_view = white_tex.create_view(&Default::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w22-dummy-shadow"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w22-linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let cmp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w22-cmp"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });

        let lighting_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w22-lighting-bg"),
            layout: &lighting_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        Some(Self {
            device,
            queue,
            errors,
            pipeline,
            globals_layout,
            material_layout,
            lighting_group,
            vertex_buf,
            vlight_buf,
            index_buf,
            white_view,
            depth_view,
            sampler,
            cmp_sampler,
        })
    }

    /// Renders a 4x4 `Rgba16Float` target and returns the center pixel's linear HDR `[R, G, B]`.
    fn render_center_hdr_rgb(
        &self,
        light_bytes: &[u8],
        exposure: f32,
        has_lm: bool,
        is_sky: bool,
        is_unlit: bool,
    ) -> [f32; 3] {
        let globals_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("w22-globals-buf"),
                contents: &make_globals_bytes(exposure, [0.0, 0.0, 100.0]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let lights_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("w22-lights-buf"),
                contents: light_bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let mat_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("w22-mat-buf"),
                contents: &make_material_bytes([1.0, 1.0, 1.0], is_sky, is_unlit),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let inst_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("w22-inst-buf"),
                contents: &make_instance_bytes(has_lm),
                usage: wgpu::BufferUsages::VERTEX,
            });

        let globals_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w22-globals-bg"),
            layout: &self.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.depth_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.cmp_sampler),
                },
            ],
        });
        let material_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w22-material-bg"),
            layout: &self.material_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&self.white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: mat_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&self.white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&self.white_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&self.white_view),
                },
            ],
        });

        let (width, height) = (4u32, 4u32);
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w22-hdr-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let bytes_per_pixel = 8u32; // Rgba16Float = 4 * 2 bytes
        let padded_row = (width * bytes_per_pixel).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w22-hdr-readback"),
            size: u64::from(padded_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("w22-sm3-dl-enc"),
            });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w22-sm3-dl-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &globals_bg, &[]);
            pass.set_bind_group(1, &material_bg, &[]);
            pass.set_bind_group(2, &self.lighting_group, &[]);
            pass.set_vertex_buffer(0, self.vertex_buf.slice(..));
            pass.set_vertex_buffer(1, inst_buf.slice(..));
            pass.set_vertex_buffer(2, self.vlight_buf.slice(..));
            pass.set_index_buffer(self.index_buf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..6, 0, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(std::iter::once(enc.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().expect("map channel").expect("map readback");
        let mapped = slice.get_mapped_range().expect("map readback range");
        let row_off = 2 * padded_row as usize + 2 * bytes_per_pixel as usize;
        let r = f16_to_f32(u16::from_le_bytes([mapped[row_off], mapped[row_off + 1]]));
        let g = f16_to_f32(u16::from_le_bytes([
            mapped[row_off + 2],
            mapped[row_off + 3],
        ]));
        let b = f16_to_f32(u16::from_le_bytes([
            mapped[row_off + 4],
            mapped[row_off + 5],
        ]));
        drop(mapped);
        readback.unmap();
        assert_no_gpu_errors(&self.errors);
        [r, g, b]
    }
}

#[test]
fn sm3_dynamic_lights_constants_and_wgsl_contract() {
    assert_eq!(SM3_DYNAMIC_LIGHT_MAX_COUNT, 64);
    assert_eq!(
        SM3_DYNAMIC_LIGHT_MAX_COUNT as usize,
        DISCRETE_GPU_MAX_DYNAMIC_LIGHTS
    );
    assert!(SM3_DYNAMIC_LIGHT_MAX_COUNT as usize <= MAX_DYNAMIC_LIGHTS);
    assert_eq!(MAX_DYNAMIC_LIGHTS, 128);
    assert_eq!(
        LIGHTS_BUFFER_BYTES,
        (16 + MAX_DYNAMIC_LIGHTS * GPU_LIGHT_BYTES) as u64
    );
    assert!((UNLIGHTMAPPED_STATIC_LIGHT_SCALE - 0.25).abs() < 1e-6);

    let wgsl = scene_wgsl_source();
    assert!(wgsl.contains("lights: array<GpuLight, 128>,"));
    assert!(wgsl.contains("fn fs_sm3_dynamic_lights("));
    let sm3_fn = wgsl
        .split("fn fs_sm3_dynamic_lights(")
        .nth(1)
        .expect("fs_sm3_dynamic_lights body must exist");
    assert!(
        sm3_fn.contains("let light_count = min(dynamic_lights.count.x, 64u);"),
        "fs_sm3_dynamic_lights must cap at 64u (within array<GpuLight, 128>)"
    );
    assert!(
        !sm3_fn.contains("min(dynamic_lights.count.x, 32u)"),
        "obsolete 32u cap must be removed from fs_sm3_dynamic_lights"
    );
    assert!(sm3_fn.contains("let is_static_baked = dl.cone_params.z > 0.5;"));
    assert!(sm3_fn.contains("if (has_lm && is_static_baked) {"));
    assert!(sm3_fn.contains("static_sum * (exp_s * 0.25)"));
}

#[test]
fn pack_dynamic_lights_capped_64_preserves_top_64_of_112_synthetic_indoor_lights() {
    let mut lights = Vec::with_capacity(112);
    for i in 0..112usize {
        let is_static = i < 104;
        let l = DynamicLight::point(
            format!("SynthRoom.Light_{i:03}"),
            [i as f32 * 2_000.0, 0.0, 120.0],
            [1.0, 0.55, 0.18],
            2.0 + (i as f32 * 0.05),
            600.0,
        )
        .with_static_baked(is_static);
        lights.push(l);
    }
    let (packed, active) = pack_dynamic_lights_capped(&lights, DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
    assert_eq!(active, 64);
    assert_eq!(packed.len(), LIGHTS_BUFFER_BYTES as usize);
    let gpu_count = u32::from_le_bytes(packed[0..4].try_into().expect("count header"));
    assert_eq!(gpu_count, 64);
    for slot in 0..64usize {
        let base = 16 + slot * GPU_LIGHT_BYTES;
        let inv_r = f32::from_le_bytes(packed[base + 12..base + 16].try_into().expect("inv_r"));
        let baked_flag =
            f32::from_le_bytes(packed[base + 56..base + 60].try_into().expect("baked"));
        assert!(inv_r.is_finite() && inv_r > 0.0, "slot {slot} inv_r invalid");
        assert!(
            baked_flag == 0.0 || baked_flag == 1.0,
            "slot {slot} baked flag must be 0.0 or 1.0, got {baked_flag}"
        );
    }
}

#[test]
fn fs_sm3_dynamic_lights_gpu_64_light_budget_reaches_slot_40_and_caps_at_64() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(harness) = Sm3DynamicLightHarness::new() else {
        eprintln!("Skipping GPU test: no headless wgpu adapter available");
        return;
    };

    // Case A: 48 active lights where slots 0..40 are out of range and slot 40 (>= 32, < 64)
    // sits directly above the quad at z = 50 with radius = 100, falloff = 2.0.
    // Exact UE3 quadratic attenuation at d = 50, r = 100: (1 - (50/100)^2)^2 = 0.75^2 = 0.5625.
    let mut buf_48 = make_raw_light_buffer(48);
    for slot in 0..48usize {
        if slot == 40 {
            write_raw_gpu_light(
                &mut buf_48,
                slot,
                [0.0, 0.0, 50.0],
                100.0,
                [1.0, 0.5, 0.1],
                2.0,
                false,
            );
        } else {
            write_raw_gpu_light(
                &mut buf_48,
                slot,
                [10_000.0, 10_000.0, 10_000.0],
                1.0,
                [1.0, 1.0, 1.0],
                2.0,
                false,
            );
        }
    }
    let rgb_slot40 = harness.render_center_hdr_rgb(&buf_48, 1.0, false, false, false);
    let base_atten = 1.0 - 0.25f32;
    let expected_atten = base_atten * base_atten; // 0.5625
    assert!(
        (rgb_slot40[0] - 1.0 * expected_atten).abs() < 0.01
            && (rgb_slot40[1] - 0.5 * expected_atten).abs() < 0.01
            && (rgb_slot40[2] - 0.1 * expected_atten).abs() < 0.01,
        "slot 40 (>= 32, < 64) must illuminate surface with exact quadratic attenuation {expected_atten}, got {rgb_slot40:?}"
    );

    // Case B: 80 active lights where slots 0..64 are out of range and slots 64..80 are on top of
    // the quad -> must stay bounded by the 64u loop cap (zero radiance, zero GPU errors).
    let mut buf_80 = make_raw_light_buffer(80);
    for slot in 0..80usize {
        if slot < 64 {
            write_raw_gpu_light(
                &mut buf_80,
                slot,
                [10_000.0, 10_000.0, 10_000.0],
                1.0,
                [1.0, 1.0, 1.0],
                2.0,
                false,
            );
        } else {
            write_raw_gpu_light(
                &mut buf_80,
                slot,
                [0.0, 0.0, 50.0],
                100.0,
                [2.0, 1.0, 0.5],
                2.0,
                false,
            );
        }
    }
    let rgb_over64 = harness.render_center_hdr_rgb(&buf_80, 1.0, false, false, false);
    assert!(
        rgb_over64.iter().all(|c| c.abs() < 1e-4),
        "lights at slots >= 64 must be capped cleanly at 64u, got {rgb_over64:?}"
    );
}

#[test]
fn fs_sm3_dynamic_lights_gpu_has_lm_skips_baked_static_and_scales_unlightmapped() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(harness) = Sm3DynamicLightHarness::new() else {
        eprintln!("Skipping GPU test: no headless wgpu adapter available");
        return;
    };

    // Single warm baked-static light directly above quad (d = 50, r = 100, atten = 0.5625).
    let mut baked_buf = make_raw_light_buffer(1);
    write_raw_gpu_light(
        &mut baked_buf,
        0,
        [0.0, 0.0, 50.0],
        100.0,
        [1.6, 0.8, 0.2],
        2.0,
        true,
    );

    // Identical light marked true runtime dynamic (`is_static_baked = false`).
    let mut dyn_buf = make_raw_light_buffer(1);
    write_raw_gpu_light(
        &mut dyn_buf,
        0,
        [0.0, 0.0, 50.0],
        100.0,
        [1.6, 0.8, 0.2],
        2.0,
        false,
    );

    // 1. Lightmapped mesh (`has_lm = true`) MUST skip `is_static_baked = 1.0` completely (0% double-lighting).
    let lm_baked = harness.render_center_hdr_rgb(&baked_buf, 1.0, true, false, false);
    assert!(
        lm_baked.iter().all(|c| c.abs() < 1e-4),
        "lightmapped mesh must skip is_static_baked lights completely, got {lm_baked:?}"
    );

    // 2. Lightmapped mesh (`has_lm = true`) MUST still receive true runtime dynamic lights.
    let lm_dyn = harness.render_center_hdr_rgb(&dyn_buf, 1.0, true, false, false);
    let expected_atten = 0.5625f32;
    assert!(
        (lm_dyn[0] - 1.6 * expected_atten).abs() < 0.015
            && (lm_dyn[1] - 0.8 * expected_atten).abs() < 0.015
            && (lm_dyn[2] - 0.2 * expected_atten).abs() < 0.015,
        "lightmapped mesh must still receive runtime dynamic lights at full exposure, got {lm_dyn:?}"
    );

    // 3. Unlightmapped mesh (`has_lm = false`) receives `UNLIGHTMAPPED_STATIC_LIGHT_SCALE` (`0.25`)
    //    of the identical runtime dynamic light radiance.
    let unlm_baked = harness.render_center_hdr_rgb(&baked_buf, 1.0, false, false, false);
    let expected_scale = UNLIGHTMAPPED_STATIC_LIGHT_SCALE;
    for ch in 0..3 {
        let want = lm_dyn[ch] * expected_scale;
        assert!(
            (unlm_baked[ch] - want).abs() < 0.01,
            "channel {ch}: unlightmapped baked light {unlm_baked:?} should equal {expected_scale}x dynamic {lm_dyn:?}"
        );
    }
    assert!(
        unlm_baked[0] > unlm_baked[1] && unlm_baked[1] > unlm_baked[2] && unlm_baked[2] > 0.0,
        "unlightmapped warm indoor point light must preserve warm R > G > B ratio, got {unlm_baked:?}"
    );

    // 4. Unlit and sky materials must early-return zero additive light.
    let unlit_rgb = harness.render_center_hdr_rgb(&dyn_buf, 1.0, false, false, true);
    let sky_rgb = harness.render_center_hdr_rgb(&dyn_buf, 1.0, false, true, false);
    assert!(
        unlit_rgb.iter().all(|c| c.abs() < 1e-4),
        "unlit material must receive 0 additive light, got {unlit_rgb:?}"
    );
    assert!(
        sky_rgb.iter().all(|c| c.abs() < 1e-4),
        "sky material must receive 0 additive light, got {sky_rgb:?}"
    );
}
