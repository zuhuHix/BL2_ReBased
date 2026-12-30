//! Wave 11 #2 end-to-end headless GPU + unit verification for:
//! 1. `EDGE_APPLY_SHADER` HeightFog ink dissolve (`extra.yzw = [fog_start, fog_k, fog_max]`),
//!    proportional 720p/1080p/4K tap width & ink weight scaling (fixing 1.5x over-thick 720p bars),
//!    and optional 4-tap cardinal fast mode (`params.w` bit 1; `UNVERIFIED`),
//! 2. Animated fallback `is_translucent_water` driven by live `sky_t` (`globals.celestial_b.z`)
//!    with deterministic `sky_t == 0.0` baseline (`UNVERIFIED`), and
//! 3. Fallback sky sun disc / Mie glare gating when Matinee `Sun_spot_brightness` (`sky_mat_params.z`)
//!    exceeds `2.0` (`UNVERIFIED`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic geometry & headless GPU only.

use std::sync::{Arc, Mutex};

use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::render::{
    DEPTH_FORMAT, EDGE_APPLY_SHADER, EDGE_APPLY_UNIFORM_BYTES, FogParams, Lighting, SceneRenderer,
    compute_edge_fog_dissolve, edge_apply_uniform_bytes_ex,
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

fn read_f32_le(bytes: &[u8], idx: usize) -> f32 {
    let off = idx * 4;
    f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

#[test]
fn edge_apply_uniform_bytes_ex_packs_fog_dissolve_and_fast_4tap_bit() {
    let world_8tap = edge_apply_uniform_bytes_ex(
        1280,
        720,
        10.0,
        false,
        0.85,
        [500.0, 0.00025, 0.92],
        false,
    );
    assert_eq!(world_8tap.len(), EDGE_APPLY_UNIFORM_BYTES as usize);
    assert_eq!(read_f32_le(&world_8tap, 0), 1280.0);
    assert_eq!(read_f32_le(&world_8tap, 1), 720.0);
    assert_eq!(read_f32_le(&world_8tap, 2), 10.0);
    assert_eq!(read_f32_le(&world_8tap, 3), 0.0);
    assert!((read_f32_le(&world_8tap, 4) - 0.85).abs() < 1e-6);
    assert_eq!(read_f32_le(&world_8tap, 5), 500.0);
    assert!((read_f32_le(&world_8tap, 6) - 0.00025).abs() < 1e-8);
    assert!((read_f32_le(&world_8tap, 7) - 0.92).abs() < 1e-6);

    let world_4tap = edge_apply_uniform_bytes_ex(
        1920,
        1080,
        10.0,
        false,
        1.0,
        [400.0, 0.0004, 0.95],
        true,
    );
    assert_eq!(read_f32_le(&world_4tap, 3), 2.0);

    // Foreground viewmodel ink must never apply world fog dissolve, and sets bit 0 (+ bit 1 for 4-tap).
    let fg_4tap = edge_apply_uniform_bytes_ex(
        1920,
        1080,
        3.0,
        true,
        1.0,
        [500.0, 0.0004, 0.95],
        true,
    );
    assert_eq!(read_f32_le(&fg_4tap, 3), 3.0);
    assert_eq!(read_f32_le(&fg_4tap, 5), 0.0);
    assert_eq!(read_f32_le(&fg_4tap, 6), 0.0);
    assert_eq!(read_f32_le(&fg_4tap, 7), 0.0);

    // NaN/Inf/negative sanitization.
    let bad = edge_apply_uniform_bytes_ex(
        64,
        64,
        f32::NAN,
        false,
        f32::INFINITY,
        [-10.0, f32::NAN, 2.5],
        false,
    );
    assert!(read_f32_le(&bad, 2) > 0.0);
    assert_eq!(read_f32_le(&bad, 4), 0.0);
    assert_eq!(read_f32_le(&bad, 5), 0.0);
    assert_eq!(read_f32_le(&bad, 6), 0.0);
    assert_eq!(read_f32_le(&bad, 7), 1.0);
}

#[test]
fn compute_edge_fog_dissolve_handles_disabled_and_dense_blizzard_fog() {
    let mut lit = Lighting::viewer();
    lit.fog = FogParams::disabled();
    assert_eq!(compute_edge_fog_dissolve(0.0, &lit), [0.0, 0.0, 0.0]);

    lit.fog = FogParams::disabled();
    lit.fog.color = [0.55, 0.68, 0.85];
    lit.fog.start = 600.0;
    lit.fog.end = 12_000.0;
    lit.fog.max_opacity = 0.92;
    lit.fog.density = 0.00035;
    lit.fog.height = 0.0;
    lit.fog.height_falloff = 0.0;
    let dissolve = compute_edge_fog_dissolve(0.0, &lit);
    assert_eq!(dissolve[0], 600.0);
    assert!((dissolve[1] - 0.00035).abs() < 1e-7);
    assert!((dissolve[2] - 0.92).abs() < 1e-6);
}

/// Renders `EDGE_APPLY_SHADER` over a synthetic `Depth32Float` buffer whose left half sits at
/// reverse-Z depth `left_depth = near / z_obj` and whose right half is sky (`0.0`).
/// Returns the RGBA8 framebuffer (`width * height * 4`), initialized to white `[255, 255, 255, 255]`
/// before multiplicative `EdgeApply` blending.
fn run_edge_apply_step_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: (u32, u32),
    near_plane: f32,
    z_obj: f32,
    strength: f32,
    fog_dissolve: [f32; 3],
    fast_4tap: bool,
) -> Vec<u8> {
    let (w, h) = size;
    let left_depth = (near_plane / z_obj).clamp(1e-6, 1.0);

    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w11 edge depth"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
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

    let fill_wgsl = format!(
        r#"
@vertex
fn vs_left(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {{
    var pos = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(pos[vid], {left_depth:?}, 1.0);
}}
"#
    );
    let fill_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w11 depth fill"),
        source: wgpu::ShaderSource::Wgsl(fill_wgsl.into()),
    });
    let empty_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w11 empty pl"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let fill_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("w11 depth fill pipe"),
        layout: Some(&empty_pl),
        vertex: wgpu::VertexState {
            module: &fill_mod,
            entry_point: Some("vs_left"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    });

    let edge_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w11 edge bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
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
        ],
    });
    let edge_bytes = edge_apply_uniform_bytes_ex(
        w,
        h,
        near_plane,
        false,
        strength,
        fog_dissolve,
        fast_4tap,
    );
    let edge_ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("w11 edge ubuf"),
        contents: &edge_bytes,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let edge_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("w11 edge bg"),
        layout: &edge_bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&depth_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: edge_ubuf.as_entire_binding(),
            },
        ],
    });

    let edge_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w11 prod edge apply"),
        source: wgpu::ShaderSource::Wgsl(EDGE_APPLY_SHADER.into()),
    });
    let edge_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w11 edge pl"),
        bind_group_layouts: &[Some(&edge_bgl)],
        immediate_size: 0,
    });
    let edge_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("w11 edge pipe"),
        layout: Some(&edge_pl),
        vertex: wgpu::VertexState {
            module: &edge_mod,
            entry_point: Some("vs_edge_apply"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &edge_mod,
            entry_point: Some("fs_edge_apply"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Dst,
                        dst_factor: wgpu::BlendFactor::Zero,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::OVER,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w11 edge target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&Default::default());

    let unpadded_row = u64::from(w) * 4;
    let padded_row = unpadded_row.div_ceil(256) * 256;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w11 edge readback"),
        size: padded_row * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut dpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w11 fill depth"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        dpass.set_pipeline(&fill_pipe);
        dpass.draw(0..6, 0..1);
    }
    {
        let mut epass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w11 run edge apply"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        epass.set_pipeline(&edge_pipe);
        epass.set_bind_group(0, &edge_bg, &[]);
        epass.draw(0..3, 0..1);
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
                bytes_per_row: Some(padded_row as u32),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);

    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = vec![0u8; (w * h * 4) as usize];
    for row in 0..h as usize {
        let src_off = row * (padded_row as usize);
        let dst_off = row * (w as usize) * 4;
        out[dst_off..dst_off + (w as usize) * 4]
            .copy_from_slice(&mapped[src_off..src_off + (w as usize) * 4]);
    }
    drop(mapped);
    readback.unmap();
    out
}

