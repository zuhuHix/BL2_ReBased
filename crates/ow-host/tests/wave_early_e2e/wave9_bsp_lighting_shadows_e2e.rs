//! Wave 9B #4 — Headless GPU & Unit E2E Tests for BSP Lighting & Shadow Parity:
//! 1. Legacy `0.36` diffuse luma highlight crush removed: BSP outputs full uncrushed linear HDR
//!    radiance (clamped at `4.0`, matching `render/shaders.rs` and `terrain_draw.rs`);
//! 2. `skip_inline_fog` mode prevents Pass 2 + Pass 3 (`fullscreen_height_fog`) double-fogging in
//!    live `--play` HDR scenes (`SCENE_HDR_FORMAT` defaults `skip_inline_fog = true`) while
//!    preserving standalone inline fog on SDR targets (`skip_inline_fog = false`) and supporting
//!    explicit toggling;
//! 3. Unlightmapped `sun_occluded` indoor BSP zeroes outdoor `SkyLight` (`0.0`, replacing legacy
//!    `0.78 * sky_term` blue sky bleed) while keeping indoor dynamic lights and baked lightmaps;
//! 4. Optional `dir_shadow_map` binding (`set_directional_shadow_map` / `set_directional_shadow`)
//!    with linear 3x3 PCF shadow receiving (`mix(1.0, rt_shadow, shadow_strength)`, never squared)
//!    and graceful `1.0` sunlit fallback when unbound, cleared, or given non-finite inputs.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). Synthetic fixtures only (`AGENTS.md` Rule 9).
//! Live `Borderlands2.exe` BSP shader parity remains `UNVERIFIED` (`AGENTS.md` Rule 7).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::bsp::{
    BspBatchOptions, BspSurfaceBatch, ModelPrefixPolicy, build_surface_batches,
    decode_model_native,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::bsp_draw::{
    BspCameraUniform, BspFogParams, BspLightingUniform, BspLightmapInput, BspMaterialInput,
    BspRenderer, LIGHTING_UNIFORM_BYTES, SHADOW_UNIFORM_BYTES, pack_directional_shadow_uniform,
    pack_lighting_uniform, pack_lighting_uniform_with_fog_mode, sanitize_directional_shadow_params,
};
use ow_host::camera::FlyCamera;
use ow_host::draw::DrawPlan;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::lighting::DynamicLight;
use ow_host::postprocess::InventoryBackdropParams;
use ow_host::render::{
    DEPTH_FORMAT, FogLayerParams, FogParams, Lighting, SCENE_HDR_FORMAT, ScenePassHooks,
    SceneRenderer,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

fn read_f32_le(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Decodes an IEEE 754 binary16 (`f16`) bit pattern to `f32` for `Rgba16Float` GPU readback.
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1f);
    let frac = u32::from(bits & 0x03ff);
    let f32_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            let mut m = frac;
            let mut e = 127u32 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x03ff) << 13)
        }
    } else if exp == 0x1f {
        sign | (0xff << 23) | (frac << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

fn headless_gpu() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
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
    let (device, queue) =
        block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

fn solid_tex(name: &str, rgba: [u8; 4]) -> TextureAsset {
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[2]));
    for size in [2u32, 1] {
        let bytes = size * size * 4;
        payload.extend(words(&[0, bytes, bytes, 0]));
        for _ in 0..(size * size) {
            payload.extend_from_slice(&bgra);
        }
        payload.extend(words(&[size, size]));
    }
    b.add_export(class, name, payload);
    let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

/// Builds a synthetic vertical BSP wall at `x = 200` facing `-X` (toward a camera at the origin
/// looking along `+X`), spanning `Y in [-150, 150], Z in [-150, 150]`.
fn synthetic_wall_batches() -> Vec<BspSurfaceBatch> {
    let f32s = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let i32s = |v: &[i32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let u32s = |v: &[u32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
    let bulk = |stride: u32, rows: &[Vec<u8>]| -> Vec<u8> {
        let mut out = u32s(&[stride, rows.len() as u32]);
        for r in rows {
            out.extend_from_slice(r);
        }
        out
    };
    let points = [
        [200.0f32, -150.0, -150.0],
        [200.0, -150.0, 150.0],
        [200.0, 150.0, 150.0],
        [200.0, 150.0, -150.0],
    ];
    let plane = [-1.0f32, 0.0, 0.0, -200.0];
    let mut raw = vec![0u8; 28];
    raw.extend_from_slice(&bulk(
        12,
        &[
            f32s(&[-1.0, 0.0, 0.0]),
            f32s(&[0.0, 1.0, 0.0]),
            f32s(&[0.0, 0.0, -1.0]),
        ],
    ));
    let pt_rows: Vec<Vec<u8>> = points.iter().map(|p| f32s(p)).collect();
    raw.extend_from_slice(&bulk(12, &pt_rows));
    let mut node = f32s(&plane);
    node.extend_from_slice(&i32s(&[
        0,
        0,
        0,
        0,
        0,
        -1,
        -1,
        -1,
        -1,
        (4u32 << 16) as i32,
        -1,
        -1,
    ]));
    raw.extend_from_slice(&bulk(64, &[node]));
    raw.extend_from_slice(&i32s(&[2]));
    let mut surf = i32s(&[1, 0, 0, 0, 1, 2, 0, 0]);
    surf.extend_from_slice(&f32s(&plane));
    surf.extend_from_slice(&i32s(&[0, 0, 0]));
    raw.extend_from_slice(&u32s(&[1]));
    raw.extend_from_slice(&surf);
    let verts: Vec<Vec<u8>> = (0..4)
        .map(|i| {
            let mut v = i32s(&[i, -1]);
            v.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 0.0]));
            v
        })
        .collect();
    raw.extend_from_slice(&bulk(24, &verts));
    let model = decode_model_native(
        &raw,
        2,
        "Model_Wave9BspWall".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat.Wave9BspWall".into())),
    )
    .unwrap();
    build_surface_batches(&model, &BspBatchOptions::default()).unwrap()
}

