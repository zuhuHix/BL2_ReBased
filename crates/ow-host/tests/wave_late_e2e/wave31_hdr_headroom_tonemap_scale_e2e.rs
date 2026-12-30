//! Wave 31 (`w31-hdr-tonemap`) — Synthetic & Headless GPU E2E Suite for:
//!   1. `lighting.rs`: preserving unset (`0.0`) `PostProcessSettings::tonemapper_scale` when
//!      `bOverride_Scene_TonemapperScale == false` so `postprocess.rs::effective_tonemapper_scale()`
//!      resolves to cooked `Startup.upk` `UberPostProcessEffect_0.TonemapperScale = 1.1`
//!      (`BL2_TONEMAPPER_DEFAULT_SCALE`), while preserving explicit overrides (`true`), protecting
//!      inherited `WorldInfo` exposure from unset unbound volumes, and smoothly blending from `1.1`
//!      across bounded volume fade radii.
//!   2. `terrain_draw.rs` & `bsp_draw.rs`: BasePass-only `[0.0, 4.0]` clamp (`SkyLight + LightMap +
//!      baked static fill`) combined with additive HDR headroom up to a finite safety ceiling of
//!      `16.0` (`>= BL2_TONEMAPPER_RANGE = 14.0`, **UNVERIFIED** host safety ceiling) for
//!      `DominantDirectionalLight + DynamicLights + HeightFog`, with zero `NaN`/`Inf`/negative
//!      radiance on headless `wgpu` `Rgba16Float` readback.
//!
//! AI-assisted (Antigravity / swarm worker w31-hdr-tonemap). Synthetic fixtures only
//! (`AGENTS.md` Rule 9). Finite HDR safety ceiling `16.0` remains `UNVERIFIED` against live
//! `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::sync::{Arc, Mutex};

use ow_assets::bsp::{
    BspBatchOptions, BspSurfaceBatch, ModelPrefixPolicy, build_surface_batches,
    decode_model_native,
};
use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::bsp_draw::{
    BspCameraUniform, BspFogParams, BspLightingUniform, BspMaterialInput, BspRenderer,
    bsp_wgsl_source,
};
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::lighting::{
    BoundedPostProcessVolume, DynamicLight, PostProcessOverrideMask, PostProcessSettings,
    SceneLights,
};
use ow_host::postprocess::{
    BL2_TONEMAPPER_DEFAULT_SCALE, BL2_TONEMAPPER_RANGE, PostProcessConfig,
};
use ow_host::render::{DEPTH_FORMAT, SCENE_HDR_FORMAT};
use ow_host::scene::{Scene, SceneAssets, SceneLevel};
use ow_host::terrain_draw::{
    TerrainCameraUniform, TerrainLightingUniform, TerrainRenderer, terrain_shadow_wgsl_source,
    terrain_wgsl_source,
};
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, container, words};

/// Serializes EVERY headless `wgpu::Instance`/`request_device` test so concurrent tests never
/// crash Windows WARP with `0xc0000005`.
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