#[test]
fn edge_apply_dissolves_distant_silhouette_ink_under_fog_and_scales_720p_vs_1080p() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let near = 10.0;
    let blizzard_fog = [500.0, 0.00035, 0.92];

    // 1. Near silhouette (300 uu < fog_start 500 uu): full crisp ink both with and without fog.
    let near_clear = run_edge_apply_step_pass(
        &device,
        &queue,
        (1920, 1080),
        near,
        300.0,
        1.0,
        [0.0, 0.0, 0.0],
        false,
    );
    let near_fog = run_edge_apply_step_pass(
        &device,
        &queue,
        (1920, 1080),
        near,
        300.0,
        1.0,
        blizzard_fog,
        false,
    );
    let px = |img: &[u8], w: u32, x: u32, y: u32| -> u8 { img[((y * w + x) * 4) as usize] };
    // Silhouette step is at x = w/2 (left side = x = w/2 - 1 is geometry, x = w/2 is sky).
    let near_edge_clear = px(&near_clear, 1920, 959, 540);
    let near_edge_fog = px(&near_fog, 1920, 959, 540);
    assert!(
        near_edge_clear < 20,
        "near 1080p silhouette must be crisp dark ink, got {near_edge_clear}"
    );
    assert_eq!(
        near_edge_clear, near_edge_fog,
        "near silhouette inside fog_start must have zero fog-dissolve regression"
    );

    // 2. Distant silhouette (6000 uu in blizzard fog): ink dissolves smoothly instead of #000000 bars.
    let far_clear = run_edge_apply_step_pass(
        &device,
        &queue,
        (1920, 1080),
        near,
        6000.0,
        1.0,
        [0.0, 0.0, 0.0],
        false,
    );
    let far_fog = run_edge_apply_step_pass(
        &device,
        &queue,
        (1920, 1080),
        near,
        6000.0,
        1.0,
        blizzard_fog,
        false,
    );
    let far_edge_clear = px(&far_clear, 1920, 959, 540);
    let far_edge_fog = px(&far_fog, 1920, 959, 540);
    assert!(
        far_edge_clear < 30,
        "unfogged 6000 uu silhouette should keep strong ink, got {far_edge_clear}"
    );
    assert!(
        far_edge_fog > far_edge_clear.saturating_add(140),
        "blizzard HeightFog must dissolve 6000 uu ink strongly: clear={far_edge_clear}, fog={far_edge_fog}"
    );

    // 3. Real BL2 <=1080p 2px silhouette width & >1080p proportional scaling:
    //    - At both 720p and 1080p (sx=2), x=w/2-1 (1px) and x=w/2-2 (2px) keep crisp dark ink
    //      matching `ref_01_final.png` / `ref_03_final.png` at 1280x720, while 3px away stays clean.
    let near_720p = run_edge_apply_step_pass(
        &device,
        &queue,
        (1280, 720),
        near,
        300.0,
        1.0,
        [0.0, 0.0, 0.0],
        false,
    );
    let p1080_1px = px(&near_clear, 1920, 959, 540);
    let p1080_2px = px(&near_clear, 1920, 958, 540);
    let p720_1px = px(&near_720p, 1280, 639, 360);
    let p720_2px = px(&near_720p, 1280, 638, 360);
    let p720_3px = px(&near_720p, 1280, 637, 360);
    assert!(
        p1080_2px < 30,
        "1080p (sx=2) must ink 2px from silhouette step, got {p1080_2px}"
    );
    assert!(
        p720_2px < 30,
        "720p (sx=2) must match real BL2 2px silhouette ink, got {p720_2px}"
    );
    assert_eq!(
        p720_3px, 255,
        "720p (sx=2) must NOT ink 3px away from silhouette step, got {p720_3px}"
    );
    assert!(
        p720_1px < 20,
        "720p (sx=2) must keep crisp jet-black 1px silhouette ink: 720p={p720_1px}, 1080p={p1080_1px}"
    );

    // 4. Optional 4-tap cardinal fast mode detects the same silhouette cleanly.
    let near_4tap = run_edge_apply_step_pass(
        &device,
        &queue,
        (1280, 720),
        near,
        300.0,
        1.0,
        [0.0, 0.0, 0.0],
        true,
    );
    let p720_4tap = px(&near_4tap, 1280, 639, 360);
    assert!(
        p720_4tap < 120,
        "4-tap fast mode must ink silhouette cleanly, got {p720_4tap}"
    );
    assert_no_gpu_errors(&errors);
}