fn dark_bsp_lighting() -> BspLightingUniform {
    BspLightingUniform {
        sun_direction: [-1.0, 0.0, 0.0],
        sun_color: [0.0, 0.0, 0.0],
        sky_upper: [0.0, 0.0, 0.0],
        sky_lower: [0.0, 0.0, 0.0],
        exposure: 1.0,
        fog: BspFogParams::disabled(),
        rim_color: None,
    }
}

fn render_bsp_rgba8(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &BspRenderer,
    camera: &BspCameraUniform,
    lighting: &BspLightingUniform,
    size: (u32, u32),
) -> Vec<u8> {
    let (width, height) = size;
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 bsp rgba8 color"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: renderer.format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 bsp depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color.create_view(&Default::default());
    let depth_view = depth.create_view(&Default::default());

    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave9 bsp rgba8 readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave9 bsp rgba8 pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        renderer.draw(&mut pass, camera, lighting).unwrap();
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(u32::try_from(padded).unwrap()),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);

    let slice = readback.slice(..);
    let done = Arc::new(Mutex::new(None));
    let done_cb = Arc::clone(&done);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut slot) = done_cb.lock() {
            *slot = Some(r);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    done.lock().unwrap().take().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
    for y in 0..u64::from(height) {
        let start = (y * padded) as usize;
        out.extend_from_slice(&data[start..start + row as usize]);
    }
    drop(data);
    readback.unmap();
    out
}

/// Renders into `SCENE_HDR_FORMAT` (`Rgba16Float`) and returns linear `[f32; 4]` per pixel.
fn render_bsp_hdr(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &BspRenderer,
    camera: &BspCameraUniform,
    lighting: &BspLightingUniform,
    size: (u32, u32),
) -> Vec<[f32; 4]> {
    assert_eq!(renderer.format(), SCENE_HDR_FORMAT);
    let (width, height) = size;
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 bsp hdr color"),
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
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 bsp hdr depth"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color.create_view(&Default::default());
    let depth_view = depth.create_view(&Default::default());

    let row = u64::from(width) * 8; // Rgba16Float = 8 bytes per pixel
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave9 bsp hdr readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave9 bsp hdr pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        renderer.draw(&mut pass, camera, lighting).unwrap();
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(u32::try_from(padded).unwrap()),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);

    let slice = readback.slice(..);
    let done = Arc::new(Mutex::new(None));
    let done_cb = Arc::clone(&done);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut slot) = done_cb.lock() {
            *slot = Some(r);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    done.lock().unwrap().take().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..u64::from(height) {
        let row_start = (y * padded) as usize;
        for x in 0..usize::try_from(width).unwrap() {
            let off = row_start + x * 8;
            let r = f16_to_f32(u16::from_le_bytes([data[off], data[off + 1]]));
            let g = f16_to_f32(u16::from_le_bytes([data[off + 2], data[off + 3]]));
            let b = f16_to_f32(u16::from_le_bytes([data[off + 4], data[off + 5]]));
            let a = f16_to_f32(u16::from_le_bytes([data[off + 6], data[off + 7]]));
            pixels.push([r, g, b, a]);
        }
    }
    drop(data);
    readback.unmap();
    pixels
}

