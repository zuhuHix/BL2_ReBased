//! Wave 22B #1 — Comprehensive Synthetic + Optional 4-Map E2E Parity Suite for
//! `bsp_draw.rs` Indoor `sun_occluded` & `terrain_draw.rs` Shadow/Lighting Parity:
//!   1. Uniform buffer 16-byte alignment & headless `wgpu` WGSL compilation validation for
//!      `bsp_wgsl_source()`, `terrain_wgsl_source()`, and `terrain_shadow_wgsl_source()`.
//!   2. Per-batch `derive_bsp_batch_sun_occluded`: explicit override, direct shadow-factor &
//!      distance-field shadowmap occlusion (including UV sub-rect & BC1 compressed textures),
//!      lightmap-only zero `DominantBouncemap` detection, outdoor BSP / sunlit lightmap
//!      preservation, and NaN/Inf safety.
//!   3. Headless GPU BSP parity: auto-derived indoor `sun_occluded` blocking direct sun + zeroing
//!      outdoor blue `SkyLight`, mixed-atlas per-surface `surface_sun_occluded`, and finite-guarded
//!      HDR radiance `clamp(..., 0.0, 4.0)` (both overbright and negative inputs).
//!   4. Terrain directional shadow uniform sanitization (`pack_terrain_directional_shadow_uniform`),
//!      unbound fallback, NaN/Inf bounds, `sanitize_terrain_lightmap_info` preserving `#1393`
//!      scales/UV transforms, and `effective_terrain_shadow_strength` double-darkening prevention.
//!   5. Headless GPU Terrain parity: unlightmapped patch receives linear dynamic shadows (`~188`
//!      sRGB on `rt_shadow = 0.5`), lightmapped patch suppresses redundant fallback dynamic sun
//!      shadow double-darkening + skips `is_static_baked` lights while preserving runtime dynamic
//!      lights, `#1375` `bCastDynamicShadow` counts, and finite `[0.0, 4.0]` HDR output.
//!   6. Optional `#[ignore = "requires local BL2 install"]` 4-map (`Glacial_P`, `SouthernShelf_P`,
//!      `Ice_P`, `Sanctuary_P`) BSP/Terrain parity audit.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). Synthetic fixtures only for default tests
//! (`AGENTS.md` Rule 9). Host-tuned indoor occlusion and fallback shadow thresholds remain
//! `UNVERIFIED` against live `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::bsp::{
    BspBatchOptions, BspSurfaceBatch, ModelPrefixPolicy, build_surface_batches,
    decode_model_native,
};
use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_assets::texture::{GpuTexture, TextureAsset};
use ow_core::units::Rotator;
use ow_host::bsp_draw::{
    BSP_DISTANCE_FIELD_HALF_WIDTH, BSP_LIGHTMAP_ZERO_SUN_EPS, BSP_SHADOW_FACTOR_OCCLUDED_EPS,
    BspCameraUniform, BspFogParams, BspLightingUniform, BspLightmapInput, BspMaterialInput,
    BspRenderer, BspShadowmapInput, CAMERA_UNIFORM_BYTES, LIGHTING_UNIFORM_BYTES,
    LIGHTMAP_UNIFORM_BYTES, MATERIAL_UNIFORM_BYTES, MIN_VERTEX_AO, SHADOW_UNIFORM_BYTES,
    bsp_wgsl_source, compute_bsp_vertex_ao, derive_bsp_batch_sun_occluded,
};
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::lighting::DynamicLight;
use ow_host::render::{DEPTH_FORMAT, LIGHTS_BUFFER_BYTES, SCENE_HDR_FORMAT};
use ow_host::terrain_draw::{
    TERRAIN_FRAME_UNIFORM_BYTES, TERRAIN_LAYER_PARAMS_BYTES, TERRAIN_SHADOW_UNIFORM_BYTES,
    TerrainCameraUniform, TerrainLightingUniform, TerrainLightmapInfo, TerrainRenderer,
    effective_terrain_shadow_strength, pack_terrain_directional_shadow_uniform,
    register_terrain_lightmap, sanitize_terrain_directional_shadow_params,
    sanitize_terrain_lightmap_info, terrain_shadow_wgsl_source, terrain_wgsl_source,
};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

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
    let package = Package::from_decoded(Default::default(), "synth_w22".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

/// Builds a synthetic horizontal split `TextureAsset` (`width x height`) whose left half
/// (`x < width / 2`) is `left_rgba` and right half (`x >= width / 2`) is `right_rgba`.
fn split_tex(
    name: &str,
    width: u32,
    height: u32,
    left_rgba: [u8; 4],
    right_rgba: [u8; 4],
) -> TextureAsset {
    let left_bgra = [left_rgba[2], left_rgba[1], left_rgba[0], left_rgba[3]];
    let right_bgra = [right_rgba[2], right_rgba[1], right_rgba[0], right_rgba[3]];
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[1]));
    let bytes = width * height * 4;
    payload.extend(words(&[0, bytes, bytes, 0]));
    for _y in 0..height {
        for x in 0..width {
            let px = if x < width / 2 { left_bgra } else { right_bgra };
            payload.extend_from_slice(&px);
        }
    }
    payload.extend(words(&[width, height]));
    b.add_export(class, name, payload);
    let package = Package::from_decoded(Default::default(), "synth_split".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

/// Builds a synthetic 4x4 BC1 (`PF_DXT1`) compressed texture filled with either solid black or white.
fn synthetic_bc1_tex(name: &str, white: bool) -> GpuTexture {
    let block: [u8; 8] = if white {
        // c0 = 0xFFFF (white), c1 = 0xFFFF (white), indices = 0
        [0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00]
    } else {
        // c0 = 0x0000 (black), c1 = 0x0000 (black), indices = 0
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
    };
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_DXT1", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[1]));
    payload.extend(words(&[0, 8, 8, 0]));
    payload.extend_from_slice(&block);
    payload.extend(words(&[4, 4]));
    b.add_export(class, name, payload);
    let package = Package::from_decoded(Default::default(), "synth_bc1".into(), b.build()).unwrap();
    ow_assets::texture::read_texture_for_gpu(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

/// Builds a synthetic vertical BSP wall at `x = 200` facing `-X` (toward a camera at the origin
/// looking along `+X`), spanning `Y in [-150, 150], Z in [-150, 150]`.
fn synthetic_bsp_wall_batches() -> Vec<BspSurfaceBatch> {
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
        "Model_Wave22BspWall".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat.Wave22BspWall".into())),
    )
    .unwrap();
    build_surface_batches(&model, &BspBatchOptions::default()).unwrap()
}

fn synthetic_terrain_wall(
    mesh_name: &str,
    cast_dynamic_shadow: bool,
    diffuse_path: &str,
) -> TerrainMesh {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, mesh_name, Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.bool_tag("bCastDynamicShadow", cast_dynamic_shadow));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), "synth_w22_terr".into(), b.build()).unwrap();
    let mut mesh = decode_terrain_mesh(&pkg, tref).unwrap();
    mesh.name = mesh_name.to_string();

    let positions = [
        [200.0f32, -150.0, -150.0],
        [200.0, 150.0, -150.0],
        [200.0, 150.0, 150.0],
        [200.0, -150.0, 150.0],
    ];
    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    mesh.vertices = (0..4)
        .map(|i| TerrainVertex {
            position: positions[i],
            normal: [-1.0, 0.0, 0.0],
            uv: uvs[i],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
        })
        .collect();
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    let mut layer = TerrainLayerInfo::new(0, "SynthW22Layer", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some(diffuse_path.to_string());
    mesh.layers = vec![layer];
    mesh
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

fn dark_terrain_lighting() -> TerrainLightingUniform {
    TerrainLightingUniform {
        sun_direction: [-1.0, 0.0, 0.0],
        sun_color: [0.0, 0.0, 0.0],
        sky_upper: [0.0, 0.0, 0.0],
        sky_lower: [0.0, 0.0, 0.0],
        exposure: 1.0,
        fog_color: [0.0, 0.0, 0.0],
        fog_start: 0.0,
        fog_end: 0.0,
        fog_max_opacity: 0.0,
        fog_height: ow_host::render::DEFAULT_FOG_HEIGHT,
        fog_height_falloff: 0.0,
        fog_density: 0.0,
        fog_inscatter_strength: 0.0,
        fog_is_slab: false,
        fog_extinction_distance: 100_000.0,
        fog_secondary: None,
        rim_color: None,
    }
}

/// Renders `BspRenderer` into `SCENE_HDR_FORMAT` (`Rgba16Float`) and returns linear `[f32; 4]`.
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
        label: Some("w22 bsp hdr color"),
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
        label: Some("w22 bsp hdr depth"),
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
    let row = u64::from(width) * 8;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w22 bsp hdr readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w22 bsp hdr pass"),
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
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..u64::from(height) {
        let row_start = (y * padded) as usize;
        for x in 0..usize::try_from(width).unwrap() {
            let off = row_start + x * 8;
            pixels.push([
                f16_to_f32(u16::from_le_bytes([data[off], data[off + 1]])),
                f16_to_f32(u16::from_le_bytes([data[off + 2], data[off + 3]])),
                f16_to_f32(u16::from_le_bytes([data[off + 4], data[off + 5]])),
                f16_to_f32(u16::from_le_bytes([data[off + 6], data[off + 7]])),
            ]);
        }
    }
    drop(data);
    readback.unmap();
    pixels
}