fn vec3_bytes(v: [f32; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    for c in v {
        out.extend_from_slice(&c.to_le_bytes());
    }
    out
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
            let mut e: i32 = -14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03ff;
            sign | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | (0xffu32 << 23) | (frac << 13)
    } else {
        sign | (((exp + 112) & 0xff) << 23) | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

fn solid_rgba_texture(name: &str, rgba: [u8; 4]) -> TextureAsset {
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
    let package = Package::from_decoded(Default::default(), "synth_w31".into(), b.build())
        .expect("synthetic texture package");
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .expect("synthetic texture decodes")
}

/// Builds a vertical BSP wall at `x = 200` facing `-X` toward a camera at the origin looking `+X`.
fn synthetic_bsp_wall_batch() -> BspSurfaceBatch {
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
        "Model_Wave31HdrBsp".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat.Wave31HdrWall".into())),
    )
    .expect("synthetic BSP model decodes");
    let mut batches =
        build_surface_batches(&model, &BspBatchOptions::default()).expect("BSP batches build");
    batches.remove(0)
}

/// Builds a vertical terrain quad at `x = 200` facing `-X` toward a camera at the origin looking `+X`.
fn synthetic_terrain_wall(mesh_name: &str) -> TerrainMesh {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, mesh_name, Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.bool_tag("bCastDynamicShadow", false));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), "synth_w31_terr".into(), b.build())
        .expect("synthetic terrain package");
    let mut mesh = decode_terrain_mesh(&pkg, tref).expect("synthetic terrain decodes");
    mesh.name = mesh_name.to_string();
    mesh.vertices = vec![
        TerrainVertex {
            position: [200.0, -150.0, -150.0],
            normal: [-1.0, 0.0, 0.0],
            uv: [0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
        },
        TerrainVertex {
            position: [200.0, 150.0, -150.0],
            normal: [-1.0, 0.0, 0.0],
            uv: [1.0, 0.0],
            layer_indices: [0, 0, 0, 0],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
        },
        TerrainVertex {
            position: [200.0, 150.0, 150.0],
            normal: [-1.0, 0.0, 0.0],
            uv: [1.0, 1.0],
            layer_indices: [0, 0, 0, 0],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
        },
        TerrainVertex {
            position: [200.0, -150.0, 150.0],
            normal: [-1.0, 0.0, 0.0],
            uv: [0.0, 1.0],
            layer_indices: [0, 0, 0, 0],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
        },
    ];
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    let mut layer = TerrainLayerInfo::new(0, "Snow", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some("Tex.Wave31Snow_Dif".to_string());
    mesh.layers = vec![layer];
    mesh.bounds_min = [200.0, -150.0, -150.0];
    mesh.bounds_max = [200.0, 150.0, 150.0];
    mesh
}

fn create_hdr_and_depth(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::TextureView) {
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave31 hdr color"),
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
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave31 hdr depth"),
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
    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
    (color_tex, color_view, depth_view)
}

fn readback_rgba16f(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<[f32; 4]> {
    let bpp = 8u32;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let unpadded = width * bpp;
    let padded = unpadded.div_ceil(align) * align;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave31 hdr readback"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave31 readback encoder"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(enc.finish()));
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("readback signal")
        .expect("readback map succeeds");
    let mapped = slice
        .get_mapped_range()
        .expect("mapped staging range readable");
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        let row = &mapped[(y * padded) as usize..(y * padded + unpadded) as usize];
        for x in 0..width {
            let base = (x * bpp) as usize;
            let r = f16_to_f32(u16::from_le_bytes([row[base], row[base + 1]]));
            let g = f16_to_f32(u16::from_le_bytes([row[base + 2], row[base + 3]]));
            let b = f16_to_f32(u16::from_le_bytes([row[base + 4], row[base + 5]]));
            let a = f16_to_f32(u16::from_le_bytes([row[base + 6], row[base + 7]]));
            out.push([r, g, b, a]);
        }
    }
    drop(mapped);
    buf.unmap();
    out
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
        fog_height: 0.0,
        fog_height_falloff: 0.0,
        fog_density: 0.0,
        fog_inscatter_strength: 0.0,
        fog_is_slab: false,
        fog_extinction_distance: 100_000.0,
        fog_secondary: None,
        rim_color: None,
    }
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

fn render_terrain_center(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &TerrainRenderer,
    cam: &TerrainCameraUniform,
    light: &TerrainLightingUniform,
) -> ([f32; 4], Vec<[f32; 4]>) {
    let (w, h) = (32u32, 32u32);
    let (tex, view, depth) = create_hdr_and_depth(device, w, h);
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave31 terrain pass"),
    });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave31 terrain"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        renderer
            .draw(queue, &mut pass, cam, light)
            .expect("terrain draw succeeds");
    }
    queue.submit(Some(enc.finish()));
    let pixels = readback_rgba16f(device, queue, &tex, w, h);
    let center = pixels[(h / 2 * w + w / 2) as usize];
    (center, pixels)
}