/// Renders a synthetic 2x2 split `Depth32Float` shadow map whose left column (`x = 0`) has depth
/// `left_depth` and right column (`x = 1`) has depth `right_depth`.
fn build_split_shadow_map(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    left_depth: f32,
    right_depth: f32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 split shadow depth"),
        size: wgpu::Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let shadow_view = shadow_tex.create_view(&Default::default());

    let wgsl = format!(
        r#"
@vertex
fn vs_left(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {{
    var pos = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(pos[vid], {left_depth:?}, 1.0);
}}

@vertex
fn vs_right(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {{
    var pos = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    return vec4<f32>(pos[vid], {right_depth:?}, 1.0);
}}
"#
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave9 split depth fill"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let empty_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave9 split depth pl"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let make_pipe = |entry: &str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&empty_pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(entry),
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
        })
    };
    let pipe_left = make_pipe("vs_left");
    let pipe_right = make_pipe("vs_right");
    {
        let mut enc = device.create_command_encoder(&Default::default());
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave9 fill split shadow"),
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
        label: Some("wave9 linear cmp shadow sampler"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        compare: Some(wgpu::CompareFunction::LessEqual),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    (shadow_tex, shadow_view, shadow_sampler)
}

fn render_scene_with_bsp_hook(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    scene_renderer: &mut SceneRenderer,
    bsp: &BspRenderer,
    vp: &Mat4,
    eye: [f32; 3],
    bsp_lighting: &BspLightingUniform,
    size: (u32, u32),
) -> Vec<u8> {
    let (width, height) = size;
    let cam = BspCameraUniform::new(*vp, eye);
    bsp.write_uniforms(&cam, bsp_lighting).unwrap();

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave9 scene bsp target"),
        size: wgpu::Extent3d {
            width,
            height,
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

    let row = u64::from(width) * 4;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave9 scene bsp readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut enc = device.create_command_encoder(&Default::default());
    let mut draw_world_opaque = |pass: &mut wgpu::RenderPass<'_>| {
        bsp.draw_bound(pass);
    };
    scene_renderer.encode_with_hooks(
        device,
        queue,
        &mut enc,
        &target_view,
        size,
        vp,
        eye,
        InventoryBackdropParams::default(),
        ScenePassHooks {
            world_opaque: Some(&mut draw_world_opaque),
            ..ScenePassHooks::default()
        },
    );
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
                bytes_per_row: Some(u32::try_from(padded).unwrap()),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);

    let slice = readback.slice(..);
    let done = Arc::new(Mutex::new(None));
    let done_cb = Arc::clone(&done);
    slice.map_async(wgpu::MapMode::Read, move |r| {
        if let Ok(mut slot) = done_cb.lock() {
            *slot = Some(r);
        }
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    done.lock().unwrap().take().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((row * u64::from(height)) as usize);
    for y in 0..u64::from(height) {
        let start = (y * padded) as usize;
        out.extend_from_slice(&data[start..start + row as usize]);
    }
    drop(data);
    readback.unmap();
    out
}

#[test]
fn bsp_uniform_packing_skip_inline_fog_and_directional_shadow_sanitization() {
    // 1. Lighting uniform skip_inline_fog flag sits in fog2_extra.w (byte offset 172) without
    //    altering LIGHTING_UNIFORM_BYTES (176) or twilight_weight (byte offset 168), both with and
    //    without a secondary stacked fog layer.
    assert_eq!(LIGHTING_UNIFORM_BYTES, 176);
    let mut light = BspLightingUniform::viewer();
    light.fog = BspFogParams::linear([0.2, 0.4, 0.8], 100.0, 2000.0, 0.75).with_twilight_weight(0.65);

    let default_bytes = pack_lighting_uniform(&light).unwrap();
    assert_eq!(read_f32_le(&default_bytes, 168), 0.65);
    assert_eq!(read_f32_le(&default_bytes, 172), 0.0);

    let skip_bytes = pack_lighting_uniform_with_fog_mode(&light, true).unwrap();
    assert_eq!(read_f32_le(&skip_bytes, 168), 0.65);
    assert_eq!(read_f32_le(&skip_bytes, 172), 1.0);

    light.fog.secondary = Some(FogLayerParams {
        color: [0.3, 0.5, 0.7],
        start: 500.0,
        density: 0.0002,
        height: 1200.0,
        height_falloff: 0.0001,
        max_opacity: 0.5,
        is_slab: true,
        extinction_distance: 40_000.0,
    });
    let stacked_inline = pack_lighting_uniform_with_fog_mode(&light, false).unwrap();
    let stacked_skip = pack_lighting_uniform_with_fog_mode(&light, true).unwrap();
    assert_eq!(read_f32_le(&stacked_inline, 160), 1.0); // fog2_is_slab
    assert_eq!(read_f32_le(&stacked_inline, 168), 0.65); // twilight_weight
    assert_eq!(read_f32_le(&stacked_inline, 172), 0.0);
    assert_eq!(read_f32_le(&stacked_skip, 160), 1.0);
    assert_eq!(read_f32_le(&stacked_skip, 168), 0.65);
    assert_eq!(read_f32_le(&stacked_skip, 172), 1.0);

    // 2. Directional shadow uniform packing & graceful fallback sanitization (80 bytes).
    assert_eq!(SHADOW_UNIFORM_BYTES, 80);
    let sample_vp = Mat4 {
        cols: [
            [0.5, 0.0, 0.0, 0.0],
            [0.0, 0.5, 0.0, 0.0],
            [0.0, 0.0, 0.5, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    };

    // Unbound shadow map MUST force inactive [0, 0, 0, 0] (1.0 sunlit fallback).
    let unbound_bytes = pack_directional_shadow_uniform(&sample_vp, [1.0, 0.001, 1.0 / 2048.0, 1.0], false);
    assert_eq!(read_f32_le(&unbound_bytes, 64), 0.0);
    assert_eq!(read_f32_le(&unbound_bytes, 76), 0.0);

    // Bound shadow map with valid finite parameters clamps strength to 0..=1 and bias/inv_dim >= 0.
    let bound_bytes = pack_directional_shadow_uniform(&sample_vp, [1.4, -0.02, 1.0 / 1024.0, 1.0], true);
    assert_eq!(read_f32_le(&bound_bytes, 0), 0.5);
    assert_eq!(read_f32_le(&bound_bytes, 64), 1.0); // strength clamped
    assert_eq!(read_f32_le(&bound_bytes, 68), 0.0); // negative bias clamped to 0
    assert!((read_f32_le(&bound_bytes, 72) - 1.0 / 1024.0).abs() < 1e-7);
    assert_eq!(read_f32_le(&bound_bytes, 76), 1.0); // active

    // Zero strength or active == 0 degrades cleanly to inactive.
    assert_eq!(
        sanitize_directional_shadow_params(&sample_vp, [0.0, 0.001, 0.001, 1.0], true).1,
        [0.0; 4]
    );
    assert_eq!(
        sanitize_directional_shadow_params(&sample_vp, [0.8, 0.001, 0.001, 0.0], true).1,
        [0.0; 4]
    );

    // Non-finite matrix or params degrade cleanly to inactive (zero NaN/Inf).
    let mut bad_vp = sample_vp;
    bad_vp.cols[3][2] = f32::NAN;
    assert_eq!(
        sanitize_directional_shadow_params(&bad_vp, [1.0, 0.001, 0.001, 1.0], true).1,
        [0.0; 4]
    );
    assert_eq!(
        sanitize_directional_shadow_params(&sample_vp, [1.0, f32::INFINITY, 0.001, 1.0], true).1,
        [0.0; 4]
    );
}

#[test]
fn bsp_hdr_uncrushed_radiance_preserves_linear_values_above_0_36_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let batches = synthetic_wall_batches();
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let cam_u = BspCameraUniform::new(vp, cam.position);

    // 1. HDR Rgba16Float target: linear sun radiance [1.8, 1.2, 0.9] must preserve full linear HDR
    //    luminance well above the retired 0.36 knee and 0.48 asymptote!
    let hdr_renderer =
        BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
            BspMaterialInput::new(
                Some(solid_tex("Wave9HdrWhite", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
        })
        .unwrap();

    let mut hdr_sun = dark_bsp_lighting();
    hdr_sun.sun_direction = [-1.0, 0.0, 0.0];
    hdr_sun.sun_color = [1.8, 1.2, 0.9];
    let hdr_pixels = render_bsp_hdr(&device, &queue, &hdr_renderer, &cam_u, &hdr_sun, (32, 32));
    let px_hdr = hdr_pixels[16 * 32 + 16];
    assert!(
        px_hdr[0] > 1.70 && px_hdr[1] > 1.15 && px_hdr[2] > 0.85,
        "BSP HDR output must preserve linear radiance > 0.36 without legacy 0.48 shoulder crush: got {px_hdr:?}"
    );
    assert!(
        px_hdr[0] < 2.20 && px_hdr[1] < 1.50 && px_hdr[2] < 1.20,
        "BSP HDR output must stay proportional to linear sun input [1.8, 1.2, 0.9]: got {px_hdr:?}"
    );

    // 2. Additive DominantDirectionalLight preserves HDR headroom above 4.0 up to the finite
    //    safety ceiling 16.0 (>= TonemapperRange = 14.0; UNVERIFIED safety ceiling), while
    //    BasePass-only SkyLight stays clamped at 4.0 and extreme additive inputs cap at 16.0.
    let mut bright_sun = dark_bsp_lighting();
    bright_sun.sun_direction = [-1.0, 0.0, 0.0];
    bright_sun.sun_color = [6.0, 5.0, 4.5];
    let bright_pixels =
        render_bsp_hdr(&device, &queue, &hdr_renderer, &cam_u, &bright_sun, (32, 32));
    let px_bright = bright_pixels[16 * 32 + 16];
    assert!(
        px_bright[0].is_finite()
            && px_bright[1].is_finite()
            && px_bright[2].is_finite()
            && px_bright[0] > 5.8
            && px_bright[1] > 4.8
            && px_bright[2] > 4.3
            && px_bright[0] <= 16.02
            && px_bright[1] <= 16.02
            && px_bright[2] <= 16.02,
        "BSP additive HDR output must preserve sunlit radiance > 4.0 within <= 16.0 ceiling: got {px_bright:?}"
    );

    let mut huge_sky = dark_bsp_lighting();
    huge_sky.sky_upper = [20.0, 20.0, 20.0];
    huge_sky.sky_lower = [20.0, 20.0, 20.0];
    let sky_pixels = render_bsp_hdr(&device, &queue, &hdr_renderer, &cam_u, &huge_sky, (32, 32));
    let px_sky = sky_pixels[16 * 32 + 16];
    assert!(
        (px_sky[0] - 4.0).abs() < 0.05
            && (px_sky[1] - 4.0).abs() < 0.05
            && (px_sky[2] - 4.0).abs() < 0.05,
        "BSP BasePass-only SkyLight must stay clamped at 4.0: got {px_sky:?}"
    );

    let mut extreme_sun = dark_bsp_lighting();
    extreme_sun.sun_direction = [-1.0, 0.0, 0.0];
    extreme_sun.sun_color = [24.0, 22.0, 20.0];
    let extreme_pixels =
        render_bsp_hdr(&device, &queue, &hdr_renderer, &cam_u, &extreme_sun, (32, 32));
    let px_extreme = extreme_pixels[16 * 32 + 16];
    assert!(
        px_extreme[0].is_finite()
            && px_extreme[1].is_finite()
            && px_extreme[2].is_finite()
            && (px_extreme[0] - 16.0).abs() < 0.1
            && (px_extreme[1] - 16.0).abs() < 0.1
            && (px_extreme[2] - 16.0).abs() < 0.1,
        "BSP extreme additive HDR output must clamp cleanly at 16.0 safety ceiling: got {px_extreme:?}"
    );

    // 3. SDR Rgba8UnormSrgb target at linear 0.75 (> 0.36): uncrushed encodes to ~224 sRGB, whereas
    //    the retired 0.36 shoulder crush collapsed 0.75 -> 0.452 (~180 sRGB).
    let sdr_renderer = BspRenderer::from_batches(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &batches,
        |_| {
            BspMaterialInput::new(
                Some(solid_tex("Wave9SdrWhite", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
        },
    )
    .unwrap();
    let mut mid_sun = dark_bsp_lighting();
    mid_sun.sun_direction = [-1.0, 0.0, 0.0];
    mid_sun.sun_color = [0.75, 0.75, 0.75];
    let sdr_rgba = render_bsp_rgba8(&device, &queue, &sdr_renderer, &cam_u, &mid_sun, (32, 32));
    let px_sdr = &sdr_rgba[(16 * 32 + 16) * 4..][..4];
    assert!(
        px_sdr[0] >= 215 && px_sdr[1] >= 215 && px_sdr[2] >= 215,
        "SDR BSP at linear 0.75 must encode uncrushed (~224 sRGB, NOT ~180 crushed): got {px_sdr:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn bsp_skip_inline_fog_prevents_pass2_pass3_double_fog_while_keeping_standalone_fog_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let batches = synthetic_wall_batches();
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(48, 48).unwrap();
    let cam_u = BspCameraUniform::new(vp, cam.position);

    let red_mat = || {
        BspMaterialInput::new(
            Some(solid_tex("Wave9RedWall", [235, 20, 20, 255])),
            None,
            [1.0, 1.0, 1.0],
        )
    };

    let mut lit_no_fog = dark_bsp_lighting();
    lit_no_fog.sun_direction = [-1.0, 0.0, 0.0];
    lit_no_fog.sun_color = [1.0, 1.0, 1.0];

    let mut lit_green_fog = lit_no_fog;
    lit_green_fog.fog = BspFogParams::linear([0.05, 0.90, 0.05], 50.0, 150.0, 1.0);

    // 1. HDR SCENE_HDR_FORMAT defaults skip_inline_fog = true so Pass 2 BSP outputs unfogged HDR
    //    radiance ahead of Pass 3 fullscreen_height_fog; toggling set_skip_inline_fog(false)
    //    enables inline fog cleanly.
    let mut hdr_bsp =
        BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| red_mat())
            .unwrap();
    assert!(
        hdr_bsp.skip_inline_fog(),
        "HDR SCENE_HDR_FORMAT BspRenderer must default skip_inline_fog = true"
    );

    let hdr_unfogged_ref =
        render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &lit_no_fog, (48, 48));
    let hdr_skip_fog =
        render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &lit_green_fog, (48, 48));
    let px_ref = hdr_unfogged_ref[24 * 48 + 24];
    let px_skip = hdr_skip_fog[24 * 48 + 24];
    assert!(
        (px_skip[0] - px_ref[0]).abs() < 1e-3
            && (px_skip[1] - px_ref[1]).abs() < 1e-3
            && (px_skip[2] - px_ref[2]).abs() < 1e-3,
        "HDR BSP with default skip_inline_fog=true must match unfogged radiance verbatim: skip={px_skip:?} ref={px_ref:?}"
    );
    assert!(
        px_skip[0] > 0.70 && px_skip[1] < 0.05,
        "unfogged HDR red wall should stay pure red: got {px_skip:?}"
    );

    hdr_bsp.set_skip_inline_fog(false);
    assert!(!hdr_bsp.skip_inline_fog());
    let hdr_inline_fog =
        render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &lit_green_fog, (48, 48));
    let px_inline = hdr_inline_fog[24 * 48 + 24];
    assert!(
        px_inline[1] > 0.75 && px_inline[0] < 0.15,
        "toggling set_skip_inline_fog(false) must re-enable inline green fog: got {px_inline:?}"
    );
    hdr_bsp.set_skip_inline_fog(true);

    // 2. Standalone 8-bit SDR target defaults skip_inline_fog = false so standalone unit tests
    //    outside SceneRenderer retain inline fog; toggling set_skip_inline_fog(true) disables it.
    let mut sdr_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &batches,
        |_| red_mat(),
    )
    .unwrap();
    assert!(
        !sdr_bsp.skip_inline_fog(),
        "standalone SDR BspRenderer must default skip_inline_fog = false"
    );
    let sdr_fogged =
        render_bsp_rgba8(&device, &queue, &sdr_bsp, &cam_u, &lit_green_fog, (48, 48));
    let px_sdr_fog = &sdr_fogged[(24 * 48 + 24) * 4..][..4];
    assert!(
        px_sdr_fog[1] > 180 && px_sdr_fog[0] < 100,
        "standalone SDR BSP must apply inline green fog by default: got {px_sdr_fog:?}"
    );
    sdr_bsp.set_skip_inline_fog(true);
    let sdr_skipped =
        render_bsp_rgba8(&device, &queue, &sdr_bsp, &cam_u, &lit_green_fog, (48, 48));
    let px_sdr_skip = &sdr_skipped[(24 * 48 + 24) * 4..][..4];
    assert!(
        px_sdr_skip[0] > 180 && px_sdr_skip[1] < 80,
        "SDR BSP with set_skip_inline_fog(true) must output unfogged red: got {px_sdr_skip:?}"
    );

    // 3. Real SceneRenderer Pass 2 (world_opaque BSP hook mirroring live --play draw_world.rs) +
    //    Pass 3 (fullscreen_height_fog): passing lighting.to_bsp_uniform() WITH active height fog
    //    must produce bit-identical pixels to passing FogParams::disabled() (zero double-fog!),
    //    while forcing set_skip_inline_fog(false) visibly double-fogs toward the cyan fog color.
    let mut scene_lighting = Lighting::viewer();
    scene_lighting.sun_direction = [-1.0, 0.0, 0.0];
    scene_lighting.sun = [1.0, 1.0, 1.0];
    scene_lighting.sky_upper = [0.0, 0.0, 0.0];
    scene_lighting.sky_lower = [0.0, 0.0, 0.0];
    scene_lighting.exposure = 1.0;
    scene_lighting.fog = FogParams::linear([0.05, 0.65, 0.85], 50.0, 450.0, 0.90);

    let empty_scene = Scene::empty("SynthWave9BspFog_P", SceneAssets::new(PathBuf::new()));
    let plan = DrawPlan::build(&empty_scene);
    let mut none_tex = |_: &str| -> Result<TextureAsset, String> { Err("none".into()) };
    let mut scene_renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        scene_lighting,
        &mut none_tex,
    )
    .unwrap();
    scene_renderer.set_ink_outlines(false);

    let mut live_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        scene_renderer.scene_color_format(),
        &batches,
        |_| red_mat(),
    )
    .unwrap();
    assert!(live_bsp.skip_inline_fog());

    let bsp_light_with_fog = scene_lighting.to_bsp_uniform();
    let bsp_light_no_fog = scene_lighting
        .with_fog(FogParams::disabled())
        .to_bsp_uniform();

    let frame_live_default = render_scene_with_bsp_hook(
        &device,
        &queue,
        &mut scene_renderer,
        &live_bsp,
        &vp,
        cam.position,
        &bsp_light_with_fog,
        (48, 48),
    );
    let frame_single_fog_ref = render_scene_with_bsp_hook(
        &device,
        &queue,
        &mut scene_renderer,
        &live_bsp,
        &vp,
        cam.position,
        &bsp_light_no_fog,
        (48, 48),
    );
    assert_eq!(
        frame_live_default, frame_single_fog_ref,
        "Pass 2 BSP in SceneRenderer with default skip_inline_fog=true must be bit-identical to unfogged Pass 2 + Pass 3 fullscreen_height_fog (zero double-fog)"
    );

    // Forcing inline fog back ON causes measurable double-fog (stronger cyan shift / lower red).
    live_bsp.set_skip_inline_fog(false);
    let frame_double_fog = render_scene_with_bsp_hook(
        &device,
        &queue,
        &mut scene_renderer,
        &live_bsp,
        &vp,
        cam.position,
        &bsp_light_with_fog,
        (48, 48),
    );
    let px_single = &frame_live_default[(24 * 48 + 24) * 4..][..4];
    let px_double = &frame_double_fog[(24 * 48 + 24) * 4..][..4];
    assert!(
        px_double[0] + 15 < px_single[0] && px_double[2] > px_single[2] + 15,
        "forcing inline fog alongside Pass 3 fullscreen_height_fog should measurably double-fog: single={px_single:?} double={px_double:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn bsp_sun_occluded_zeroes_outdoor_blue_skylight_while_keeping_indoor_lights_and_lightmaps_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let batches = synthetic_wall_batches();
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let cam_u = BspCameraUniform::new(vp, cam.position);

    // Strong outdoor cobalt-blue SkyLight with zero direct sun.
    let mut cobalt_sky = dark_bsp_lighting();
    cobalt_sky.sky_upper = [0.20, 0.55, 2.00];
    cobalt_sky.sky_lower = [0.15, 0.35, 1.40];

    let mut renderer =
        BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
            BspMaterialInput::new(
                Some(solid_tex("Wave9IndoorWhite", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
        })
        .unwrap();

    // 1. Outdoor unlightmapped BSP (sun_occluded = false) receives quadratic SkyLight hemisphere
    //    at N.z = 0: 0.25 * sky_upper + 0.25 * sky_lower = [0.0875, 0.225, 0.85].
    let outdoor_hdr = render_bsp_hdr(&device, &queue, &renderer, &cam_u, &cobalt_sky, (32, 32));
    let px_out = outdoor_hdr[16 * 32 + 16];
    assert!(
        px_out[2] > 0.75 && px_out[2] > px_out[0] * 5.0,
        "outdoor unlightmapped BSP should receive cobalt-blue SkyLight: got {px_out:?}"
    );

    // 2. Indoor sun_occluded = true unlightmapped BSP MUST zero outdoor SkyLight completely
    //    (0.0 instead of legacy 0.78 * sky_term = ~0.66 blue!).
    assert!(renderer.set_batch_sun_occluded(0, true));
    let indoor_hdr = render_bsp_hdr(&device, &queue, &renderer, &cam_u, &cobalt_sky, (32, 32));
    let px_in = indoor_hdr[16 * 32 + 16];
    assert!(
        px_in[0] <= 1e-4 && px_in[1] <= 1e-4 && px_in[2] <= 1e-4,
        "unlightmapped sun_occluded indoor BSP must zero outdoor SkyLight (zero 0.78 blue bleed): got {px_in:?}"
    );

    // Same check when initialized directly with BspMaterialInput::with_sun_occluded(true).
    let init_occ = BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
        BspMaterialInput::new(
            Some(solid_tex("Wave9IndoorWhiteInit", [255, 255, 255, 255])),
            None,
            [1.0, 1.0, 1.0],
        )
        .with_sun_occluded(true)
    })
    .unwrap();
    let init_in = render_bsp_hdr(&device, &queue, &init_occ, &cam_u, &cobalt_sky, (32, 32));
    let px_init_in = init_in[16 * 32 + 16];
    assert!(
        px_init_in[0] <= 1e-4 && px_init_in[1] <= 1e-4 && px_init_in[2] <= 1e-4,
        "with_sun_occluded(true) unlightmapped indoor BSP must zero outdoor SkyLight: got {px_init_in:?}"
    );

    // 3. Indoor dynamic warm point light illuminates the sun_occluded indoor BSP cleanly with zero
    //    blue SkyLight contamination!
    let warm_lamp = DynamicLight::point(
        "Wave9IndoorWarmLamp",
        [120.0, 0.0, 0.0],
        [1.0, 0.45, 0.05],
        2.5,
        450.0,
    );
    assert_eq!(renderer.set_dynamic_lights(&queue, &[warm_lamp]), 1);
    let lamp_hdr = render_bsp_hdr(&device, &queue, &renderer, &cam_u, &cobalt_sky, (32, 32));
    let px_lamp = lamp_hdr[16 * 32 + 16];
    assert!(
        px_lamp[0] > 0.60 && px_lamp[0] > px_lamp[2] * 8.0,
        "indoor dynamic warm light must illuminate sun_occluded BSP without outdoor blue bleed: got {px_lamp:?}"
    );

    // 4. Baked lightmap on sun_occluded indoor BSP continues illuminating normally (unaffected by
    //    unlightmapped SkyLight zeroing).
    let lm_tex = solid_tex("Wave9WarmLm", [230, 150, 40, 255]);
    let lm_occ = BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
        BspMaterialInput::new(
            Some(solid_tex("Wave9LmWall", [255, 255, 255, 255])),
            None,
            [1.0, 1.0, 1.0],
        )
        .with_sun_occluded(true)
        .with_lightmap(BspLightmapInput::from_rgba(
            Some(lm_tex.clone()),
            None,
            [0.8, 0.8, 0.8],
            [0.0; 3],
            [1.0, 1.0],
            [0.0, 0.0],
        ))
        .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
    })
    .unwrap();
    let lm_hdr = render_bsp_hdr(&device, &queue, &lm_occ, &cam_u, &cobalt_sky, (32, 32));
    let px_lm = lm_hdr[16 * 32 + 16];
    assert!(
        px_lm[0] > 0.50 && px_lm[0] > px_lm[2] * 3.0,
        "baked warm lightmap on sun_occluded indoor BSP must remain intact: got {px_lm:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn bsp_directional_shadow_map_linear_3x3_pcf_receiving_and_unbound_fallback_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let batches = synthetic_wall_batches();
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let cam_u = BspCameraUniform::new(vp, cam.position);

    let mut sun_only = dark_bsp_lighting();
    sun_only.sun_direction = [-1.0, 0.0, 0.0];
    sun_only.sun_color = [1.0, 1.0, 1.0];

    let mut hdr_bsp =
        BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
            BspMaterialInput::new(
                Some(solid_tex("Wave9ShadowWhite", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
        })
        .unwrap();
    assert!(!hdr_bsp.has_directional_shadow_map());
    assert_eq!(hdr_bsp.directional_shadow_params(), [0.0; 4]);

    // Map every world point directly to shadow clip (0.0, 0.0, 0.5, 1.0) -> uv = (0.5, 0.5),
    // sc.z = 0.5, landing directly on the bilinear midpoint of our 2x2 split shadow map.
    let constant_mid_shadow_vp = Mat4 {
        cols: [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    };

    // 1. Graceful 1.0 sunlit fallback when unbound, even if set_directional_shadow was pre-called.
    hdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(hdr_bsp.directional_shadow_params(), [0.0; 4]);
    let unbound_hdr = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_only, (32, 32));
    let px_unbound = unbound_hdr[16 * 32 + 16];
    assert!(
        px_unbound[0] >= 0.98 && px_unbound[1] >= 0.98 && px_unbound[2] >= 0.98,
        "unbound dir_shadow_map must stay 1.0 sunlit fallback: got {px_unbound:?}"
    );

    // 2. Bind 2x2 split shadow map (left depth = 0.1 shadowed, right depth = 0.9 sunlit -> exact
    //    50% hardware bilinear comparison at uv = (0.5, 0.5), cmp_z = 0.5). Because
    //    set_directional_shadow was pre-called above, binding the shadow map immediately activates
    //    the stored shadow matrix and yields linear ~0.50 (NOT squared 0.25)!
    let (_split_tex, split_view, split_sampler) = build_split_shadow_map(&device, &queue, 0.1, 0.9);
    hdr_bsp.set_directional_shadow_map(&device, &split_view, &split_sampler);
    assert!(hdr_bsp.has_directional_shadow_map());
    assert_eq!(hdr_bsp.directional_shadow_params(), [1.0, 0.0, 0.0, 1.0]);

    let half_hdr = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_only, (32, 32));
    let px_half = half_hdr[16 * 32 + 16];
    assert!(
        (0.47..=0.56).contains(&px_half[0])
            && (0.47..=0.56).contains(&px_half[1])
            && (0.47..=0.56).contains(&px_half[2]),
        "BSP dir_shadow_map rt_shadow=0.5 must attenuate linearly (~0.50, NOT squared 0.25): got {px_half:?}"
    );

    // Also verify linear sRGB encoding on Rgba8UnormSrgb (~188 sRGB, NOT ~137 squared!).
    let mut sdr_bsp = BspRenderer::from_batches(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &batches,
        |_| {
            BspMaterialInput::new(
                Some(solid_tex("Wave9ShadowWhiteSdr", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
        },
    )
    .unwrap();
    sdr_bsp.set_directional_shadow_map(&device, &split_view, &split_sampler);
    sdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    let half_sdr = render_bsp_rgba8(&device, &queue, &sdr_bsp, &cam_u, &sun_only, (32, 32));
    let px_half_sdr = &half_sdr[(16 * 32 + 16) * 4..][..4];
    assert!(
        (178..=202).contains(&px_half_sdr[0])
            && (178..=202).contains(&px_half_sdr[1])
            && (178..=202).contains(&px_half_sdr[2]),
        "SDR BSP rt_shadow=0.5 must encode linearly (~188 sRGB, NOT ~137 squared): got {px_half_sdr:?}"
    );

    // 3. Fully occluded shadow map (both halves depth = 0.1 < cmp_z = 0.5) blocks 100% direct sun
    //    (diffuse + specular) at shadow_strength = 1.0, attenuates linearly to 0.5 at
    //    shadow_strength = 0.5, and still lets SkyLight / dynamic point light illuminate!
    let (_full_tex, full_view, full_sampler) = build_split_shadow_map(&device, &queue, 0.1, 0.1);
    hdr_bsp.set_directional_shadow_map(&device, &full_view, &full_sampler);
    hdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [1.0, 0.0, 0.0005, 1.0]);

    let shadowed_hdr = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_only, (32, 32));
    let px_shadowed = shadowed_hdr[16 * 32 + 16];
    assert!(
        px_shadowed[0] <= 1e-3 && px_shadowed[1] <= 1e-3 && px_shadowed[2] <= 1e-3,
        "fully occluded directional shadow map must block direct sun diffuse + specular: got {px_shadowed:?}"
    );

    // Partial shadow_strength = 0.5 -> linear mix(1.0, 0.0, 0.5) = 0.50.
    hdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [0.5, 0.0, 0.0005, 1.0]);
    let partial_hdr = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_only, (32, 32));
    let px_partial = partial_hdr[16 * 32 + 16];
    assert!(
        (0.47..=0.56).contains(&px_partial[0]),
        "shadow_strength=0.5 on full shadow must attenuate linearly to ~0.50: got {px_partial:?}"
    );

    // SkyLight remains unshadowed on shadowed BSP surfaces.
    hdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [1.0, 0.0, 0.0005, 1.0]);
    let mut sun_plus_sky = sun_only;
    sun_plus_sky.sky_upper = [0.4, 0.6, 0.8];
    sun_plus_sky.sky_lower = [0.4, 0.6, 0.8];
    let sky_in_shadow = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_plus_sky, (32, 32));
    let px_sky_sh = sky_in_shadow[16 * 32 + 16];
    // At N.z = 0: 0.25 * sky_upper + 0.25 * sky_lower = [0.20, 0.30, 0.40].
    assert!(
        (px_sky_sh[0] - 0.20).abs() < 0.03
            && (px_sky_sh[1] - 0.30).abs() < 0.03
            && (px_sky_sh[2] - 0.40).abs() < 0.03,
        "directional sun shadow must preserve indirect SkyLight hemisphere: got {px_sky_sh:?}"
    );

    // 4. Non-finite shadow params, clear_directional_shadow, and clear_directional_shadow_map all
    //    restore 1.0 sunlit fallback cleanly with zero NaN or validation errors.
    hdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [f32::NAN, 0.0, 0.0, 1.0]);
    assert_eq!(hdr_bsp.directional_shadow_params(), [0.0; 4]);
    let nan_hdr = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_only, (32, 32));
    assert!(
        nan_hdr[16 * 32 + 16][0] >= 0.98,
        "non-finite shadow params must fall back to 1.0 sunlit: got {:?}",
        nan_hdr[16 * 32 + 16]
    );

    hdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    hdr_bsp.clear_directional_shadow();
    assert!(hdr_bsp.has_directional_shadow_map());
    assert_eq!(hdr_bsp.directional_shadow_params(), [0.0; 4]);
    let cleared_hdr = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_only, (32, 32));
    assert!(
        cleared_hdr[16 * 32 + 16][0] >= 0.98,
        "clear_directional_shadow must restore 1.0 sunlit: got {:?}",
        cleared_hdr[16 * 32 + 16]
    );

    hdr_bsp.set_directional_shadow(constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    hdr_bsp.clear_directional_shadow_map(&device);
    assert!(!hdr_bsp.has_directional_shadow_map());
    assert_eq!(hdr_bsp.directional_shadow_params(), [0.0; 4]);
    let unbound_again_hdr = render_bsp_hdr(&device, &queue, &hdr_bsp, &cam_u, &sun_only, (32, 32));
    assert!(
        unbound_again_hdr[16 * 32 + 16][0] >= 0.98,
        "clear_directional_shadow_map must restore 1.0 sunlit fallback: got {:?}",
        unbound_again_hdr[16 * 32 + 16]
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}