struct ProdSceneHarness {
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

impl ProdSceneHarness {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let size = (32u32, 32u32);
        let padded_row = 256u64;

        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w11 shadow"),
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
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w11 shadow cmp"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let repeat_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w11 repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("w11 clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let make_tex = |label: &str, rgba: [u8; 4]| -> wgpu::TextureView {
            let tex = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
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
                &rgba,
            );
            tex.create_view(&Default::default())
        };
        let colour_view = make_tex("w11 colour", [96, 150, 195, 220]);
        let data_view = make_tex("w11 data", [60, 60, 60, 255]);
        let flat_nrm_view = make_tex("w11 flat_nrm", [128, 128, 255, 255]);
        let black_view = make_tex("w11 black", [0, 0, 0, 255]);
        let white_view = make_tex("w11 white", [255, 255, 255, 255]);

        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w11 bgl0"),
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
            label: Some("w11 bgl1"),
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
            label: Some("w11 bgl2"),
            entries: &[tex_entry(0), tex_entry(1), tex_entry(2), smp_entry(3)],
        });

        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w11 globals"),
            size: 480,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w11 lights"),
            contents: &vec![0u8; 16 + 128 * 64],
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mat_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w11 mat"),
            size: 18 * 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w11 bg0"),
            layout: &bgl0,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: globals_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: lights_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&shadow_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&shadow_sampler) },
            ],
        });
        let bg1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w11 bg1"),
            layout: &bgl1,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&repeat_sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&data_view) },
                wgpu::BindGroupEntry { binding: 3, resource: mat_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&clamp_sampler) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&flat_nrm_view) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&black_view) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&black_view) },
            ],
        });
        let bg2 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w11 bg2"),
            layout: &bgl2,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&white_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&white_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&white_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&clamp_sampler) },
            ],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w11 prod scene shader"),
            source: wgpu::ShaderSource::Wgsl(SceneRenderer::default_scene_shader_wgsl().into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("w11 prod scene pl"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1), Some(&bgl2)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w11 prod scene pipe"),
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
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 24, shader_location: 2 },
                            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 32, shader_location: 10 },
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
                    format: wgpu::TextureFormat::Rgba8Unorm,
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
            label: Some("w11 vb"),
            contents: &vb_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let indices: [u32; 6] = [0, 1, 2, 0, 2, 3];
        let mut ib_bytes = Vec::with_capacity(24);
        for i in indices {
            ib_bytes.extend_from_slice(&i.to_le_bytes());
        }
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w11 ib"),
            contents: &ib_bytes,
            usage: wgpu::BufferUsages::INDEX,
        });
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
            [1.0, 1.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
        ];
        let mut inst_bytes = Vec::with_capacity(176);
        for row in inst_rows {
            for f in row {
                inst_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        let inst_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w11 inst"),
            contents: &inst_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let vlight_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w11 vlight"),
            contents: &[0u8; 4 * 16],
            usage: wgpu::BufferUsages::VERTEX,
        });

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w11 target"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w11 depth"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w11 readback"),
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

    fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals_bytes: &[u8; 480],
        mat_bytes: &[u8; 18 * 16],
    ) -> Vec<u8> {
        queue.write_buffer(&self.globals_buf, 0, globals_bytes);
        queue.write_buffer(&self.mat_buf, 0, mat_bytes);
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w11 scene pass"),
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
        rx.recv().unwrap().unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let mut out = vec![0u8; (self.size.0 * self.size.1 * 4) as usize];
        for row in 0..self.size.1 as usize {
            let src_off = row * (self.padded_row as usize);
            let dst_off = row * (self.size.0 as usize) * 4;
            out[dst_off..dst_off + (self.size.0 as usize) * 4]
                .copy_from_slice(&mapped[src_off..src_off + (self.size.0 as usize) * 4]);
        }
        drop(mapped);
        self.readback.unmap();
        out
    }
}