/// Renders `TerrainRenderer` into `SCENE_HDR_FORMAT` (`Rgba16Float`) and returns linear `[f32; 4]`.
fn render_terrain_hdr(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &TerrainRenderer,
    camera: &TerrainCameraUniform,
    lighting: &TerrainLightingUniform,
    size: (u32, u32),
) -> Vec<[f32; 4]> {
    let (width, height) = size;
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w22 terrain hdr color"),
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
        label: Some("w22 terrain hdr depth"),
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
    let row = u64::from(width) * 8;
    let align = u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let padded = row.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w22 terrain hdr readback"),
        size: padded * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w22 terrain hdr pass"),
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
        renderer.draw(queue, &mut pass, camera, lighting).unwrap();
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
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..u64::from(height) {
        let row_start = (y * padded) as usize;
        for x in 0..usize::try_from(width).unwrap() {
            let off = row_start + x * 8;
            pixels.push([
                f16_to_f32(u16::from_le_bytes([data[off], data[off + 1]])),
                f16_to_f32(u16::from_le_bytes([data[off + 2], data[off + 3]])),
                f16_to_f32(u16::from_le_bytes([data[off + 4], data[off + 5]])),
                f16_to_f32(u16::from_le_bytes([data[off + 6], data[off + 7]])),
            ]);
        }
    }
    drop(data);
    readback.unmap();
    pixels
}

/// Builds a 2x2 split `Depth32Float` shadow map whose left column (`x = 0`) has `left_depth` and
/// right column (`x = 1`) has `right_depth`.
fn build_split_shadow_map(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    left_depth: f32,
    right_depth: f32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w22 split shadow depth"),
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
        label: Some("w22 split depth fill"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let empty_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w22 split depth pl"),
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
    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w22 fill split shadow"),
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
    }
    queue.submit([enc.finish()]);

    let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("w22 linear cmp shadow sampler"),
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

#[test]
fn bsp_and_terrain_wgsl_compile_and_uniform_layouts_are_16_byte_aligned() {
    // 1. Every uniform buffer layout across BSP & Terrain must be strictly 16-byte aligned.
    for (name, bytes) in [
        ("BSP CAMERA_UNIFORM_BYTES", CAMERA_UNIFORM_BYTES),
        ("BSP LIGHTING_UNIFORM_BYTES", LIGHTING_UNIFORM_BYTES),
        ("BSP SHADOW_UNIFORM_BYTES", SHADOW_UNIFORM_BYTES),
        ("BSP MATERIAL_UNIFORM_BYTES", MATERIAL_UNIFORM_BYTES),
        ("BSP LIGHTMAP_UNIFORM_BYTES", LIGHTMAP_UNIFORM_BYTES),
        ("TERRAIN FRAME_UNIFORM_BYTES", TERRAIN_FRAME_UNIFORM_BYTES),
        ("TERRAIN LAYER_PARAMS_BYTES", TERRAIN_LAYER_PARAMS_BYTES),
        ("TERRAIN SHADOW_UNIFORM_BYTES", TERRAIN_SHADOW_UNIFORM_BYTES),
        ("SHARED LIGHTS_BUFFER_BYTES", LIGHTS_BUFFER_BYTES as usize),
    ] {
        assert_eq!(
            bytes % 16,
            0,
            "{name} ({bytes} bytes) must be 16-byte aligned for WGSL uniform buffers"
        );
    }

    // 2. Key WGSL parity invariants (BasePass-only [0.0, 4.0] clamp + additive HDR safety ceiling 16.0).
    let bsp_wgsl = bsp_wgsl_source();
    assert!(bsp_wgsl.contains("let surface_sun_occluded = sun_occluded || surface_sm_occluded || surface_lm_zero_sun;"));
    assert!(bsp_wgsl.contains("let base_pass = clamp(albedo_rgb * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));"));
    assert!(bsp_wgsl.contains("let lit_rgb = clamp(base_pass + albedo_rgb * additive_light + spec_out, vec3<f32>(0.0), vec3<f32>(16.0));"));
    assert!(bsp_wgsl.contains("clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(16.0))"));

    let terrain_wgsl = terrain_wgsl_source();
    assert!(terrain_wgsl.contains("let eff_shadow_strength = clamp(shadow_u.shadow_params.x, 0.0, 1.0) * static_weight;"));
    assert!(terrain_wgsl.contains("let base_pass = clamp(safe_albedo * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));"));
    assert!(terrain_wgsl.contains("var lit = clamp(base_pass + safe_albedo * additive_light, vec3<f32>(0.0), vec3<f32>(16.0));"));
    assert!(terrain_wgsl.contains("clamp(diffuse_add, vec3<f32>(0.0), vec3<f32>(16.0))"));

    let terrain_shadow_wgsl = terrain_shadow_wgsl_source();
    assert!(terrain_shadow_wgsl.contains("fn vs_shadow_terrain("));

    // 3. Headless wgpu/Naga compilation validation with zero errors.
    let Some((device, _queue, errors)) = headless_gpu() else {
        return;
    };
    let _bsp_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w22 bsp wgsl validation"),
        source: wgpu::ShaderSource::Wgsl(bsp_wgsl.into()),
    });
    let _terrain_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w22 terrain wgsl validation"),
        source: wgpu::ShaderSource::Wgsl(terrain_wgsl.into()),
    });
    let _terrain_shadow_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w22 terrain shadow wgsl validation"),
        source: wgpu::ShaderSource::Wgsl(terrain_shadow_wgsl.into()),
    });
    assert_no_gpu_errors(&errors);
}