fn render_bsp_center(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &BspRenderer,
    cam: &BspCameraUniform,
    light: &BspLightingUniform,
) -> ([f32; 4], Vec<[f32; 4]>) {
    let (w, h) = (32u32, 32u32);
    let (tex, view, depth) = create_hdr_and_depth(device, w, h);
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave31 bsp pass"),
    });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave31 bsp"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        renderer
            .draw(&mut pass, cam, light)
            .expect("bsp draw succeeds");
    }
    queue.submit(Some(enc.finish()));
    let pixels = readback_rgba16f(device, queue, &tex, w, h);
    let center = pixels[(h / 2 * w + w / 2) as usize];
    (center, pixels)
}

#[test]
fn lighting_tonemapper_scale_unset_preserves_zero_and_resolves_to_cooked_1_1_fallback() {
    // 1. Synthetic UPK with WorldInfo (bOverride_Scene_TonemapperScale = false, gated-off 2.5)
    //    and an unbound PostProcessVolume (bOverride_Scene_TonemapperScale = false, gated-off 3.0),
    //    plus a bounded PostProcessVolume with explicit bOverride_Scene_TonemapperScale = true (0.85).
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_wi = b.add_import("Core", "Class", pkg_engine, "WorldInfo");
    let cls_ppv = b.add_import("Core", "Class", pkg_engine, "PostProcessVolume");
    let cls_model = b.add_import("Core", "Class", pkg_engine, "Model");

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    // WorldInfo with bOverride_Scene_TonemapperScale = false (must yield unset 0.0 -> 1.1 fallback).
    let mut wi_pp = Vec::new();
    wi_pp.extend(b.bool_tag("bOverride_Scene_TonemapperScale", false));
    wi_pp.extend(b.float_tag("Scene_TonemapperScale", 2.5));
    wi_pp.extend(b.float_tag("Bloom_Scale", 0.5));
    wi_pp.extend(b.none());
    let mut wi_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    wi_pay.extend(b.struct_tag("DefaultPostProcessSettings", "PostProcessSettings", &wi_pp));
    wi_pay.extend(b.none());
    let wi_ref = b.add_export(cls_wi, "WorldInfo_0", wi_pay);
    b.set_outer(wi_ref, pers);

    // Unbound PostProcessVolume with bOverride_Scene_TonemapperScale = false.
    let mut unb_pp = Vec::new();
    unb_pp.extend(b.bool_tag("bOverride_Scene_TonemapperScale", false));
    unb_pp.extend(b.float_tag("Scene_TonemapperScale", 3.0));
    unb_pp.extend(b.struct_tag("Scene_HighLights", "Vector", &vec3_bytes([1.05, 1.05, 1.0])));
    unb_pp.extend(b.none());
    let mut unb_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    unb_pay.extend(b.bool_tag("bEnabled", true));
    unb_pay.extend(b.bool_tag("bUnbound", true));
    unb_pay.extend(b.float_tag("Priority", 1.0));
    unb_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &unb_pp));
    unb_pay.extend(b.none());
    let unb_ref = b.add_export(cls_ppv, "PostProcessVolume_Unbound", unb_pay);
    b.set_outer(unb_ref, pers);

    // Bounded PostProcessVolume with explicit bOverride_Scene_TonemapperScale = true (0.85).
    let bnd_ref = b.add_export(cls_ppv, "PostProcessVolume_Bounded", vec![]);
    b.set_outer(bnd_ref, pers);
    let mut model_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
    model_pay.extend(b.none());
    for f in [0.0f32, 0.0, 0.0, 200.0, 200.0, 200.0, 350.0] {
        model_pay.extend_from_slice(&f.to_le_bytes());
    }
    let model_ref = b.add_export(cls_model, "Model_0", model_pay);
    b.set_outer(model_ref, bnd_ref);

    let mut bnd_pp = Vec::new();
    bnd_pp.extend(b.bool_tag("bOverride_Scene_TonemapperScale", true));
    bnd_pp.extend(b.float_tag("Scene_TonemapperScale", 0.85));
    bnd_pp.extend(b.none());
    let mut bnd_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    bnd_pay.extend(b.bool_tag("bEnabled", true));
    bnd_pay.extend(b.bool_tag("bUnbound", false));
    bnd_pay.extend(b.float_tag("Priority", 5.0));
    bnd_pay.extend(b.float_tag("BlendRadius", 100.0));
    bnd_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &bnd_pp));
    bnd_pay.extend(b.object_tag("Brush", model_ref));
    bnd_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes([1000.0, 0.0, 0.0])));
    bnd_pay.extend(b.none());
    b.set_payload(bnd_ref, bnd_pay);

    let pkg_bytes = container(&b.build(), 0x20000);
    let dir = std::env::temp_dir().join(format!("ow_w31_tm_scale_{}", std::process::id()));
    let files: Vec<(&str, &[u8])> = vec![("SynthW31Tm_P.upk", &pkg_bytes)];
    let mut defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("synthetic DefStore");
    let pkg_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("SynthW31Tm_P").expect("package name"))
        .expect("package loads");
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("SynthW31Tm_P", SceneAssets::new(&dir));
    scene.levels.push(SceneLevel {
        name: "SynthW31Tm_P".into(),
        package: pkg_id,
    });

    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(lights.errors.is_empty(), "{:?}", lights.errors);

    // WorldInfo preserved unset 0.0 when bOverride_Scene_TonemapperScale == false.
    let wi_pp_decoded = lights
        .world_info_post_process
        .as_ref()
        .expect("WorldInfo post process");
    assert_eq!(wi_pp_decoded.tonemapper_scale, 0.0);

    // Outside bounded volume: WorldInfo + unbound volume both unset -> 0.0 -> effective 1.1!
    let outside = lights.post_process_for_camera([0.0, 0.0, 0.0]);
    assert_eq!(outside.tonemapper_scale, 0.0);
    let outside_eff = PostProcessConfig::hdr(outside).effective_tonemapper_scale();
    assert!(
        (outside_eff - BL2_TONEMAPPER_DEFAULT_SCALE).abs() < 1e-6,
        "unset tonemapper_scale must resolve to cooked Startup.upk 1.1, got {outside_eff}"
    );

    // At blend midpoint (x = 750 -> 50 uu outside [800..1200] with BlendRadius = 100 -> w = 0.5):
    // must interpolate smoothly from 1.1 -> 0.85 (0.975), NOT dip toward 0.0!
    let midpoint = lights.post_process_for_camera([750.0, 0.0, 0.0]);
    let expected_mid = 0.5 * (BL2_TONEMAPPER_DEFAULT_SCALE + 0.85);
    assert!(
        (midpoint.tonemapper_scale - expected_mid).abs() < 1e-4,
        "partial blend from unset base must lerp from 1.1 -> 0.85 ({expected_mid}), got {}",
        midpoint.tonemapper_scale
    );

    // Inside bounded volume: explicit override 0.85 preserved verbatim!
    let inside = lights.post_process_for_camera([1000.0, 0.0, 0.0]);
    assert!((inside.tonemapper_scale - 0.85).abs() < 1e-5);
    let inside_eff = PostProcessConfig::hdr(inside).effective_tonemapper_scale();
    assert!((inside_eff - 0.85).abs() < 1e-5);

    // 2. Sanctuary-like stacking guard: WorldInfo explicit 1.5 MUST NOT be clobbered by an
    //    unbound volume whose tonemapper_scale is unset (0.0).
    let mut sanctuary_like = SceneLights::default();
    let mut wi_sanc = PostProcessSettings::default();
    wi_sanc.source = "SynthSanc:WorldInfo_0".into();
    wi_sanc.b_unbound = true;
    wi_sanc.priority = 0.0;
    wi_sanc.tonemapper_scale = 1.5;
    wi_sanc.has_explicit_settings = true;
    sanctuary_like.world_info_post_process = Some(wi_sanc);

    let mut unb_sanc = PostProcessSettings::default();
    unb_sanc.source = "SynthSanc:UnboundGrade_0".into();
    unb_sanc.b_unbound = true;
    unb_sanc.priority = 1.0;
    unb_sanc.tonemapper_scale = 0.0; // unset (bOverride_Scene_TonemapperScale == false)
    unb_sanc.shadows = [0.025, 0.025, 0.025];
    unb_sanc.has_explicit_settings = true;
    sanctuary_like.post_process_volumes.push(unb_sanc);

    // Plus a bounded volume with override_mask.tonemapper_scale = false & unset 0.0.
    let mut no_tm_mask = PostProcessOverrideMask::ue3_defaults();
    no_tm_mask.tonemapper_scale = false;
    let mut bnd_sanc = PostProcessSettings::default();
    bnd_sanc.source = "SynthSanc:BoundedNoTm_0".into();
    bnd_sanc.b_unbound = false;
    bnd_sanc.priority = 2.0;
    bnd_sanc.tonemapper_scale = 0.0;
    bnd_sanc.has_explicit_settings = true;
    sanctuary_like.bounded_post_process_volumes.push(
        BoundedPostProcessVolume::new(
            bnd_sanc,
            [-100.0, -100.0, -100.0],
            [100.0, 100.0, 100.0],
            0.0,
        )
        .with_override_mask(no_tm_mask),
    );
    let sanc_sampled = sanctuary_like.post_process_for_camera([0.0, 0.0, 0.0]);
    assert!(
        (sanc_sampled.tonemapper_scale - 1.5).abs() < 1e-5,
        "unset (0.0) volumes must NOT clobber WorldInfo tonemapper_scale = 1.5, got {}",
        sanc_sampled.tonemapper_scale
    );
    let sanc_eff = PostProcessConfig::hdr(sanc_sampled).effective_tonemapper_scale();
    assert!((sanc_eff - 1.5).abs() < 1e-5);
}

