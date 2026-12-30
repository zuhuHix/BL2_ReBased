//! Wave 9B #1 end-to-end headless GPU + unit verification for:
//! - Live world animation time (`SceneRenderer::set_world_time_sec`) driving `globals.celestial_b.z`
//!   (`Mat_SkyTimeOfDay_Master`, `Master_ArauraBorealis`) and compiled SM3 material `Time` uniforms
//!   monotonically while clamping NaN/Inf/negative inputs cleanly and wrapping gracefully at
//!   `WORLD_TIME_WRAP_SECS` without `f32` precision collapse (keeping default `0.0` deterministic
//!   when unset),
//! - Suppressing outdoor cobalt-blue `sky_hemi_lm` on `sun_occluded` lightmapped fallback static
//!   meshes (`UNVERIFIED` indoor sky occlusion fallback), and
//! - Linear directional shadow penumbra `mix(1.0, rt_shadow, shadow_strength)` (matching UE3
//!   `LightAttenuationTexture` semantics instead of squared `rt_shadow * rt_shadow`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic geometry & headless GPU only.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::postprocess::InventoryBackdropParams;
use ow_host::render::{
    DEPTH_FORMAT, FogParams, Lighting, ScenePassHooks, SceneRenderer, WORLD_TIME_WRAP_SECS,
    sanitize_world_time_sec,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sm3_runtime::{Sm3BatchUniforms, pack_sm3_constants, sm3_constants_layout};
use ow_host::sm3_wgsl::{
    SM3_END_TOKEN, SM3_PS_VERSION, Sm3ParamBinding, Sm3ParamRegSet, Sm3UniformExpr,
    Sm3UniformExpressionSet, compile_sm3_to_wgsl,
};
use wgpu::util::DeviceExt;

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
    let mut required_features = wgpu::Features::empty();
    if adapter
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features,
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
        "expected zero wgpu validation/uncaptured errors, got: {list:?}"
    );
}

fn empty_draw_plan() -> DrawPlan {
    let scene = Scene::empty("SynthWave9B_P", SceneAssets::new(PathBuf::new()));
    DrawPlan::build(&scene)
}

fn build_synthetic_time_ps_bytecode() -> Vec<u8> {
    let op = |code: u16, len: usize| u32::from(code) | ((len as u32) << 24);
    let reg = |ty: u8, num: u16| {
        0x8000_0000
            | (u32::from(ty & 7) << 28)
            | (u32::from((ty >> 3) & 3) << 11)
            | u32::from(num & 0x7FF)
    };
    let dst = |ty: u8, num: u16, mask: u8| reg(ty, num) | (u32::from(mask & 0xF) << 16);
    let src = |ty: u8, num: u16| reg(ty, num) | (0xE4 << 16);

    let words: Vec<u32> = vec![
        SM3_PS_VERSION,
        // mov oC0, c0
        op(1, 2),
        dst(8, 0, 0xF),
        src(2, 0),
        SM3_END_TOKEN,
    ];
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes
}