#[test]
fn bsp_derive_sun_occluded_handles_shadowmaps_lightmaps_subrects_bc1_and_nan_guards() {
    let wall = &synthetic_bsp_wall_batches()[0];

    // 1. Unlightmapped outdoor BSP stays false; explicit override stays true.
    let outdoor = BspMaterialInput::fallback_neutral();
    assert!(!derive_bsp_batch_sun_occluded(&outdoor, Some(wall)));
    assert!(!outdoor.effective_sun_occluded(Some(wall)));

    let explicit = BspMaterialInput::fallback_neutral().with_sun_occluded(true);
    assert!(derive_bsp_batch_sun_occluded(&explicit, Some(wall)));

    // 2. Direct shadow-factor shadowmap (threshold = BSP_SHADOW_FACTOR_OCCLUDED_EPS = 0.02).
    assert!((BSP_SHADOW_FACTOR_OCCLUDED_EPS - 0.02).abs() < 1e-6);
    let sm_factor_occ = BspMaterialInput::fallback_neutral().with_shadowmap(
        BspShadowmapInput::from_rgba(solid_tex("SmFac0", [0, 0, 0, 255]), [1.0, 1.0], [0.0, 0.0], true),
    );
    assert!(derive_bsp_batch_sun_occluded(&sm_factor_occ, Some(wall)));

    let sm_factor_lit = BspMaterialInput::fallback_neutral().with_shadowmap(
        BspShadowmapInput::from_rgba(solid_tex("SmFac200", [200, 200, 200, 255]), [1.0, 1.0], [0.0, 0.0], true),
    );
    assert!(!derive_bsp_batch_sun_occluded(&sm_factor_lit, Some(wall)));

    // 3. Distance-field shadowmap (threshold = 0.5 - BSP_DISTANCE_FIELD_HALF_WIDTH = 0.45 -> <= 114/255).
    assert!((0.5 - BSP_DISTANCE_FIELD_HALF_WIDTH - 0.45).abs() < 1e-6);
    let sm_sdf_occ = BspMaterialInput::fallback_neutral().with_shadowmap(
        BspShadowmapInput::from_rgba(solid_tex("SmSdf114", [114, 114, 114, 255]), [1.0, 1.0], [0.0, 0.0], false),
    );
    assert!(derive_bsp_batch_sun_occluded(&sm_sdf_occ, Some(wall)));

    let sm_sdf_penumbra = BspMaterialInput::fallback_neutral().with_shadowmap(
        BspShadowmapInput::from_rgba(solid_tex("SmSdf128", [128, 128, 128, 255]), [1.0, 1.0], [0.0, 0.0], false),
    );
    assert!(!derive_bsp_batch_sun_occluded(&sm_sdf_penumbra, Some(wall)));

    // 4. Split shadowmap atlas (left 0 = indoor, right 255 = outdoor) with per-batch UV sub-rects.
    let split_sm = split_tex("SmAtlasSplit", 16, 4, [0, 0, 0, 255], [255, 255, 255, 255]);
    let indoor_rect = BspMaterialInput::fallback_neutral()
        .with_shadowmap(BspShadowmapInput::from_rgba(
            split_sm.clone(),
            [0.25, 1.0],
            [0.0, 0.0],
            false,
        ))
        .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    assert!(
        derive_bsp_batch_sun_occluded(&indoor_rect, Some(wall)),
        "indoor sub-rect [0..0.25] of split shadowmap atlas must derive sun_occluded=true"
    );

    let outdoor_rect = BspMaterialInput::fallback_neutral()
        .with_shadowmap(BspShadowmapInput::from_rgba(
            split_sm.clone(),
            [0.25, 1.0],
            [0.75, 0.0],
            false,
        ))
        .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    assert!(
        !derive_bsp_batch_sun_occluded(&outdoor_rect, Some(wall)),
        "outdoor sub-rect [0.75..1.0] of split shadowmap atlas must remain sun_occluded=false"
    );

    let mixed_full = BspMaterialInput::fallback_neutral()
        .with_shadowmap(BspShadowmapInput::from_rgba(
            split_sm,
            [1.0, 1.0],
            [0.0, 0.0],
            false,
        ))
        .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    assert!(
        !derive_bsp_batch_sun_occluded(&mixed_full, Some(wall)),
        "mixed outdoor+indoor atlas batch must NOT falsely set batch-wide sun_occluded"
    );

    // 5. BC1 compressed shadowmap (black = occluded, white = sunlit).
    let bc1_occ = BspMaterialInput::fallback_neutral().with_shadowmap(
        BspShadowmapInput::from_gpu_texture(
            synthetic_bc1_tex("Synth.Bc1ShadowBlack", false),
            [1.0, 1.0],
            [0.0, 0.0],
            false,
        ),
    );
    assert!(derive_bsp_batch_sun_occluded(&bc1_occ, Some(wall)));

    let bc1_lit = BspMaterialInput::fallback_neutral().with_shadowmap(
        BspShadowmapInput::from_gpu_texture(
            synthetic_bc1_tex("Synth.Bc1ShadowWhite", true),
            [1.0, 1.0],
            [0.0, 0.0],
            false,
        ),
    );
    assert!(!derive_bsp_batch_sun_occluded(&bc1_lit, Some(wall)));

    // 6. Lightmap without shadowmap: zero DominantBouncemap (c1) -> occluded; sunlit c1 -> lit.
    assert!(BSP_LIGHTMAP_ZERO_SUN_EPS > 0.0);
    let lm_c0_only = BspMaterialInput::fallback_neutral().with_lightmap(
        BspLightmapInput::from_rgba(
            Some(solid_tex("LmC0Warm", [200, 140, 60, 255])),
            None,
            [0.8, 0.8, 0.8],
            [0.0, 0.0, 0.0],
            [1.0, 1.0],
            [0.0, 0.0],
        ),
    );
    assert!(derive_bsp_batch_sun_occluded(&lm_c0_only, Some(wall)));

    let lm_c1_black = BspMaterialInput::fallback_neutral().with_lightmap(
        BspLightmapInput::from_rgba(
            Some(solid_tex("LmC0Warm2", [200, 140, 60, 255])),
            Some(solid_tex("LmC1Black", [0, 0, 0, 255])),
            [0.8, 0.8, 0.8],
            [1.0, 1.0, 1.0],
            [1.0, 1.0],
            [0.0, 0.0],
        ),
    );
    assert!(derive_bsp_batch_sun_occluded(&lm_c1_black, Some(wall)));

    let lm_c1_sunlit = BspMaterialInput::fallback_neutral().with_lightmap(
        BspLightmapInput::from_rgba(
            Some(solid_tex("LmC0Outdoor", [120, 150, 180, 255])),
            Some(solid_tex("LmC1Sunlit", [180, 160, 120, 255])),
            [0.8, 0.8, 0.8],
            [0.9, 0.85, 0.75],
            [1.0, 1.0],
            [0.0, 0.0],
        ),
    );
    assert!(!derive_bsp_batch_sun_occluded(&lm_c1_sunlit, Some(wall)));

    // 7. Lit shadowmap takes precedence over absent c1 (never breaks sunlit shadowmapped BSP).
    let lm_with_lit_sm = lm_c0_only.clone().with_shadowmap(
        BspShadowmapInput::from_rgba(
            solid_tex("SmOverrideLit", [255, 255, 255, 255]),
            [1.0, 1.0],
            [0.0, 0.0],
            false,
        ),
    );
    assert!(!derive_bsp_batch_sun_occluded(&lm_with_lit_sm, Some(wall)));

    // 8. Non-finite UV scale/bias or lightmap scale safely returns false without panicking.
    let bad_sm = BspMaterialInput::fallback_neutral().with_shadowmap(
        BspShadowmapInput::from_rgba(
            solid_tex("SmNan", [0, 0, 0, 255]),
            [f32::NAN, 1.0],
            [0.0, 0.0],
            false,
        ),
    );
    assert!(!derive_bsp_batch_sun_occluded(&bad_sm, Some(wall)));

    let bad_lm = BspMaterialInput::fallback_neutral().with_lightmap(
        BspLightmapInput::from_rgba(
            Some(solid_tex("LmNanC0", [100, 100, 100, 255])),
            Some(solid_tex("LmNanC1", [0, 0, 0, 255])),
            [1.0, 1.0, 1.0],
            [f32::INFINITY, 0.0, 0.0],
            [1.0, 1.0],
            [0.0, 0.0],
        ),
    );
    assert!(!derive_bsp_batch_sun_occluded(&bad_lm, Some(wall)));
}