#[test]
fn terrain_and_bsp_wgsl_compile_and_separate_basepass_4_0_from_hdr_16_0_headroom() {
    assert!(
        16.0 >= BL2_TONEMAPPER_RANGE,
        "HDR safety ceiling 16.0 must meet or exceed TonemapperRange ({BL2_TONEMAPPER_RANGE})"
    );

    let terrain_wgsl = terrain_wgsl_source();
    assert!(terrain_wgsl.contains("let base_pass = clamp(safe_albedo * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));"));
    assert!(terrain_wgsl.contains("var lit = clamp(base_pass + safe_albedo * additive_light, vec3<f32>(0.0), vec3<f32>(16.0));"));
    assert!(terrain_wgsl.contains("clamp(diffuse_add, vec3<f32>(0.0), vec3<f32>(16.0))"));

    let bsp_wgsl = bsp_wgsl_source();
    assert!(bsp_wgsl.contains("let base_pass = clamp(albedo_rgb * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));"));
    assert!(bsp_wgsl.contains("let lit_rgb = clamp(base_pass + albedo_rgb * additive_light + spec_out, vec3<f32>(0.0), vec3<f32>(16.0));"));
    assert!(bsp_wgsl.contains("clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(16.0))"));

    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, _queue, errors)) = headless_gpu() else {
        return;
    };
    for (label, src) in [
        ("wave31 terrain wgsl", terrain_wgsl),
        ("wave31 terrain shadow wgsl", terrain_shadow_wgsl_source()),
        ("wave31 bsp wgsl", bsp_wgsl),
    ] {
        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
    }
    assert_no_gpu_errors(&errors);
}