fn encode_one_frame(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut SceneRenderer,
    size: (u32, u32),
    vp: &Mat4,
    eye: [f32; 3],
) {
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9b dummy target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave9b dummy enc"),
    });
    renderer.encode_with_hooks(
        device,
        queue,
        &mut encoder,
        &view,
        size,
        vp,
        eye,
        InventoryBackdropParams::disabled(),
        ScenePassHooks::default(),
    );
    queue.submit([encoder.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
}

/// Reusable headless GPU harness compiling the exact unmodified production scene WGSL
/// (`SceneRenderer::default_scene_shader_wgsl()`) against a synthetic facing quad and controlled
/// 2x2 split depth shadow map (`0.1` left, `0.9` right).
struct ProdSceneShaderHarness {
    pipeline: wgpu::RenderPipeline,
    globals_buf: wgpu::Buffer,
    mat_buf: wgpu::Buffer,
    inst_buf: wgpu::Buffer,
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    vlight_buf: wgpu::Buffer,
    bg0: wgpu::BindGroup,
    bg1: wgpu::BindGroup,
    bg2: wgpu::BindGroup,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    readback: wgpu::Buffer,
    size: (u32, u32),
    padded_row: u64,
}

#[derive(Clone, Copy)]
struct HarnessGlobals {
    view_proj: Mat4,
    sun_dir: [f32; 3],
    sun_rgb: [f32; 3],
    sky_upper: [f32; 3],
    sky_lower: [f32; 3],
    raw_sky_upper: [f32; 3],
    raw_sky_lower: [f32; 3],
    exposure: f32,
    shadow_view_proj: Mat4,
    shadow_params: [f32; 4],
    celestial_b: [f32; 4],
}

impl ProdSceneShaderHarness {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        colour_rgba: (u32, u32, &[u8]),
        data_rgba: (u32, u32, &[u8]),
    ) -> Self {
        let size = (32u32, 32u32);
        let padded_row = 256u64;

        // 2x2 split Depth32Float shadow map: left column = 0.1, right column = 0.9.
        // At uv = (0.5, 0.5), cmp_z = 0.5, texel = 0.0 with FilterMode::Linear, hardware comparison
        // filtering returns exact `rt_shadow = 0.5`.
        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave9b half-lit depth shadow"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let shadow_view = shadow_tex.create_view(&Default::default());
        let depth_fill_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wave9b split depth fill"),
            source: wgpu::ShaderSource::Wgsl(
                r#"
@vertex
fn vs_left(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(pos[vid], 0.1, 1.0);
}
@vertex
fn vs_right(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    var pos = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    return vec4<f32>(pos[vid], 0.9, 1.0);
}
"#
                .into(),
            ),
        });
        let empty_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wave9b empty pl"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let make_depth_pipe = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&empty_pl),
                vertex: wgpu::VertexState {
                    module: &depth_fill_shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
        };
        {
            let pipe_left = make_depth_pipe("vs_left");
            let pipe_right = make_depth_pipe("vs_right");
            let mut enc = device.create_command_encoder(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wave9b fill split shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&pipe_left);
            pass.draw(0..6, 0..1);
            pass.set_pipeline(&pipe_right);
            pass.draw(0..6, 0..1);
            drop(pass);
            queue.submit([enc.finish()]);
        }

        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wave9b linear cmp sampler"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let repeat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wave9b repeat sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wave9b clamp sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let make_tex = |label: &str, w: u32, h: u32, rgba: &[u8]| -> wgpu::TextureView {
            let tex = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                rgba,
            );
            tex.create_view(&Default::default())
        };
        let colour_view = make_tex("colour", colour_rgba.0, colour_rgba.1, colour_rgba.2);
        let data_view = make_tex("data", data_rgba.0, data_rgba.1, data_rgba.2);
        let flat_nrm_view = make_tex("flat_nrm", 1, 1, &[128, 128, 255, 255]);
        let black_view = make_tex("black", 1, 1, &[0, 0, 0, 255]);
        let white_view = make_tex("white", 1, 1, &[255, 255, 255, 255]);

        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wave9b globals bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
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
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let smp_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wave9b mat bgl"),
            entries: &[
                tex_entry(0),
                smp_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                smp_entry(4),
                tex_entry(5),
                tex_entry(6),
                tex_entry(7),
            ],
        });
        let bgl2 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wave9b light bgl"),
            entries: &[tex_entry(0), tex_entry(1), tex_entry(2), smp_entry(3)],
        });

        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wave9b globals"),
            size: 480,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave9b lights"),
            contents: &vec![0u8; 16 + 128 * 64],
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mat_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wave9b mat"),
            size: 18 * 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave9b bg0"),
            layout: &bgl0,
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
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let bg1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave9b bg1"),
            layout: &bgl1,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&colour_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&repeat_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&data_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: mat_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&clamp_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&flat_nrm_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&black_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&black_view),
                },
            ],
        });
        let bg2 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave9b bg2"),
            layout: &bgl2,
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
                    resource: wgpu::BindingResource::Sampler(&clamp_sampler),
                },
            ],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wave9b prod scene shader"),
            source: wgpu::ShaderSource::Wgsl(SceneRenderer::default_scene_shader_wgsl().into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wave9b prod scene pl"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1), Some(&bgl2)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wave9b prod scene pipe"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 56,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 0,
                                shader_location: 0,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x3,
                                offset: 12,
                                shader_location: 1,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x2,
                                offset: 24,
                                shader_location: 2,
                            },
                            wgpu::VertexAttribute {
                                format: wgpu::VertexFormat::Float32x2,
                                offset: 32,
                                shader_location: 10,
                            },
                        ],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 176,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &[
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 3 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 16, shader_location: 4 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 32, shader_location: 5 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 48, shader_location: 6 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 64, shader_location: 7 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 80, shader_location: 8 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 96, shader_location: 9 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 112, shader_location: 11 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 128, shader_location: 12 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 144, shader_location: 13 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 160, shader_location: 14 },
                        ],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 16,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Uint32x4,
                            offset: 0,
                            shader_location: 15,
                        }],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let quad_verts: [[f32; 14]; 4] = [
            [200.0, -120.0, -120.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0],
            [200.0, 120.0, -120.0, -1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0],
            [200.0, 120.0, 120.0, -1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0],
            [200.0, -120.0, 120.0, -1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0],
        ];
        let mut vb_bytes = Vec::with_capacity(4 * 56);
        for v in quad_verts {
            for f in v {
                vb_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave9b vb"),
            contents: &vb_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let mut ib_bytes = Vec::with_capacity(24);
        for idx in indices {
            ib_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave9b ib"),
            contents: &ib_bytes,
            usage: wgpu::BufferUsages::INDEX,
        });
        let inst_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wave9b inst"),
            size: 176,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Vertex light stream: white s0 = [255,255,255,0] and s1 = [255,255,255,0] so FLightMap1D
        // evaluates to exact `l2.xyz` / `l3.xyz` scales.
        let sample_word: u32 = 0x00FF_FFFF;
        let mut vl_bytes = Vec::with_capacity(4 * 16);
        for _ in 0..4 {
            vl_bytes.extend_from_slice(&sample_word.to_le_bytes());
            vl_bytes.extend_from_slice(&sample_word.to_le_bytes());
            vl_bytes.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
            vl_bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        let vlight_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave9b vlight"),
            contents: &vl_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave9b target"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave9b depth"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wave9b readback"),
            size: padded_row * u64::from(size.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            globals_buf,
            mat_buf,
            inst_buf,
            vb,
            ib,
            vlight_buf,
            bg0,
            bg1,
            bg2,
            target,
            target_view,
            depth_view,
            readback,
            size,
            padded_row,
        }
    }

    fn render_rgba(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        g: HarnessGlobals,
        mat_floats: &[f32; 18 * 4],
        l2: [f32; 4],
        l3: [f32; 4],
    ) -> Vec<u8> {
        let mut gbytes = [0u8; 480];
        let mut pos = 0usize;
        let write_mat = |buf: &mut [u8], p: &mut usize, m: &Mat4| {
            for col in &m.cols {
                for &v in col {
                    buf[*p..*p + 4].copy_from_slice(&v.to_le_bytes());
                    *p += 4;
                }
            }
        };
        let write_row = |buf: &mut [u8], p: &mut usize, r: [f32; 4]| {
            for v in r {
                buf[*p..*p + 4].copy_from_slice(&v.to_le_bytes());
                *p += 4;
            }
        };
        write_mat(&mut gbytes, &mut pos, &g.view_proj);
        write_row(&mut gbytes, &mut pos, [g.sun_dir[0], g.sun_dir[1], g.sun_dir[2], 0.0]);
        write_row(&mut gbytes, &mut pos, [g.sun_rgb[0], g.sun_rgb[1], g.sun_rgb[2], 0.0]);
        write_row(&mut gbytes, &mut pos, [g.sky_upper[0], g.sky_upper[1], g.sky_upper[2], 0.0]);
        write_row(&mut gbytes, &mut pos, [g.sky_lower[0], g.sky_lower[1], g.sky_lower[2], 0.0]);
        write_row(&mut gbytes, &mut pos, [g.exposure, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [0.0, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [0.0, 0.0, 0.0, 1e8]);
        write_row(&mut gbytes, &mut pos, [0.0, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [0.0, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [0.0, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [0.0, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [1.0, 1.0, 1.0, 0.0]);
        write_mat(&mut gbytes, &mut pos, &g.shadow_view_proj);
        write_row(&mut gbytes, &mut pos, g.shadow_params);
        write_row(&mut gbytes, &mut pos, [0.0, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, g.celestial_b);
        write_row(&mut gbytes, &mut pos, [1.0, 1.0, 1.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [1.0, 1.0, 1.0, 2.0]);
        write_row(&mut gbytes, &mut pos, [-0.45, 10.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [0.0, -1.0, 2.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [1.0, 0.0, 0.0, 0.0]);
        write_row(&mut gbytes, &mut pos, [g.raw_sky_upper[0], g.raw_sky_upper[1], g.raw_sky_upper[2], 0.0]);
        write_row(&mut gbytes, &mut pos, [g.raw_sky_lower[0], g.raw_sky_lower[1], g.raw_sky_lower[2], 0.0]);
        assert_eq!(pos, 480);
        queue.write_buffer(&self.globals_buf, 0, &gbytes);

        let mut mat_bytes = [0u8; 18 * 16];
        for (i, &f) in mat_floats.iter().enumerate() {
            mat_bytes[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
        }
        queue.write_buffer(&self.mat_buf, 0, &mat_bytes);

        let inst_rows: [[f32; 4]; 11] = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0, 0.0],
            l2,
            l3,
        ];
        let mut inst_bytes = [0u8; 176];
        for (r_idx, row) in inst_rows.iter().enumerate() {
            for (c_idx, &f) in row.iter().enumerate() {
                let off = (r_idx * 4 + c_idx) * 4;
                inst_bytes[off..off + 4].copy_from_slice(&f.to_le_bytes());
            }
        }
        queue.write_buffer(&self.inst_buf, 0, &inst_bytes);

        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wave9b prod draw"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bg0, &[]);
            pass.set_bind_group(1, &self.bg1, &[]);
            pass.set_bind_group(2, &self.bg2, &[]);
            pass.set_vertex_buffer(0, self.vb.slice(..));
            pass.set_vertex_buffer(1, self.inst_buf.slice(..));
            pass.set_vertex_buffer(2, self.vlight_buf.slice(..));
            pass.set_index_buffer(self.ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..6, 0, 0..1);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_row as u32),
                    rows_per_image: Some(self.size.1),
                },
            },
            wgpu::Extent3d {
                width: self.size.0,
                height: self.size.1,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);
        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().expect("readback signal").expect("map readback");
        let mapped = slice.get_mapped_range().expect("mapped range");
        let row = (self.size.0 * 4) as usize;
        let mut out = Vec::with_capacity(row * self.size.1 as usize);
        for y in 0..self.size.1 as usize {
            let start = y * self.padded_row as usize;
            out.extend_from_slice(&mapped[start..start + row]);
        }
        drop(mapped);
        self.readback.unmap();
        out
    }

    fn pixel_at(&self, rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
        let off = ((y * self.size.0 + x) * 4) as usize;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    }
}

#[test]
fn sanitize_world_time_sec_monotonic_edge_cases_and_precision_wrap() {
    // 1. Default / zero / negative / non-finite all clamp cleanly to +0.0.
    for bad in [
        0.0f32,
        -0.0,
        -1e-6,
        -42.5,
        f32::MIN,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        let out = sanitize_world_time_sec(bad);
        assert_eq!(out, 0.0, "expected 0.0 for {bad:?}, got {out:?}");
        assert!(
            !out.is_sign_negative(),
            "sanitized zero must carry positive sign bit for {bad:?}"
        );
    }

    // 2. Strictly monotonic across [0, WORLD_TIME_WRAP_SECS).
    let samples = [0.0f32, 0.016, 0.5, 1.25, 17.5, 500.0, 3_600.0, 9_999.5];
    let mut prev = -1.0f32;
    for s in samples {
        let out = sanitize_world_time_sec(s);
        assert_eq!(out, s);
        assert!(out > prev, "expected monotonic increase: {out} <= {prev}");
        prev = out;
    }

    // 3. Exact integer multiple of all Mat_SkyTimeOfDay_Master & BorealisMesh periods (10, 100, 250, 500 s).
    for period in [10.0f32, 100.0, 250.0, 500.0] {
        assert_eq!(
            WORLD_TIME_WRAP_SECS % period,
            0.0,
            "WORLD_TIME_WRAP_SECS ({WORLD_TIME_WRAP_SECS}) must divide {period} cleanly"
        );
    }

    // 4. Graceful wrap over multi-hour sessions without f32 precision collapse.
    assert_eq!(sanitize_world_time_sec(WORLD_TIME_WRAP_SECS), 0.0);
    assert!((sanitize_world_time_sec(WORLD_TIME_WRAP_SECS + 5.5) - 5.5).abs() < 1e-5);
    let long_a = sanitize_world_time_sec(WORLD_TIME_WRAP_SECS * 10.0 + 12.0);
    let long_b = sanitize_world_time_sec(WORLD_TIME_WRAP_SECS * 10.0 + 12.016);
    assert!(
        long_b > long_a && ((long_b - long_a) - 0.016).abs() < 1e-3,
        "wrapped long-session time must preserve crisp 60Hz steps: a={long_a} b={long_b}"
    );

    // 5. Lighting defaults to 0.0 (deterministic static captures) and preserves sky_time_sec across with_fog.
    let base = Lighting::viewer();
    assert_eq!(base.world_time_sec(), 0.0);
    let timed = base.with_world_time_sec(42.25);
    assert_eq!(timed.world_time_sec(), 42.25);
    assert_eq!(timed.with_fog(FogParams::disabled()).world_time_sec(), 42.25);
    assert_eq!(base.with_world_time_sec(f32::NAN).world_time_sec(), 0.0);
}

#[test]
fn set_world_time_sec_advances_celestial_b_z_and_sm3_time_monotonically_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    let size = (32u32, 32u32);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(size.0, size.1).expect("valid vp");
    let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("no tex".into()) };

    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &empty_draw_plan(),
        Lighting::viewer(),
        &mut no_tex,
    )
    .expect("create empty SceneRenderer");
    renderer.set_ink_outlines(false);

    // Build a synthetic compiled SM3 shader reading BOTH the engine `Time` register (`c[0]`)
    // and an `FUniformExpressionSet` `Sm3UniformExpr::Time` scalar (`c[1].x`).
    let mut compiled =
        compile_sm3_to_wgsl(&build_synthetic_time_ps_bytecode()).expect("compile synthetic PS");
    compiled.const_buffer_len = 2;
    compiled.const_slots_used = vec![0, 1];
    compiled.param_map = vec![
        Sm3ParamBinding {
            name: "Time".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 0,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "UniformPixelScalars_0".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 1,
            num_registers: 1,
        },
    ];
    let exprs = Sm3UniformExpressionSet {
        pixel_scalars: vec![Sm3UniformExpr::Time],
        ..Default::default()
    };
    let (_, _, _, cbuf_bytes) = sm3_constants_layout(&compiled).expect("valid layout");
    let mut cbuf = vec![0u8; cbuf_bytes];
    let mat_data = Default::default();
    let batch_u = Sm3BatchUniforms::default();
    let read_f32 = |buf: &[u8], off: usize| -> f32 {
        f32::from_le_bytes(buf[off..off + 4].try_into().expect("4 bytes"))
    };

    // 1. Default without calling set_world_time_sec stays deterministic at 0.0.
    assert_eq!(renderer.world_time_sec(), 0.0);
    encode_one_frame(&device, &queue, &mut renderer, size, &vp, [0.0; 3]);
    let cel_b_0 = renderer
        .last_globals_celestial_b()
        .expect("celestial_b uploaded");
    assert_eq!(cel_b_0[2], 0.0);
    let sm3_0 = *renderer
        .last_sm3_frame_uniforms()
        .expect("sm3 frame recorded");
    assert_eq!(sm3_0.time_sec, 0.0);
    pack_sm3_constants(&compiled, &exprs, &mat_data, &sm3_0, &batch_u, &mut cbuf);
    assert_eq!(read_f32(&cbuf, 0), 0.0);
    assert_eq!(read_f32(&cbuf, 16), 0.0);

    // 2. Advancing set_world_time_sec(t) advances celestial_b.z AND SM3 Time strictly monotonically.
    let mut prev_t = -1.0f32;
    for t in [0.0f32, 0.25, 1.5, 12.75, 250.0, 9_999.5] {
        renderer.set_world_time_sec(t);
        assert_eq!(renderer.world_time_sec(), t);
        encode_one_frame(&device, &queue, &mut renderer, size, &vp, [0.0; 3]);

        let cel_b = renderer
            .last_globals_celestial_b()
            .expect("celestial_b uploaded");
        let sm3_f = *renderer
            .last_sm3_frame_uniforms()
            .expect("sm3 frame recorded");
        assert_eq!(cel_b[2], t, "celestial_b.z must match set_world_time_sec");
        assert_eq!(
            sm3_f.time_sec, t,
            "Sm3FrameUniforms.time_sec must match set_world_time_sec"
        );
        assert!(cel_b[2] > prev_t && sm3_f.time_sec > prev_t);
        prev_t = t;

        pack_sm3_constants(&compiled, &exprs, &mat_data, &sm3_f, &batch_u, &mut cbuf);
        assert_eq!(
            [
                read_f32(&cbuf, 0),
                read_f32(&cbuf, 4),
                read_f32(&cbuf, 8),
                read_f32(&cbuf, 12),
            ],
            [t, t, t, t],
            "SM3 CTAB Time register c[0] must equal [t; 4]"
        );
        assert_eq!(
            read_f32(&cbuf, 16),
            t,
            "SM3 UniformPixelScalars_0 (Sm3UniformExpr::Time) must equal t"
        );
    }

    // 3. Subsequent set_lighting(default_sky_time_0) preserves active world_time_sec (Day/Night ticks
    //    never reset live animation clock to 0.0), while explicit set_world_time_sec(0.0) resets it.
    renderer.set_world_time_sec(77.5);
    renderer.set_lighting(Lighting::viewer());
    assert_eq!(renderer.world_time_sec(), 77.5);
    renderer.set_world_time_sec(0.0);
    assert_eq!(renderer.world_time_sec(), 0.0);

    // 4. NaN, ±Inf, negative inputs clamp cleanly to 0.0; long-session values wrap cleanly.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -17.25, -0.0] {
        renderer.set_world_time_sec(bad);
        encode_one_frame(&device, &queue, &mut renderer, size, &vp, [0.0; 3]);
        assert_eq!(renderer.world_time_sec(), 0.0);
        assert_eq!(
            renderer
                .last_globals_celestial_b()
                .expect("celestial_b")[2],
            0.0
        );
        assert_eq!(
            renderer
                .last_sm3_frame_uniforms()
                .expect("sm3 frame")
                .time_sec,
            0.0
        );
    }
    renderer.set_world_time_sec(WORLD_TIME_WRAP_SECS + 13.25);
    encode_one_frame(&device, &queue, &mut renderer, size, &vp, [0.0; 3]);
    assert!(
        (renderer.last_globals_celestial_b().expect("celestial_b")[2] - 13.25).abs() < 1e-4
    );
    assert!(
        (renderer
            .last_sm3_frame_uniforms()
            .expect("sm3 frame")
            .time_sec
            - 13.25)
            .abs()
            < 1e-4
    );

    // 5. Live GPU sky cloud-scroll proof: feed `renderer.last_globals_celestial_b()` at t=0.0 vs
    //    t=250.0 into the production `Mat_SkyTimeOfDay_Master` WGSL with a striped cloud texture;
    //    `fract(0.002 * 250.0) = 0.5` visibly scrolls the bright/dark cloud stripe on GPU!
    let mut striped_clouds = Vec::with_capacity(8 * 4 * 4);
    for _y in 0..4 {
        for x in 0..8 {
            if x < 4 {
                striped_clouds.extend_from_slice(&[240, 240, 240, 255]);
            } else {
                striped_clouds.extend_from_slice(&[10, 10, 10, 255]);
            }
        }
    }
    let sky_harness = ProdSceneShaderHarness::new(
        &device,
        &queue,
        (1, 1, &[40, 40, 40, 255]),
        (8, 4, &striped_clouds),
    );
    let mut sky_mat = [0.0f32; 18 * 4];
    sky_mat[0..4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]); // color
    sky_mat[8..12].copy_from_slice(&[0.25, 1.0, 1.0, 0.0]); // sky: strip_col=0.25, sky_b=1.0, cloud_b=1.0, cap_op=0.0
    sky_mat[12..16].copy_from_slice(&[1.0, 0.0, 0.0, 0.0]); // flags.x = 1.0 -> Mat_SkyTimeOfDay_Master
    let make_sky_globals = |cel_b: [f32; 4]| HarnessGlobals {
        view_proj: vp,
        sun_dir: [-1.0, 0.0, 0.0],
        sun_rgb: [0.0; 3],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        raw_sky_upper: [0.0; 3],
        raw_sky_lower: [0.0; 3],
        exposure: 1.0,
        shadow_view_proj: Mat4::IDENTITY,
        shadow_params: [0.0, 0.0, 0.0, 0.0],
        celestial_b: cel_b,
    };

    renderer.set_world_time_sec(0.0);
    encode_one_frame(&device, &queue, &mut renderer, size, &vp, [0.0; 3]);
    let cel_t0 = renderer.last_globals_celestial_b().expect("cel_b t0");
    let frame_t0 = sky_harness.render_rgba(
        &device,
        &queue,
        make_sky_globals(cel_t0),
        &sky_mat,
        [0.0; 4],
        [0.0; 4],
    );

    renderer.set_world_time_sec(250.0);
    encode_one_frame(&device, &queue, &mut renderer, size, &vp, [0.0; 3]);
    let cel_t250 = renderer.last_globals_celestial_b().expect("cel_b t250");
    let frame_t250 = sky_harness.render_rgba(
        &device,
        &queue,
        make_sky_globals(cel_t250),
        &sky_mat,
        [0.0; 4],
        [0.0; 4],
    );
    let px_t0 = sky_harness.pixel_at(&frame_t0, 10, 16);
    let px_t250 = sky_harness.pixel_at(&frame_t250, 10, 16);
    assert_ne!(
        frame_t0, frame_t250,
        "set_world_time_sec(250.0) must scroll Mat_SkyTimeOfDay_Master horizon clouds on GPU"
    );
    assert!(
        px_t0[0].abs_diff(px_t250[0]) >= 80,
        "expected strong horizon cloud shift at (10,16) between t=0 ({px_t0:?}) and t=250 ({px_t250:?})"
    );

    assert_no_gpu_errors(&errors);
}

#[test]
fn sun_occluded_fallback_static_mesh_drops_outdoor_sky_hemi_lm_blue_tint_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    // Guard against regression in WGSL source: lightmapped sky_hemi_lm is gated on
    // explicit sky_occluded (5.0 / 6.0), NOT sun-only sun_occluded (3.0).
    let wgsl = SceneRenderer::default_scene_shader_wgsl();
    assert!(
        wgsl.contains("let sky_hemi_lm = select(\n            (w_up * raw_sky_up + w_down * raw_sky_lo) * (1.0 - indoor_sky_atten),\n            vec3<f32>(0.0),\n            sky_occluded,\n        );"),
        "fallback static mesh shader must gate sky_hemi_lm on sky_occluded (not sun-only sun_occluded)"
    );

    let harness = ProdSceneShaderHarness::new(
        &device,
        &queue,
        (1, 1, &[220, 220, 220, 255]),
        (1, 1, &[0, 0, 0, 255]),
    );
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(32, 32).expect("valid vp");
    let mut wall_mat = [0.0f32; 18 * 4];
    wall_mat[0..4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
    wall_mat[20..24].copy_from_slice(&[0.0, 0.0, 0.0, 16.0]); // zero specular

    // Warm indoor firelight baked in FLightMap1D c0 (l2.w = 1.0 -> vertex lightmap), c1 = 0.
    let l2_warm_indoor = [0.45f32, 0.28, 0.10, 1.0];
    let render_wall = |l3_shadow_mode: f32, raw_upper: [f32; 3], raw_lower: [f32; 3]| -> [u8; 4] {
        let g = HarnessGlobals {
            view_proj: vp,
            sun_dir: [-1.0, 0.0, 0.0],
            sun_rgb: [0.0; 3],
            sky_upper: raw_upper,
            sky_lower: raw_lower,
            raw_sky_upper: raw_upper,
            raw_sky_lower: raw_lower,
            exposure: 1.0,
            shadow_view_proj: Mat4::IDENTITY,
            shadow_params: [0.0, 0.0, 0.0, 0.0],
            celestial_b: [1.0, 0.0, 0.0, 0.20109],
        };
        let rgba = harness.render_rgba(
            &device,
            &queue,
            g,
            &wall_mat,
            l2_warm_indoor,
            [0.0, 0.0, 0.0, l3_shadow_mode],
        );
        harness.pixel_at(&rgba, 16, 16)
    };

    // Strong outdoor cobalt-blue Glacial twilight SkyLight.
    let cobalt_upper = [0.02, 0.14, 1.40];
    let cobalt_lower = [0.01, 0.08, 0.85];

    // l3.w = 0.0 -> outdoor; 3.0 -> sun-only occluded (keeps outdoor SkyLight);
    // 5.0 -> sun+sky occluded; 6.0 -> sky-only occluded (both drop outdoor SkyLight).
    let outdoor_px = render_wall(0.0, cobalt_upper, cobalt_lower);
    let sun_only_occ_px = render_wall(
        ow_host::render::SHADOW_MODE_SUN_ONLY_OCCLUDED,
        cobalt_upper,
        cobalt_lower,
    );
    let sun_and_sky_occ_px = render_wall(
        ow_host::render::SHADOW_MODE_SUN_AND_SKY_OCCLUDED,
        cobalt_upper,
        cobalt_lower,
    );
    let sky_only_occ_px = render_wall(
        ow_host::render::SHADOW_MODE_SKY_ONLY_OCCLUDED,
        cobalt_upper,
        cobalt_lower,
    );
    let zero_sky_ref = render_wall(
        ow_host::render::SHADOW_MODE_SUN_AND_SKY_OCCLUDED,
        [0.0; 3],
        [0.0; 3],
    );

    // 1. Outdoor mesh (0.0) AND sun-only occluded mesh (3.0, e.g. Sanctuary shaded wall)
    //    both retain full outdoor cobalt-blue SkyLight!
    assert!(
        outdoor_px[2] > outdoor_px[0].saturating_add(20),
        "outdoor unoccluded mesh must absorb outdoor cobalt SkyLight, got {outdoor_px:?}"
    );
    assert_eq!(
        sun_only_occ_px, outdoor_px,
        "sun-only occluded (3.0) lightmapped mesh must preserve outdoor SkyLight identically to outdoor (0.0) when sun=0: sun_only={sun_only_occ_px:?} outdoor={outdoor_px:?}"
    );
    // 2. Truly sky-occluded meshes (5.0 sun+sky, 6.0 sky-only) drop 100% of outdoor sky_hemi_lm!
    assert_eq!(
        sun_and_sky_occ_px, zero_sky_ref,
        "sun+sky occluded (5.0) indoor mesh must match zero-SkyLight reference bit-for-bit: occ={sun_and_sky_occ_px:?} ref={zero_sky_ref:?}"
    );
    assert_eq!(
        sky_only_occ_px, zero_sky_ref,
        "sky-only occluded (6.0) indoor mesh must match zero-SkyLight reference bit-for-bit: occ={sky_only_occ_px:?} ref={zero_sky_ref:?}"
    );
    assert!(
        sun_and_sky_occ_px[0] > sun_and_sky_occ_px[1] && sun_and_sky_occ_px[1] > sun_and_sky_occ_px[2],
        "sun+sky occluded warm indoor mesh must stay warm (R > G > B), got {sun_and_sky_occ_px:?}"
    );
    assert!(
        sky_only_occ_px[0] > sky_only_occ_px[1] && sky_only_occ_px[1] > sky_only_occ_px[2],
        "sky-only occluded warm indoor mesh must stay warm (R > G > B), got {sky_only_occ_px:?}"
    );
    assert!(
        outdoor_px[2] > sun_and_sky_occ_px[2].saturating_add(80),
        "expected huge cobalt-blue drop when sky-occluded vs outdoor: outdoor={outdoor_px:?} indoor={sun_and_sky_occ_px:?}"
    );

    assert_no_gpu_errors(&errors);
}

#[test]
fn fallback_static_mesh_rt_shadow_half_attenuates_linearly_not_squared_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };

    // Verify WGSL uses linear mix(1.0, rt_shadow, shadow_strength) without squaring.
    let wgsl = SceneRenderer::default_scene_shader_wgsl();
    assert!(
        wgsl.contains("let rt_vis = mix(1.0, rt_shadow, shadow_strength);"),
        "fallback static mesh shader must use linear mix(1.0, rt_shadow, shadow_strength)"
    );
    assert!(
        !wgsl.contains("rt_shadow * rt_shadow"),
        "fallback static mesh shader must NOT square rt_shadow * rt_shadow"
    );

    let harness = ProdSceneShaderHarness::new(
        &device,
        &queue,
        (1, 1, &[255, 255, 255, 255]),
        (1, 1, &[0, 0, 0, 255]),
    );
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(32, 32).expect("valid vp");
    let mut white_mat = [0.0f32; 18 * 4];
    white_mat[0..4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
    white_mat[20..24].copy_from_slice(&[0.0, 0.0, 0.0, 16.0]); // zero specular

    // Map every world point to clip (0, 0, 0.5, 1) -> uv = (0.5, 0.5), cmp_z = 0.5 -> exact rt_shadow = 0.5.
    let constant_mid_shadow_vp = Mat4 {
        cols: [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    };

    let render_center = |shadow_strength: f32| -> [u8; 4] {
        let g = HarnessGlobals {
            view_proj: vp,
            sun_dir: [-1.0, 0.0, 0.0],
            sun_rgb: [1.0, 1.0, 1.0],
            sky_upper: [0.0; 3],
            sky_lower: [0.0; 3],
            raw_sky_upper: [0.0; 3],
            raw_sky_lower: [0.0; 3],
            exposure: 1.0,
            shadow_view_proj: constant_mid_shadow_vp,
            shadow_params: [shadow_strength, 0.0, 0.0, 1.0],
            celestial_b: [1.0, 0.0, 0.0, 0.20109],
        };
        let rgba = harness.render_rgba(&device, &queue, g, &white_mat, [0.0; 4], [0.0; 4]);
        harness.pixel_at(&rgba, 16, 16)
    };

    // 1. Full shadow strength (1.0) with rt_shadow = 0.5 -> linear 0.5 -> sRGB ~188 (180..=196).
    //    Old squared bug (rt_shadow * rt_shadow = 0.25) produced sRGB ~137 (< 150)!
    let px_full = render_center(1.0);
    assert!(
        (180..=196).contains(&px_full[0])
            && (180..=196).contains(&px_full[1])
            && (180..=196).contains(&px_full[2]),
        "fallback static mesh rt_shadow=0.5 (strength=1.0) must attenuate linearly (~188 sRGB), NOT squared 0.25 (~137 sRGB); got {px_full:?}"
    );

    // 2. Half shadow strength (0.5) with rt_shadow = 0.5 -> linear mix(1.0, 0.5, 0.5) = 0.75 -> sRGB ~225 (218..=232).
    //    Old squared bug produced mix(1.0, 0.25, 0.5) = 0.625 -> sRGB ~207 (< 215)!
    let px_half = render_center(0.5);
    assert!(
        (218..=232).contains(&px_half[0])
            && (218..=232).contains(&px_half[1])
            && (218..=232).contains(&px_half[2]),
        "fallback static mesh rt_shadow=0.5 (strength=0.5) must yield linear 0.75 (~225 sRGB), NOT 0.625 (~207 sRGB); got {px_half:?}"
    );

    // 3. Zero shadow strength (0.0) -> unattenuated 1.0 -> sRGB 255.
    let px_zero = render_center(0.0);
    assert_eq!(px_zero, [255, 255, 255, 255]);

    assert_no_gpu_errors(&errors);
}