#[test]
fn bsp_gpu_derived_indoor_sun_occluded_mixed_atlas_and_hdr_clamp_bounds() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let batches = synthetic_bsp_wall_batches();
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(48, 48).unwrap();
    let cam_u = BspCameraUniform::new(vp, cam.position);

    let mut outdoor_sun_sky = dark_bsp_lighting();
    outdoor_sun_sky.sun_direction = [-1.0, 0.0, 0.0];
    outdoor_sun_sky.sun_color = [1.5, 1.2, 0.9];
    outdoor_sun_sky.sky_upper = [0.15, 0.45, 1.80];
    outdoor_sun_sky.sky_lower = [0.10, 0.30, 1.20];

    // 1. Auto-derived sun_occluded from cooked black SDF shadowmap (note: mat.sun_occluded is
    //    NOT set explicitly — left at default false!). Must block direct sun AND zero outdoor
    //    cobalt-blue SkyLight bleed, while still letting indoor dynamic lights illuminate.
    let mut derived_sm_bsp =
        BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
            BspMaterialInput::new(
                Some(solid_tex("W22WhiteWall", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
            .with_shadowmap(BspShadowmapInput::from_rgba(
                solid_tex("W22BlackSdf", [64, 64, 64, 255]),
                [1.0, 1.0],
                [0.0, 0.0],
                false,
            ))
        })
        .unwrap();
    assert_eq!(derived_sm_bsp.batch_sun_occluded(0), Some(true));
    assert_eq!(derived_sm_bsp.sun_occluded_batch_count(), 1);
    assert_eq!(derived_sm_bsp.stats().sun_occluded_batches, 1);

    let occ_hdr = render_bsp_hdr(&device, &queue, &derived_sm_bsp, &cam_u, &outdoor_sun_sky, (48, 48));
    let px_occ = occ_hdr[24 * 48 + 24];
    assert!(
        px_occ[0] <= 1e-4 && px_occ[1] <= 1e-4 && px_occ[2] <= 1e-4,
        "auto-derived shadowmap-occluded indoor BSP must block sun & outdoor blue SkyLight: {px_occ:?}"
    );

    let warm_lamp = DynamicLight::point(
        "W22IndoorLamp",
        [120.0, 0.0, 0.0],
        [1.0, 0.50, 0.10],
        2.5,
        450.0,
    );
    derived_sm_bsp.set_dynamic_lights(&queue, &[warm_lamp]);
    let lamp_hdr = render_bsp_hdr(&device, &queue, &derived_sm_bsp, &cam_u, &outdoor_sun_sky, (48, 48));
    let px_lamp = lamp_hdr[24 * 48 + 24];
    assert!(
        px_lamp[0] > 0.50 && px_lamp[0] > px_lamp[2] * 5.0,
        "indoor dynamic point light must illuminate auto-derived sun_occluded BSP: {px_lamp:?}"
    );

    // 2. Auto-derived sun_occluded from cooked lightmap with warm c0 and zero c1 (no shadowmap).
    let derived_lm_bsp =
        BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
            BspMaterialInput::new(
                Some(solid_tex("W22WhiteLm", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
            .with_lightmap(BspLightmapInput::from_rgba(
                Some(solid_tex("W22WarmC0", [200, 130, 50, 255])),
                Some(solid_tex("W22ZeroC1", [0, 0, 0, 255])),
                [0.6, 0.6, 0.6],
                [1.0, 1.0, 1.0],
                [1.0, 1.0],
                [0.0, 0.0],
            ))
            .with_lightmap_uvs(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
        })
        .unwrap();
    assert_eq!(derived_lm_bsp.batch_sun_occluded(0), Some(true));
    let lm_hdr = render_bsp_hdr(&device, &queue, &derived_lm_bsp, &cam_u, &outdoor_sun_sky, (48, 48));
    let px_lm = lm_hdr[24 * 48 + 24];
    // Warm c0 (~[0.47, 0.30, 0.12]) with zero direct sun (~1.5 would push R > 1.8!).
    assert!(
        px_lm[0] > 0.35 && px_lm[0] < 0.70 && px_lm[0] > px_lm[2] * 2.0,
        "auto-derived zero-c1 indoor lightmap must keep warm c0 and block direct sun: {px_lm:?}"
    );

    // 3. Mixed-atlas batch: left half of c1 is black (indoor), right half is sunlit (outdoor).
    //    Batch-wide sun_occluded stays false, while per-fragment `surface_sun_occluded` blocks
    //    direct sun on the left (indoor) half and passes full direct sun on the right (outdoor) half!
    //    Wall vertex order in `synthetic_bsp_wall_batches`:
    //    Y = -150 (left in view) -> u = 0.0, Y = +150 (right in view) -> u = 1.0.
    let split_c1 = split_tex("W22SplitC1", 16, 4, [0, 0, 0, 255], [200, 200, 200, 255]);
    let mixed_lm_bsp =
        BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
            BspMaterialInput::new(
                Some(solid_tex("W22MixedWall", [255, 255, 255, 255])),
                None,
                [1.0, 1.0, 1.0],
            )
            .with_lightmap(BspLightmapInput::from_rgba(
                Some(solid_tex("W22MixedC0", [40, 40, 40, 255])),
                Some(split_c1.clone()),
                [0.5, 0.5, 0.5],
                [0.5, 0.5, 0.5],
                [1.0, 1.0],
                [0.0, 0.0],
            ))
            .with_lightmap_uvs(vec![[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]])
        })
        .unwrap();
    assert_eq!(
        mixed_lm_bsp.batch_sun_occluded(0),
        Some(false),
        "mixed outdoor+indoor atlas must stay batch sun_occluded=false"
    );
    let mut strong_sun = dark_bsp_lighting();
    strong_sun.sun_direction = [-1.0, 0.0, 0.0];
    strong_sun.sun_color = [1.4, 1.4, 1.4];
    let mixed_hdr = render_bsp_hdr(&device, &queue, &mixed_lm_bsp, &cam_u, &strong_sun, (48, 48));
    let px_left = mixed_hdr[24 * 48 + 12];
    let px_right = mixed_hdr[24 * 48 + 36];
    assert!(
        px_left[0] < 0.20 && px_right[0] > 1.20,
        "mixed atlas must occlude direct sun on indoor half (left={px_left:?}) and pass sun on outdoor half (right={px_right:?})"
    );

    // 4. Finite-guarded HDR radiance bounds: BasePass-only clamp `[0.0, 4.0]`, additive sun
    // headroom capped at finite safety ceiling `16.0` (`>= TonemapperRange = 14.0`; UNVERIFIED),
    // and negative lights clamped to `0.0`.
    let plain_bsp = BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &batches, |_| {
        BspMaterialInput::new(
            Some(solid_tex("W22ClampWall", [255, 255, 255, 255])),
            None,
            [1.0, 1.0, 1.0],
        )
    })
    .unwrap();
    let mut huge_sky = dark_bsp_lighting();
    huge_sky.sky_upper = [20.0, 20.0, 20.0];
    huge_sky.sky_lower = [20.0, 20.0, 20.0];
    let sky_hdr = render_bsp_hdr(&device, &queue, &plain_bsp, &cam_u, &huge_sky, (48, 48));
    let px_sky = sky_hdr[24 * 48 + 24];
    for c in &px_sky[..3] {
        assert!(c.is_finite() && *c >= 0.0 && *c <= 4.005, "BSP BasePass upper clamp violated: {px_sky:?}");
        assert!((*c - 4.0).abs() < 0.05, "expected clamped 4.0 BasePass radiance, got {px_sky:?}");
    }
    let mut huge_sun = dark_bsp_lighting();
    huge_sun.sun_color = [20.0, 20.0, 20.0];
    let huge_hdr = render_bsp_hdr(&device, &queue, &plain_bsp, &cam_u, &huge_sun, (48, 48));
    let px_huge = huge_hdr[24 * 48 + 24];
    for c in &px_huge[..3] {
        assert!(c.is_finite() && *c >= 0.0 && *c <= 16.02, "BSP HDR safety ceiling violated: {px_huge:?}");
        assert!((*c - 16.0).abs() < 0.1, "expected clamped 16.0 additive HDR ceiling, got {px_huge:?}");
    }

    let mut neg_light = dark_bsp_lighting();
    neg_light.sun_color = [-5.0, -3.0, -1.0];
    neg_light.sky_upper = [-2.0, -2.0, -2.0];
    neg_light.sky_lower = [-2.0, -2.0, -2.0];
    let neg_hdr = render_bsp_hdr(&device, &queue, &plain_bsp, &cam_u, &neg_light, (48, 48));
    let px_neg = neg_hdr[24 * 48 + 24];
    for c in &px_neg[..3] {
        assert!(c.is_finite() && *c >= 0.0 && *c <= 1e-4, "negative lighting must clamp cleanly to 0.0: {px_neg:?}");
    }

    assert_no_gpu_errors(&errors);
}