#[test]
fn gpu_terrain_basepass_clamps_at_4_0_while_sun_and_dynamic_reach_hdr_headroom_16_0() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).expect("valid projection");
    let cam_u = TerrainCameraUniform {
        view_proj: vp,
        camera_pos: cam.position,
    };

    let mesh = synthetic_terrain_wall("wave31_hdr_terrain");
    let white_tex = solid_rgba_texture("Wave31WhiteSnow", [255, 255, 255, 255]);
    let mut renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        SCENE_HDR_FORMAT,
        &[mesh],
        &mut |path| {
            if path.ends_with("_Nrm") || path.ends_with("_Norm") {
                Err("flat normal for synthetic white terrain test".into())
            } else {
                Ok(white_tex.clone())
            }
        },
    )
    .expect("terrain uploads");

    // 1. BasePass-only overbright SkyLight MUST stay strictly clamped at 4.0.
    let mut base_only = dark_terrain_lighting();
    base_only.sky_upper = [24.0, 24.0, 24.0];
    base_only.sky_lower = [24.0, 24.0, 24.0];
    let (px_base, all_base) = render_terrain_center(&device, &queue, &renderer, &cam_u, &base_only);
    for px in &all_base {
        for c in px {
            assert!(c.is_finite() && *c >= 0.0 && *c <= 4.02, "BasePass exceeded 4.0: {px:?}");
        }
    }
    for c in &px_base[..3] {
        assert!((*c - 4.0).abs() < 0.05, "BasePass should clamp at 4.0, got {px_base:?}");
    }

    // 2. Additive DominantDirectionalLight accumulates cleanly ABOVE 4.0 (reaching toward 14.0).
    let mut sunlit = dark_terrain_lighting();
    sunlit.sky_upper = [0.5, 0.5, 0.5];
    sunlit.sky_lower = [0.5, 0.5, 0.5];
    sunlit.sun_color = [11.0, 10.0, 9.0];
    let (px_sun, _) = render_terrain_center(&device, &queue, &renderer, &cam_u, &sunlit);
    assert!(
        px_sun[0] > 10.5 && px_sun[0] < 12.0 && px_sun[1] > 9.5 && px_sun[2] > 8.5,
        "sunlit terrain must preserve HDR radiance > 4.0 without crushing, got {px_sun:?}"
    );

    // 3. Extreme additive sun + runtime dynamic light + fog stays finite & capped at 16.0.
    let lamp = DynamicLight::point("w31_bright_lamp", [150.0, 0.0, 0.0], [10.0, 10.0, 10.0], 2.0, 400.0);
    renderer.set_dynamic_lights(&queue, &[lamp]);
    let mut extreme = dark_terrain_lighting();
    extreme.sky_upper = [20.0, 20.0, 20.0];
    extreme.sky_lower = [20.0, 20.0, 20.0];
    extreme.sun_color = [25.0, 25.0, 25.0];
    extreme.fog_color = [0.5, 0.6, 0.8];
    extreme.fog_start = 10.0;
    extreme.fog_end = 5000.0;
    extreme.fog_max_opacity = 0.05;
    let (px_ext, all_ext) = render_terrain_center(&device, &queue, &renderer, &cam_u, &extreme);
    for px in &all_ext {
        for c in px {
            assert!(c.is_finite() && *c >= 0.0 && *c <= 16.05, "terrain HDR exceeded 16.0: {px:?}");
        }
    }
    assert!(
        px_ext[0] > 14.0 && px_ext[0] <= 16.05,
        "extreme sunlit terrain must reach TonemapperRange (14.0) and cap cleanly at 16.0: {px_ext:?}"
    );

    // 4. Negative / degenerate lighting stays finite at 0.0.
    renderer.set_dynamic_lights(&queue, &[]);
    let mut neg = dark_terrain_lighting();
    neg.sun_color = [-10.0, -5.0, -2.0];
    neg.sky_upper = [-4.0, -4.0, -4.0];
    neg.sky_lower = [-4.0, -4.0, -4.0];
    let (px_neg, all_neg) = render_terrain_center(&device, &queue, &renderer, &cam_u, &neg);
    for px in &all_neg {
        for c in px {
            assert!(c.is_finite() && *c >= 0.0, "negative/NaN terrain pixel: {px:?}");
        }
    }
    assert!(px_neg[0] <= 1e-4 && px_neg[1] <= 1e-4 && px_neg[2] <= 1e-4, "{px_neg:?}");
    assert_no_gpu_errors(&errors);
}