fn pack_test_globals(
    vp: &Mat4,
    sun_dir: [f32; 3],
    sun_rgb: [f32; 3],
    sky_t: f32,
    sunlit_glow: f32,
    sun_spot_brightness: f32,
) -> [u8; 480] {
    let mut out = [0u8; 480];
    let mut pos = 0usize;
    fn push_mat(out: &mut [u8], pos: &mut usize, m: &Mat4) {
        for col in &m.cols {
            for &v in col {
                out[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
                *pos += 4;
            }
        }
    }
    fn push_row(out: &mut [u8], pos: &mut usize, r: [f32; 4]) {
        for v in r {
            out[*pos..*pos + 4].copy_from_slice(&v.to_le_bytes());
            *pos += 4;
        }
    }
    push_mat(&mut out, &mut pos, vp);
    push_row(&mut out, &mut pos, [sun_dir[0], sun_dir[1], sun_dir[2], 0.0]);
    push_row(&mut out, &mut pos, [sun_rgb[0], sun_rgb[1], sun_rgb[2], 0.0]);
    push_row(&mut out, &mut pos, [0.35, 0.55, 0.85, 0.0]); // sky_upper
    push_row(&mut out, &mut pos, [0.12, 0.16, 0.22, 0.0]); // sky_lower
    push_row(&mut out, &mut pos, [1.0, 0.0, 0.0, 0.0]); // params: exposure = 1.0
    push_row(&mut out, &mut pos, [0.0, 0.0, 0.0, 0.0]); // camera_pos
    push_row(&mut out, &mut pos, [0.0, 0.0, 0.0, 0.0]); // fog_color
    push_row(&mut out, &mut pos, [0.0, 0.0, 0.0, 0.0]); // rim_color
    push_row(&mut out, &mut pos, [0.0, 0.0, 0.0, 0.0]); // fog2_color_max
    push_row(&mut out, &mut pos, [0.0, 0.0, 0.0, 0.0]); // fog2_params
    push_row(&mut out, &mut pos, [0.0, 0.0, 0.0, 0.0]); // fog2_extra
    push_row(&mut out, &mut pos, [1.0, 1.0, 1.0, 0.0]); // lightmap_tint
    push_mat(&mut out, &mut pos, &Mat4::IDENTITY); // shadow_view_proj
    push_row(&mut out, &mut pos, [0.0, 0.0005, 1.0 / 2048.0, 0.0]); // shadow_params
    push_row(&mut out, &mut pos, [0.0, 0.0, 0.0, 0.0]); // celestial_a
    push_row(&mut out, &mut pos, [1.0, sunlit_glow, sky_t, 0.20109]); // celestial_b
    push_row(&mut out, &mut pos, [1.0, 1.0, 1.0, 0.0]); // sky_tint
    push_row(&mut out, &mut pos, [1.0, 1.0, 1.0, 1.0]); // tod_spec_sdf
    push_row(&mut out, &mut pos, [0.0, 1.0, 0.0, 0.0]); // sdf_sky_ctrl
    push_row(&mut out, &mut pos, [1.0, 0.5, sun_spot_brightness, 0.0]); // sky_mat_params
    push_row(&mut out, &mut pos, [1.0, 0.0, 0.0, 0.0]); // cam_fwd_ctrl
    push_row(&mut out, &mut pos, [0.35, 0.55, 0.85, 0.0]); // raw_sky_upper
    push_row(&mut out, &mut pos, [0.12, 0.16, 0.22, 0.0]); // raw_sky_lower
    assert_eq!(pos, 480);
    out
}

fn pack_test_material(is_sky: bool, mat_flags: u32, blend_mode: f32) -> [u8; 18 * 16] {
    let mut rows = [[0.0f32; 4]; 18];
    rows[0] = [1.0, 1.0, 1.0, 0.85]; // color
    rows[1] = [0.33, 0.0, 0.0, blend_mode]; // params: clip, unlit=0, masked=0, blend
    rows[2] = [0.5, 1.0, 0.5, 0.0]; // sky
    rows[3] = [if is_sky { 1.0 } else { 0.0 }, mat_flags as f32, 0.5, 0.0]; // flags
    rows[4] = [0.0, 0.0, 0.0, 1.0]; // emissive (w=1 -> mapped spec)
    rows[5] = [0.4, 0.45, 0.5, 24.0]; // specular
    let mut out = [0u8; 18 * 16];
    for (i, r) in rows.iter().enumerate() {
        for (j, &v) in r.iter().enumerate() {
            let off = (i * 4 + j) * 4;
            out[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    out
}

#[test]
fn fallback_translucent_water_animates_with_sky_t_and_is_deterministic_at_zero() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let harness = ProdSceneHarness::new(&device, &queue);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let water_mat = pack_test_material(false, 64, 1.0); // bit 6 = is_translucent_water, blend = 1.0

    let g_t0 = pack_test_globals(&vp, [-0.6, 0.35, 0.72], [1.4, 1.35, 1.25], 0.0, 0.0, 2.0);
    let g_t25 = pack_test_globals(&vp, [-0.6, 0.35, 0.72], [1.4, 1.35, 1.25], 2.5, 0.0, 2.0);

    let img_t0_a = harness.render(&device, &queue, &g_t0, &water_mat);
    let img_t0_b = harness.render(&device, &queue, &g_t0, &water_mat);
    let img_t25 = harness.render(&device, &queue, &g_t25, &water_mat);

    assert_eq!(
        img_t0_a, img_t0_b,
        "fallback translucent water must be byte-identical at sky_t == 0.0"
    );

    let mut changed_pixels = 0usize;
    let mut max_diff = 0u8;
    for (a, b) in img_t0_a.chunks_exact(4).zip(img_t25.chunks_exact(4)) {
        let d = a[0]
            .abs_diff(b[0])
            .max(a[1].abs_diff(b[1]))
            .max(a[2].abs_diff(b[2]))
            .max(a[3].abs_diff(b[3]));
        if d >= 2 {
            changed_pixels += 1;
        }
        max_diff = max_diff.max(d);
    }
    assert!(
        changed_pixels >= 128 && max_diff >= 4,
        "fallback is_translucent_water must visibly animate between sky_t=0.0 and sky_t=2.5: changed={changed_pixels}, max_diff={max_diff}"
    );
    assert_no_gpu_errors(&errors);
}

#[test]
fn fallback_sky_sun_disc_mie_halo_stays_visible_when_sun_spot_brightness_exceeds_two() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let harness = ProdSceneHarness::new(&device, &queue);
    let cam = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let sky_mat = pack_test_material(true, 0, 0.0);

    // Camera looks along +X; place sun along (+0.96, 0.0, 0.28) directly inside the upper-center viewport.
    let sun_dir = [0.96, 0.0, 0.28];
    let g_no_glow = pack_test_globals(&vp, sun_dir, [1.5, 1.4, 1.2], 0.0, 0.0, 6.0);
    let g_matinee_spot = pack_test_globals(&vp, sun_dir, [1.5, 1.4, 1.2], 0.0, 1.0, 6.0);

    let img_no_glow = harness.render(&device, &queue, &g_no_glow, &sky_mat);
    let img_matinee = harness.render(&device, &queue, &g_matinee_spot, &sky_mat);

    let mean_luma = |rgba: &[u8]| -> f64 {
        let sum: f64 = rgba
            .chunks_exact(4)
            .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
            .sum();
        sum / ((rgba.len() / 4) as f64)
    };
    let luma_no = mean_luma(&img_no_glow);
    let luma_mat = mean_luma(&img_matinee);
    assert!(
        luma_mat > luma_no + 8.0,
        "sky_mat_params.z=6.0 (> 2.0) must still allow subtle sun disc/Mie halo: with_glow={luma_mat:?}, no_glow={luma_no:?}"
    );
    assert!(
        luma_mat < 245.0,
        "attenuated sun halo with sky_mat_params.z=6.0 must not wash out the whole sky: {luma_mat:?}"
    );
    assert_no_gpu_errors(&errors);
}