#[test]
fn terrain_shadow_uniform_sanitization_lightmap_gating_and_nan_guards() {
    let vp = Mat4 {
        cols: [
            [0.5, 0.0, 0.0, 0.0],
            [0.0, 0.5, 0.0, 0.0],
            [0.0, 0.0, 0.5, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    };

    // 1. Unbound directional shadow map degrades to inactive [0; 4] (1.0 sunlit fallback).
    let unbound = pack_terrain_directional_shadow_uniform(&vp, [1.0, 0.002, 1.0 / 2048.0, 1.0], false);
    assert_eq!(unbound.len(), TERRAIN_SHADOW_UNIFORM_BYTES);
    assert_eq!(read_f32_le(&unbound, 64), 0.0);
    assert_eq!(read_f32_le(&unbound, 76), 0.0);

    // 2. Bound valid params clamp strength to 0..=1 and bias/inv_dim >= 0.
    let bound = pack_terrain_directional_shadow_uniform(&vp, [1.8, -0.05, 1.0 / 1024.0, 1.0], true);
    assert_eq!(read_f32_le(&bound, 0), 0.5);
    assert_eq!(read_f32_le(&bound, 64), 1.0);
    assert_eq!(read_f32_le(&bound, 68), 0.0);
    assert!((read_f32_le(&bound, 72) - 1.0 / 1024.0).abs() < 1e-7);
    assert_eq!(read_f32_le(&bound, 76), 1.0);

    // 3. Non-finite matrix or params degrade safely to inactive [0; 4] with zero NaN/Inf.
    let mut bad_vp = vp;
    bad_vp.cols[2][1] = f32::NAN;
    assert_eq!(
        sanitize_terrain_directional_shadow_params(&bad_vp, [1.0, 0.001, 0.001, 1.0], true).1,
        [0.0; 4]
    );
    assert_eq!(
        sanitize_terrain_directional_shadow_params(&vp, [0.8, f32::INFINITY, 0.001, 1.0], true).1,
        [0.0; 4]
    );
    assert_eq!(
        sanitize_terrain_directional_shadow_params(&vp, [0.0, 0.001, 0.001, 1.0], true).1,
        [0.0; 4]
    );

    // 4. `effective_terrain_shadow_strength` gates fallback dynamic shadows by `1 - lm_coverage`.
    assert!((effective_terrain_shadow_strength(1.0, 0.0) - 1.0).abs() < 1e-6);
    assert!((effective_terrain_shadow_strength(0.8, 0.0) - 0.8).abs() < 1e-6);
    assert!((effective_terrain_shadow_strength(1.0, 0.5) - 0.5).abs() < 1e-6);
    assert_eq!(effective_terrain_shadow_strength(1.0, 1.0), 0.0);
    assert_eq!(effective_terrain_shadow_strength(f32::NAN, 0.0), 0.0);
    assert!((effective_terrain_shadow_strength(0.75, f32::NAN) - 0.75).abs() < 1e-6);

    // 5. `sanitize_terrain_lightmap_info` keeps valid #1393 scales/UVs verbatim and rejects NaN/Inf.
    let valid_lm = TerrainLightmapInfo {
        lm0_path: "SynthPkg:Synth.Lm0".into(),
        lm1_path: "SynthPkg:Synth.Lm1".into(),
        shadow_path: Some("SynthPkg:Synth.Sh0".into()),
        shadow_factor: false,
        lm_scale_0: [0.7279, 0.5839, 0.7042],
        lm_scale_1: [0.45, 0.42, 0.39],
        lm_uv_scale_bias: [0.0078, 0.0078, 0.258, 0.133],
        sh_uv_scale_bias: [0.0078, 0.0078, 0.258, 0.133],
    };
    assert_eq!(sanitize_terrain_lightmap_info(&valid_lm), Some(valid_lm.clone()));

    let mut nan_scale = valid_lm.clone();
    nan_scale.lm_scale_0[1] = f32::NAN;
    assert_eq!(sanitize_terrain_lightmap_info(&nan_scale), None);

    let mut neg_scale = valid_lm.clone();
    neg_scale.lm_scale_1[0] = -0.1;
    assert_eq!(sanitize_terrain_lightmap_info(&neg_scale), None);

    let mut inf_uv = valid_lm.clone();
    inf_uv.lm_uv_scale_bias[2] = f32::INFINITY;
    assert_eq!(sanitize_terrain_lightmap_info(&inf_uv), None);

    let mut empty_path = valid_lm;
    empty_path.lm0_path = "   ".into();
    assert_eq!(sanitize_terrain_lightmap_info(&empty_path), None);
}

#[test]
fn terrain_gpu_lightmap_shadow_gating_unbound_fallback_and_bcast_parity() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let cam_u = TerrainCameraUniform {
        view_proj: vp,
        camera_pos: [0.0, 0.0, 0.0],
    };
    let mut sun_only = dark_terrain_lighting();
    sun_only.sun_direction = [-1.0, 0.0, 0.0];
    sun_only.sun_color = [1.0, 1.0, 1.0];

    let constant_mid_shadow_vp = Mat4 {
        cols: [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    };
    let (_split_tex, split_view, split_sampler) = build_split_shadow_map(&device, &queue, 0.1, 0.9);

    // 1. Unlightmapped terrain mesh (`cast_dynamic_shadow = true`):
    //    - Unbound directional shadow stays 1.0 sunlit even if update_directional_shadow is called;
    //    - Bound split shadow map attenuates linearly to ~0.50;
    //    - Non-finite shadow params or clear_directional_shadow_map restore 1.0 sunlit cleanly!
    let unlit_mesh = synthetic_terrain_wall("Terrain_W22_Unlightmapped", true, "W22Snow_Dif");
    let mut tex_cb = |path: &str| -> Result<TextureAsset, String> {
        match path {
            "W22Snow_Dif" => Ok(solid_tex(path, [255, 255, 255, 255])),
            "W22Lm0" => Ok(solid_tex(path, [180, 180, 180, 255])),
            "W22Lm1" => Ok(solid_tex(path, [120, 120, 120, 255])),
            "W22Sh0" => Ok(solid_tex(path, [255, 255, 255, 255])),
            other => Err(format!("absent {other}")),
        }
    };
    let mut unlit_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        SCENE_HDR_FORMAT,
        std::slice::from_ref(&unlit_mesh),
        &mut tex_cb,
    )
    .unwrap();
    assert!(!unlit_renderer.mesh_has_lightmap(0));
    assert!(!unlit_renderer.mesh_has_baked_shadowmap(0));
    assert!(unlit_renderer.mesh_casts_dynamic_shadow(0));
    assert_eq!(unlit_renderer.shadow_caster_mesh_count(), 1);
    assert_eq!(unlit_renderer.lightmapped_mesh_count(), 0);
    assert!(!unlit_renderer.has_directional_shadow_map());

    // Unbound update must NOT darken to uninitialized fallback depth.
    unlit_renderer.update_directional_shadow(&queue, &constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    let hdr_unbound = render_terrain_hdr(&device, &queue, &unlit_renderer, &cam_u, &sun_only, (32, 32));
    assert!(
        hdr_unbound[16 * 32 + 16][0] >= 0.98,
        "unbound terrain dir_shadow_map must keep 1.0 sunlit fallback: {:?}",
        hdr_unbound[16 * 32 + 16]
    );

    // Binding split shadow map produces exact linear 0.50 attenuation.
    unlit_renderer.set_directional_shadow_map(&device, &split_view, &split_sampler);
    assert!(unlit_renderer.has_directional_shadow_map());
    unlit_renderer.update_directional_shadow(&queue, &constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    let hdr_half = render_terrain_hdr(&device, &queue, &unlit_renderer, &cam_u, &sun_only, (32, 32));
    let px_half = hdr_half[16 * 32 + 16];
    assert!(
        (0.47..=0.55).contains(&px_half[0]),
        "unlightmapped terrain with rt_shadow=0.5 must attenuate linearly to ~0.50: {px_half:?}"
    );

    // Non-finite shadow params degrade safely to 1.0 sunlit (zero NaN).
    unlit_renderer.update_directional_shadow(&queue, &constant_mid_shadow_vp, [f32::NAN, 0.0, 0.0, 1.0]);
    let hdr_nan = render_terrain_hdr(&device, &queue, &unlit_renderer, &cam_u, &sun_only, (32, 32));
    assert!(
        hdr_nan[16 * 32 + 16][0].is_finite() && hdr_nan[16 * 32 + 16][0] >= 0.98,
        "non-finite terrain shadow params must fall back cleanly to 1.0 sunlit: {:?}",
        hdr_nan[16 * 32 + 16]
    );

    // Re-enable shadow then clear_directional_shadow_map restores 1.0 sunlit cleanly.
    unlit_renderer.update_directional_shadow(&queue, &constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    unlit_renderer.clear_directional_shadow_map(&device, &queue);
    assert!(!unlit_renderer.has_directional_shadow_map());
    let hdr_cleared = render_terrain_hdr(&device, &queue, &unlit_renderer, &cam_u, &sun_only, (32, 32));
    assert!(
        hdr_cleared[16 * 32 + 16][0] >= 0.98,
        "clear_directional_shadow_map must restore 1.0 sunlit: {:?}",
        hdr_cleared[16 * 32 + 16]
    );

    // 2. Already-lightmapped terrain mesh (`cast_dynamic_shadow = false`, cooked lightmap + shadowmap):
    //    Suppresses redundant fallback dynamic sun shadow double-darkening in `fs_main` AND skips
    //    `is_static_baked` point lights while still receiving runtime dynamic point lights!
    let lm_mesh = synthetic_terrain_wall("Terrain_W22_Lightmapped", false, "W22Snow_Dif");
    register_terrain_lightmap(
        &lm_mesh.name,
        lm_mesh.vertices.len(),
        TerrainLightmapInfo {
            lm0_path: "W22Lm0".into(),
            lm1_path: "W22Lm1".into(),
            shadow_path: Some("W22Sh0".into()),
            shadow_factor: false,
            lm_scale_0: [0.7279, 0.5839, 0.7042],
            lm_scale_1: [0.4, 0.4, 0.4],
            lm_uv_scale_bias: [1.0, 1.0, 0.0, 0.0],
            sh_uv_scale_bias: [1.0, 1.0, 0.0, 0.0],
        },
    );
    let mut lm_renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        SCENE_HDR_FORMAT,
        std::slice::from_ref(&lm_mesh),
        &mut tex_cb,
    )
    .unwrap();
    assert!(lm_renderer.mesh_has_lightmap(0));
    assert!(lm_renderer.mesh_has_baked_shadowmap(0));
    assert!(!lm_renderer.mesh_casts_dynamic_shadow(0));
    assert_eq!(lm_renderer.shadow_caster_mesh_count(), 0);
    assert_eq!(lm_renderer.lightmapped_mesh_count(), 1);
    assert_eq!(lm_renderer.baked_shadowmap_mesh_count(), 1);

    lm_renderer.set_directional_shadow_map(&device, &split_view, &split_sampler);
    lm_renderer.update_directional_shadow(&queue, &constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);
    let hdr_lm_no_double = render_terrain_hdr(&device, &queue, &lm_renderer, &cam_u, &sun_only, (32, 32));
    let px_lm_sh = hdr_lm_no_double[16 * 32 + 16];
    assert!(
        px_lm_sh[0] >= 0.98,
        "already-lightmapped terrain patch must suppress redundant fallback dynamic sun shadow double-darkening: {px_lm_sh:?}"
    );

    // Baked static point light skips lightmapped terrain in `fs_main`; runtime dynamic light works!
    let dark = dark_terrain_lighting();
    let mut static_lamp = DynamicLight::point(
        "W22StaticBakedLamp",
        [120.0, 0.0, 0.0],
        [1.0, 0.2, 0.1],
        3.0,
        450.0,
    );
    static_lamp.is_static_baked = true;
    lm_renderer.set_dynamic_lights(&queue, &[static_lamp]);
    let hdr_static_skip = render_terrain_hdr(&device, &queue, &lm_renderer, &cam_u, &dark, (32, 32));
    assert!(
        hdr_static_skip[16 * 32 + 16][0] <= 1e-4,
        "baked static point light must skip lightmapped terrain in fs_main: {:?}",
        hdr_static_skip[16 * 32 + 16]
    );

    let runtime_lamp = DynamicLight::point(
        "W22RuntimeLamp",
        [120.0, 0.0, 0.0],
        [1.0, 0.4, 0.1],
        3.0,
        450.0,
    );
    lm_renderer.set_dynamic_lights(&queue, &[runtime_lamp]);
    let hdr_runtime = render_terrain_hdr(&device, &queue, &lm_renderer, &cam_u, &dark, (32, 32));
    assert!(
        hdr_runtime[16 * 32 + 16][0] > 0.60,
        "runtime dynamic point light must illuminate lightmapped terrain in fs_main: {:?}",
        hdr_runtime[16 * 32 + 16]
    );

    // 3. Finite-guarded HDR bounds: BasePass-only `[0.0, 4.0]`, additive sun headroom capped at
    // finite safety ceiling `16.0` (`>= TonemapperRange = 14.0`; UNVERIFIED), and negative `0.0`.
    let mut huge_sky = dark_terrain_lighting();
    huge_sky.sky_upper = [20.0, 20.0, 20.0];
    huge_sky.sky_lower = [20.0, 20.0, 20.0];
    let hdr_sky = render_terrain_hdr(&device, &queue, &unlit_renderer, &cam_u, &huge_sky, (32, 32));
    for c in &hdr_sky[16 * 32 + 16][..3] {
        assert!(c.is_finite() && (*c - 4.0).abs() < 0.05, "terrain BasePass upper clamp violated: {:?}", hdr_sky[16 * 32 + 16]);
    }
    let mut huge_sun = dark_terrain_lighting();
    huge_sun.sun_color = [20.0, 20.0, 20.0];
    let hdr_huge = render_terrain_hdr(&device, &queue, &unlit_renderer, &cam_u, &huge_sun, (32, 32));
    for c in &hdr_huge[16 * 32 + 16][..3] {
        assert!(c.is_finite() && *c <= 16.02 && (*c - 16.0).abs() < 0.1, "terrain HDR safety ceiling violated: {:?}", hdr_huge[16 * 32 + 16]);
    }
    let mut neg_sun = dark_terrain_lighting();
    neg_sun.sun_color = [-4.0, -2.0, -1.0];
    neg_sun.sky_upper = [-1.0, -1.0, -1.0];
    neg_sun.sky_lower = [-1.0, -1.0, -1.0];
    let hdr_neg = render_terrain_hdr(&device, &queue, &unlit_renderer, &cam_u, &neg_sun, (32, 32));
    for c in &hdr_neg[16 * 32 + 16][..3] {
        assert!(c.is_finite() && *c >= 0.0 && *c <= 1e-4, "terrain negative radiance must clamp to 0.0: {:?}", hdr_neg[16 * 32 + 16]);
    }

    assert_no_gpu_errors(&errors);
}

fn discover_bl2_cooked() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in ["OPENWILLOW_BL2", "BL2_GAME_DIR", "OW_GAME_DIR"] {
        if let Some(val) = std::env::var_os(env_key)
            && !val.is_empty()
        {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    for root in &candidates {
        if let Ok(install) = ow_host::find_install(root) {
            return Some(install.cooked);
        }
        if root.join("Core.upk").is_file() {
            return Some(root.clone());
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_four_map_bsp_and_terrain_parity_audit() {
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::movement::sanctuary::{landed_excluded_levels, resolve_map};
    use ow_host::scene::{Scene, SceneAssets};
    use ow_object::heap::ObjectSpace;

    let cooked = discover_bl2_cooked()
        .expect("local BL2 install not found (set OPENWILLOW_BL2 or install under Steam)");

    // 4-map BSP + Terrain parity audit (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
    let expected: [(&str, (usize, usize), (usize, usize)); 4] = [
        ("Glacial_P", (0, 3), (2, 8)),
        ("SouthernShelf_P", (1, 11), (2, 17)),
        ("Ice_P", (1, 12), (1, 12)),
        ("Sanctuary_P", (0, 6), (0, 8)),
    ];

    for (map_name, exp_persistent, exp_full) in expected {
        let (map_pkg_name, map_path) =
            resolve_map(&cooked, map_name).unwrap_or_else(|e| panic!("resolve {map_name}: {e}"));
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("open DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(cooked.clone());
        let pkg_name = PackageName::parse(&map_pkg_name).expect("valid package name");
        let scene = Scene::load_at(&mut defs, &mut space, &assets, &pkg_name, map_path.as_deref())
            .unwrap_or_else(|e| panic!("load {map_name}: {e}"));
        let excluded = landed_excluded_levels(map_name);

        // 1. Terrain cooked `bCastDynamicShadow` audit + finite vertex verification.
        let terrains = scene.decode_terrains_excluding(&mut defs, &excluded);
        let total = terrains.meshes.len();
        let casters = terrains.meshes.iter().filter(|m| m.cast_dynamic_shadow).count();
        let persistent_total = terrains
            .mesh_levels
            .iter()
            .filter(|lvl| lvl.eq_ignore_ascii_case(map_name))
            .count();
        let persistent_casters = terrains
            .meshes
            .iter()
            .zip(terrains.mesh_levels.iter())
            .filter(|(m, lvl)| lvl.eq_ignore_ascii_case(map_name) && m.cast_dynamic_shadow)
            .count();
        assert_eq!(
            (persistent_casters, persistent_total),
            exp_persistent,
            "{map_name}: persistent terrain caster mismatch"
        );
        assert_eq!(
            (casters, total),
            exp_full,
            "{map_name}: full-scene terrain caster mismatch"
        );
        for mesh in &terrains.meshes {
            for v in &mesh.vertices {
                assert!(
                    v.position.iter().all(|c| c.is_finite())
                        && v.normal.iter().all(|c| c.is_finite())
                        && v.uv.iter().all(|c| c.is_finite()),
                    "{map_name}: non-finite terrain vertex in {}",
                    mesh.name
                );
            }
        }

        // 2. BSP surface batch + bounded geometric vertex AO audit.
        let bsp = scene.decode_bsp_batches(&mut defs, &BspBatchOptions::default());
        let refs: Vec<&BspSurfaceBatch> = bsp.batches.iter().collect();
        let aos = compute_bsp_vertex_ao(&refs);
        assert_eq!(aos.len(), bsp.batches.len());
        for (batch, ao_vec) in bsp.batches.iter().zip(aos.iter()) {
            assert_eq!(batch.vertices.len(), ao_vec.len());
            for (&ao, v) in ao_vec.iter().zip(batch.vertices.iter()) {
                assert!(
                    v.position.iter().all(|c| c.is_finite()) && v.normal.iter().all(|c| c.is_finite()),
                    "{map_name}: non-finite BSP vertex"
                );
                assert!(
                    ao.is_finite() && (MIN_VERTEX_AO..=1.0).contains(&ao),
                    "{map_name}: out-of-bounds BSP vertex AO {ao}"
                );
            }
        }
        eprintln!(
            "[w22-audit] {map_name}: terrains persistent={persistent_casters}/{persistent_total} full={casters}/{total}, bsp_batches={}",
            bsp.batches.len()
        );
    }
}