#[test]
fn gpu_bsp_basepass_clamps_at_4_0_while_sun_and_dynamic_reach_hdr_headroom_16_0() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).expect("valid projection");
    let cam_u = BspCameraUniform::new(vp, cam.position);

    let batch = synthetic_bsp_wall_batch();
    let white_tex = solid_rgba_texture("Wave31WhiteBsp", [255, 255, 255, 255]);
    let mut renderer = BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &[batch], |_| {
        BspMaterialInput::new(Some(white_tex.clone()), None, [1.0, 1.0, 1.0])
    })
    .expect("bsp uploads");
    renderer.set_skip_inline_fog(false);

    // 1. BasePass-only overbright SkyLight MUST stay strictly clamped at 4.0.
    let mut base_only = dark_bsp_lighting();
    base_only.sky_upper = [24.0, 24.0, 24.0];
    base_only.sky_lower = [24.0, 24.0, 24.0];
    let (px_base, all_base) = render_bsp_center(&device, &queue, &renderer, &cam_u, &base_only);
    for px in &all_base {
        for c in px {
            assert!(c.is_finite() && *c >= 0.0 && *c <= 4.02, "BSP BasePass exceeded 4.0: {px:?}");
        }
    }
    for c in &px_base[..3] {
        assert!((*c - 4.0).abs() < 0.05, "BSP BasePass should clamp at 4.0, got {px_base:?}");
    }

    // 2. Additive DominantDirectionalLight accumulates cleanly ABOVE 4.0 (reaching toward 14.0).
    let mut sunlit = dark_bsp_lighting();
    sunlit.sky_upper = [0.5, 0.5, 0.5];
    sunlit.sky_lower = [0.5, 0.5, 0.5];
    sunlit.sun_color = [11.0, 10.0, 9.0];
    let (px_sun, _) = render_bsp_center(&device, &queue, &renderer, &cam_u, &sunlit);
    assert!(
        px_sun[0] > 10.5 && px_sun[0] <= 16.05 && px_sun[1] > 9.5 && px_sun[2] > 8.5,
        "sunlit BSP must preserve HDR radiance > 4.0 without crushing, got {px_sun:?}"
    );

    // 3. Extreme additive sun + inline fog stays finite & capped at 16.0.
    let mut extreme = dark_bsp_lighting();
    extreme.sky_upper = [20.0, 20.0, 20.0];
    extreme.sky_lower = [20.0, 20.0, 20.0];
    extreme.sun_color = [25.0, 25.0, 25.0];
    extreme.fog = BspFogParams {
        color: [0.4, 0.5, 0.6],
        start: 10.0,
        end: 5000.0,
        density: 0.05,
        height: 0.0,
        height_falloff: 0.0,
        exp_density: 0.0,
        inscatter_strength: 0.0,
        is_slab: false,
        extinction_distance: 10_000.0,
        secondary: None,
        sky_twilight_weight: 0.0,
    };
    let (px_ext, all_ext) = render_bsp_center(&device, &queue, &renderer, &cam_u, &extreme);
    for px in &all_ext {
        for c in px {
            assert!(c.is_finite() && *c >= 0.0 && *c <= 16.05, "BSP HDR exceeded 16.0: {px:?}");
        }
    }
    assert!(
        px_ext[0] > 14.0 && px_ext[0] <= 16.05,
        "extreme sunlit BSP must reach TonemapperRange (14.0) and cap cleanly at 16.0: {px_ext:?}"
    );

    // 4. Negative / degenerate lighting stays finite at 0.0.
    let mut neg = dark_bsp_lighting();
    neg.sun_color = [-10.0, -5.0, -2.0];
    neg.sky_upper = [-4.0, -4.0, -4.0];
    neg.sky_lower = [-4.0, -4.0, -4.0];
    let (px_neg, all_neg) = render_bsp_center(&device, &queue, &renderer, &cam_u, &neg);
    for px in &all_neg {
        for c in px {
            assert!(c.is_finite() && *c >= 0.0, "negative/NaN BSP pixel: {px:?}");
        }
    }
    assert!(px_neg[0] <= 1e-4 && px_neg[1] <= 1e-4 && px_neg[2] <= 1e-4, "{px_neg:?}");
    assert_no_gpu_errors(&errors);
}
