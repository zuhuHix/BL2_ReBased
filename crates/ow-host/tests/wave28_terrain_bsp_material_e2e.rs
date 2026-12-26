//! Wave 28 (`w28-terrain-bsp-mat`) — Synthetic & Headless GPU E2E Suite for:
//!   1. WGSL static safety audit across `terrain_draw.rs` and `bsp_draw.rs`: zero unguarded
//!      `pow(`, zero bare `normalize(`, zero unguarded `inverseSqrt(`, and zero eager
//!      `select(1.0 / dz, ...)` / `select((1.0 - exp(-x)) / x, ...)` division-by-zero hazards.
//!   2. BSP specular/roughness clamping (`sanitize_bsp_specular_params`,
//!      `bsp_specular_from_roughness`, `pack_material_uniform_with_specular`) preserving
//!      bit-identical `Glacial_P` `ref_01..03` defaults when `specular_override == None`.
//!   3. Sanctuary `ref_05` plaza asphalt/stone highlight rolloff (`Mat_IceRoadSanctuary`,
//!      `is_sanctuary_plaza_ground_material`, `clamp_sanctuary_plaza_diffuse_tint`, matte plaza
//!      specular clamping) while keeping `Glacial_P` materials 100% untouched.
//!   4. `GPU_LOCK`-serialized headless `wgpu` shader compilation + `Rgba16Float` HDR pixel
//!      readback verifying zero `NaN`/`Inf`/negative pixels on zero-distance, zero-atten,
//!      zero-normal, negative-color dynamic lights and horizontal-ray height fog.
//!   5. `GPU_LOCK`-serialized headless `wgpu` verification of matte Sanctuary plaza specular
//!      suppression and indoor `sun_occluded` fog inscatter gating.
//!
//! AI-assisted (Antigravity / swarm worker w28-terrain-bsp-mat). Synthetic fixtures only
//! (`AGENTS.md` Rule 9). All host shader/material tunings remain `UNVERIFIED` against live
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
use ow_host::bsp_draw::{
    BspCameraUniform, BspFogParams, BspLightingUniform, BspMaterialInput, BspRenderer,
    DEFAULT_BSP_SPECULAR_POWER, DEFAULT_BSP_SPECULAR_SCALE, MAX_BSP_SPECULAR_POWER,
    MAX_BSP_SPECULAR_SCALE, MIN_BSP_SPECULAR_POWER, bsp_specular_from_roughness, bsp_wgsl_source,
    pack_material_uniform_full, pack_material_uniform_with_specular, sanitize_bsp_specular_params,
};
use ow_host::camera::FlyCamera;
use ow_host::executor::block_on;
use ow_host::lighting::DynamicLight;
use ow_host::material::{
    Blend, MASTER_IGLOO_WALLS_PATH, MASTER_ROCKS_PATH, MASTER_WORLD_PATH,
    MAT_ICE_ROAD_SANCTUARY_PATH, MaterialInfo, SANCTUARY_PLAZA_STONE_MAX_SPECULAR,
    SANCTUARY_PLAZA_STONE_MAX_TINT_LUMA, SANCTUARY_ROAD_TINT_LINEAR,
    clamp_sanctuary_plaza_diffuse_tint, is_sanctuary_plaza_ground_material, resolve_diffuse_tint,
    resolve_specular_color_for,
};
use ow_host::render::{DEPTH_FORMAT, SCENE_HDR_FORMAT};
use ow_host::terrain_draw::{
    TerrainCameraUniform, TerrainLightingUniform, TerrainRenderer, terrain_shadow_wgsl_source,
    terrain_wgsl_source,
};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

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

fn strip_wgsl_line_comments(src: &str) -> String {
    src.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn find_call_args<'a>(code: &'a str, fn_name: &str) -> Vec<&'a str> {
    let needle = format!("{fn_name}(");
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = code[start..].find(&needle) {
        let idx = start + rel;
        let is_ident_boundary = idx == 0
            || !(bytes[idx - 1].is_ascii_alphanumeric() || bytes[idx - 1] == b'_');
        if is_ident_boundary {
            let arg_start = idx + needle.len();
            let mut depth = 1usize;
            let mut end = arg_start;
            while end < bytes.len() && depth > 0 {
                match bytes[end] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                end += 1;
            }
            if depth == 0 {
                out.push(code[arg_start..end - 1].trim());
            }
        }
        start = idx + needle.len();
    }
    out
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
    let package = Package::from_decoded(Default::default(), "synth_w28".into(), b.build())
        .expect("synthetic texture package");
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .expect("synthetic texture decodes")
}

/// Builds a synthetic vertical BSP wall at `x = 200` facing `-X` (toward a camera at the origin
/// looking along `+X`), spanning `Y in [-150, 150], Z in [-150, 150]`.
fn synthetic_bsp_wall_batch(zero_corner_normal: bool) -> BspSurfaceBatch {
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
        "Model_Wave28BspWall".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some(String::from(MAT_ICE_ROAD_SANCTUARY_PATH))),
    )
    .expect("synthetic BSP model decodes");
    let mut batches =
        build_surface_batches(&model, &BspBatchOptions::default()).expect("BSP batches build");
    let mut batch = batches.remove(0);
    if zero_corner_normal && let Some(v0) = batch.vertices.first_mut() {
        v0.normal = [0.0, 0.0, 0.0];
    }
    batch
}

fn synthetic_terrain_wall(mesh_name: &str, diffuse_path: &str) -> TerrainMesh {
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
    let pkg = Package::from_decoded(Default::default(), "synth_w28_terr".into(), b.build())
        .expect("synthetic terrain package");
    let mut mesh = decode_terrain_mesh(&pkg, tref).expect("synthetic terrain decodes");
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
            // Deliberately inject a degenerate zero-length normal on corner 0.
            normal: if i == 0 {
                [0.0, 0.0, 0.0]
            } else {
                [-1.0, 0.0, 0.0]
            },
            uv: uvs[i],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
        })
        .collect();
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    let mut layer = TerrainLayerInfo::new(0, "SynthW28Layer", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some(diffuse_path.to_string());
    mesh.layers = vec![layer];
    mesh
}

fn readback_rgba16f(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<[f32; 4]> {
    let bytes_per_pixel = 8u32;
    let unpadded = width * bytes_per_pixel;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let buf_size = u64::from(padded) * u64::from(height);
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave28 readback"),
        size: buf_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave28 copy"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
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
    let slice = staging.slice(..);
    let done = Arc::new(Mutex::new(None));
    let done_cb = Arc::clone(&done);
    slice.map_async(wgpu::MapMode::Read, move |res| {
        if let Ok(mut slot) = done_cb.lock() {
            *slot = Some(res);
        }
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let map_res = done
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .expect("map_async callback fired");
    assert!(map_res.is_ok(), "staging buffer map failed: {map_res:?}");

    let mapped = slice
        .get_mapped_range()
        .expect("mapped staging range readable");
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        let row = &mapped[(y * padded) as usize..(y * padded + unpadded) as usize];
        for x in 0..width {
            let o = (x * bytes_per_pixel) as usize;
            let r = f16_to_f32(u16::from_le_bytes([row[o], row[o + 1]]));
            let g = f16_to_f32(u16::from_le_bytes([row[o + 2], row[o + 3]]));
            let b = f16_to_f32(u16::from_le_bytes([row[o + 4], row[o + 5]]));
            let a = f16_to_f32(u16::from_le_bytes([row[o + 6], row[o + 7]]));
            pixels.push([r, g, b, a]);
        }
    }
    drop(mapped);
    staging.unmap();
    pixels
}

fn create_hdr_and_depth(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::TextureView) {
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave28 hdr color"),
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
        label: Some("wave28 depth"),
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
    (color, color_view, depth_view)
}

#[test]
fn wgsl_static_audit_zero_unguarded_pow_normalize_or_eager_div_zero() {
    for (name, src) in [
        ("terrain_draw", terrain_wgsl_source()),
        ("terrain_shadow", terrain_shadow_wgsl_source()),
        ("bsp_draw", bsp_wgsl_source()),
    ] {
        let code = strip_wgsl_line_comments(src);

        // 1. Every WGSL pow(base, exp) must guard its base with max(..., 1e-6).
        let pow_calls = find_call_args(&code, "pow");
        if name != "terrain_shadow" {
            assert!(
                !pow_calls.is_empty(),
                "{name} shader expected guarded pow() calls"
            );
        }
        for args in &pow_calls {
            assert!(
                args.starts_with("max(") && args.contains("1e-6"),
                "{name} has unguarded pow({args}) — must wrap base in max(..., 1e-6) to prevent WGSL NaN"
            );
        }

        // 2. Zero bare normalize(...) calls anywhere in terrain/BSP WGSL.
        let norm_calls = find_call_args(&code, "normalize");
        assert!(
            norm_calls.is_empty(),
            "{name} has unguarded normalize() call(s): {norm_calls:?}"
        );

        // 3. Every inverseSqrt(...) call must guard its argument with max(..., 1e-8).
        for args in find_call_args(&code, "inverseSqrt") {
            assert!(
                args.starts_with("max(") && args.contains("1e-8"),
                "{name} has unguarded inverseSqrt({args})"
            );
        }

        // 4. Zero unguarded sqrt(...) calls in fragment math.
        let sqrt_calls = find_call_args(&code, "sqrt");
        assert!(
            sqrt_calls.is_empty(),
            "{name} has raw sqrt() call(s) that should use guarded inverseSqrt(max(..., 1e-8)): {sqrt_calls:?}"
        );

        // 5. Zero eager select(1.0 / dz, ...) or select((1.0 - exp(-x)) / x, ...) hazards.
        assert!(
            !code.contains("select(1.0 / dz"),
            "{name} still has eager select(1.0 / dz, ...) division-by-zero hazard"
        );
        assert!(
            !code.contains("select((1.0 - exp(-x)) / x"),
            "{name} still has eager select((1.0 - exp(-x)) / x, ...) 0/0 NaN hazard"
        );
    }
}

#[test]
fn bsp_specular_and_roughness_clamping_preserves_defaults_and_bounds_extremes() {
    // Default pack_material_uniform_full must write flags.zw == (0.0, 0.0) so Glacial_P ref_01..03 stays bit-identical.
    let legacy = pack_material_uniform_full([0.8, 0.85, 0.9], 0.75, false, 1.0)
        .expect("legacy uniform packs");
    assert_eq!(read_f32_le(&legacy, 24), 0.0);
    assert_eq!(read_f32_le(&legacy, 28), 0.0);

    // Explicit specular override clamps scale into [0.0, MAX_BSP_SPECULAR_SCALE] and power into [MIN, MAX].
    let clamped = pack_material_uniform_with_specular(
        [1.0, 1.0, 1.0],
        0.5,
        false,
        1.0,
        Some((5.0, 999.0)),
    )
    .expect("over-range positive specular override clamps cleanly");
    assert_eq!(read_f32_le(&clamped, 24), MAX_BSP_SPECULAR_SCALE);
    assert_eq!(read_f32_le(&clamped, 28), MAX_BSP_SPECULAR_POWER);

    let low_pow = pack_material_uniform_with_specular(
        [1.0, 1.0, 1.0],
        0.0,
        false,
        1.0,
        Some((0.0, 0.5)),
    )
    .expect("low positive specular power clamps cleanly");
    assert_eq!(read_f32_le(&low_pow, 24), 0.0);
    assert_eq!(read_f32_le(&low_pow, 28), MIN_BSP_SPECULAR_POWER);

    // Non-finite or negative specular override must return Err rather than NaN.
    assert!(
        pack_material_uniform_with_specular([1.0; 3], 0.0, false, 1.0, Some((f32::NAN, 24.0)))
            .is_err()
    );
    assert!(
        pack_material_uniform_with_specular([1.0; 3], 0.0, false, 1.0, Some((-0.1, 24.0)))
            .is_err()
    );
    assert!(
        pack_material_uniform_with_specular([1.0; 3], 0.0, false, 1.0, Some((0.1, 0.0))).is_err()
    );

    // sanitize_bsp_specular_params degrades non-finite inputs to safe defaults.
    assert_eq!(
        sanitize_bsp_specular_params(f32::NAN, f32::INFINITY),
        (DEFAULT_BSP_SPECULAR_SCALE, DEFAULT_BSP_SPECULAR_POWER)
    );
    assert_eq!(
        sanitize_bsp_specular_params(-2.0, 1.0),
        (0.0, MIN_BSP_SPECULAR_POWER)
    );

    // Roughness mapping: matte plaza stone/asphalt (>= 0.95) suppresses specular cleanly to 0.0,
    // while glazed surfaces stay strictly clamped inside [0.0, MAX_BSP_SPECULAR_SCALE].
    let (matte_scale, matte_pow) = bsp_specular_from_roughness(0.96);
    let (mid_scale, mid_pow) = bsp_specular_from_roughness(0.50);
    let (gloss_scale, gloss_pow) = bsp_specular_from_roughness(0.05);
    assert_eq!(matte_scale, 0.0);
    assert!(matte_pow >= MIN_BSP_SPECULAR_POWER && matte_pow <= MAX_BSP_SPECULAR_POWER);
    assert!(gloss_scale > mid_scale && mid_scale > matte_scale);
    assert!(gloss_pow > mid_pow && mid_pow > matte_pow);
    assert!(gloss_scale <= MAX_BSP_SPECULAR_SCALE);
    assert!(gloss_pow <= MAX_BSP_SPECULAR_POWER);
    let (nan_scale, nan_pow) = bsp_specular_from_roughness(f32::NAN);
    assert!(nan_scale.is_finite() && nan_pow.is_finite());
}

#[test]
fn sanctuary_ref05_plaza_highlight_rolloff_and_glacial_preservation() {
    // 1. Mat_IceRoadSanctuary resolves grounded cool-slate tint even when info.base == None,
    //    and suppresses specular even when cooked specular vectors/textures exist.
    let mut road_no_base = MaterialInfo::empty();
    road_no_base.blend = Blend::Opaque;
    road_no_base.vectors = vec![("p_SpecColor_SpecPow".into(), [1.8, 1.8, 1.8, 48.0])];
    road_no_base.specular_candidates = vec!["Env_Ice.Textures.BrokenRoad_Spec".into()];
    assert!(is_sanctuary_plaza_ground_material(
        MAT_ICE_ROAD_SANCTUARY_PATH,
        &road_no_base
    ));
    assert_eq!(
        resolve_diffuse_tint(MAT_ICE_ROAD_SANCTUARY_PATH, &road_no_base),
        SANCTUARY_ROAD_TINT_LINEAR
    );
    assert_eq!(
        resolve_specular_color_for(MAT_ICE_ROAD_SANCTUARY_PATH, &road_no_base),
        [0.0, 0.0, 0.0]
    );

    // 2. Bright sunlit Sanctuary plaza stone / concrete / road material gets capped so it never
    //    blows out to flat cream under noon sun, and its specular is capped <= 0.04.
    let mut plaza_stone = MaterialInfo::empty();
    plaza_stone.blend = Blend::Opaque;
    plaza_stone.base = Some("Env_Sanctuary.Materials.Mat_SanctuaryPlazaBase".into());
    plaza_stone.vectors = vec![
        ("p_DiffuseColor".into(), [1.65, 1.55, 1.35, 1.0]),
        ("SpecularColor".into(), [0.90, 0.85, 0.80, 1.0]),
    ];
    let plaza_path = "Env_Sanctuary.Materials.Mati_SanctuaryPlazaCobble";
    assert!(is_sanctuary_plaza_ground_material(plaza_path, &plaza_stone));
    let plaza_tint = resolve_diffuse_tint(plaza_path, &plaza_stone);
    let plaza_luma = 0.299 * plaza_tint[0] + 0.587 * plaza_tint[1] + 0.114 * plaza_tint[2];
    assert!(
        plaza_luma <= SANCTUARY_PLAZA_STONE_MAX_TINT_LUMA + 1e-3,
        "bright Sanctuary plaza stone must roll off <= {SANCTUARY_PLAZA_STONE_MAX_TINT_LUMA}, got luma={plaza_luma} ({plaza_tint:?})"
    );
    let plaza_spec = resolve_specular_color_for(plaza_path, &plaza_stone);
    assert!(
        plaza_spec
            .iter()
            .all(|&c| c.is_finite() && (0.0..=SANCTUARY_PLAZA_STONE_MAX_SPECULAR).contains(&c)),
        "Sanctuary plaza stone specular must clamp <= {SANCTUARY_PLAZA_STONE_MAX_SPECULAR}, got {plaza_spec:?}"
    );

    // Non-finite tint sanitizes cleanly to SANCTUARY_ROAD_TINT_LINEAR.
    assert_eq!(
        clamp_sanctuary_plaza_diffuse_tint([f32::NAN, 1.0, 1.0]),
        SANCTUARY_ROAD_TINT_LINEAR
    );
    assert_eq!(
        clamp_sanctuary_plaza_diffuse_tint([-0.5, 1.0, 1.0]),
        SANCTUARY_ROAD_TINT_LINEAR
    );

    // 3. Glacial_P ref_01..03 materials are strictly unaffected by Sanctuary plaza clamping.
    let mut igloo = MaterialInfo::empty();
    igloo.blend = Blend::Opaque;
    igloo.base = Some(MASTER_IGLOO_WALLS_PATH.into());
    igloo.vectors = vec![("p_DiffuseColor".into(), [0.9589, 0.994, 1.11, 1.0])];
    assert!(!is_sanctuary_plaza_ground_material(
        "Prop_Igloo.Materials.Master_IglooWallsNoGlow",
        &igloo
    ));
    assert_eq!(
        resolve_diffuse_tint("Prop_Igloo.Materials.Master_IglooWallsNoGlow", &igloo),
        [0.9589, 0.994, 1.11]
    );

    let mut rock = MaterialInfo::empty();
    rock.blend = Blend::Opaque;
    rock.base = Some(MASTER_ROCKS_PATH.into());
    rock.vectors = vec![("p_DiffMod".into(), [1.0, 1.0, 1.0, 1.0])];
    assert!(!is_sanctuary_plaza_ground_material(
        "Prop_Glacier.Materials.Mati_GlacierRocks",
        &rock
    ));
    assert_eq!(
        resolve_diffuse_tint("Prop_Glacier.Materials.Mati_GlacierRocks", &rock),
        [1.0, 1.0, 1.0]
    );

    // Transparent proxies and neon signs in Sanctuary are excluded from plaza ground clamping.
    let mut proxy = MaterialInfo::empty();
    proxy.blend = Blend::Translucent;
    proxy.base = Some(MASTER_WORLD_PATH.into());
    assert!(!is_sanctuary_plaza_ground_material(
        "Prop_SanctuaryRoad.Materials.Mati_SanctuarySidewalk_Transparent",
        &proxy
    ));
}

#[test]
fn gpu_wgsl_compilation_and_zero_nan_on_degenerate_dynamic_lights() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    // Explicitly compile all three WGSL shader modules to prove zero naga/wgpu errors.
    for (label, src) in [
        ("wave28 terrain shader", terrain_wgsl_source()),
        ("wave28 terrain shadow shader", terrain_shadow_wgsl_source()),
        ("wave28 bsp shader", bsp_wgsl_source()),
    ] {
        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
    }

    let (w, h) = (32u32, 32u32);
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(w, h).expect("valid camera projection");

    // Adversarial dynamic light suite exercising EVERY pow/sqrt/cone/color edge case:
    //  0. Zero-distance point light seated right on the wall (dist_sq == 0.0)
    //  1. Boundary-radius point light (norm_d_sq ~= 1.0, base_atten ~= 0.0, falloff = 16.0)
    //  2. Fractional falloff (0.25) near boundary (exercises pow(max(base_atten, 1e-6), 0.25))
    //  3. Degenerate spot light with zero-length direction & equal inner/outer cones
    //  4. Negative RGB light paired with a valid warm dynamic light
    let mut l_boundary_high = DynamicLight::point(
        "boundary_high",
        [0.0, 0.0, 0.0],
        [1.5, 1.0, 0.5],
        1.0,
        200.0,
    );
    l_boundary_high.falloff_exponent = 16.0;
    let mut l_boundary_frac = DynamicLight::point(
        "boundary_frac",
        [0.0, 0.0, 0.0],
        [1.0, 1.5, 2.0],
        1.0,
        200.0001,
    );
    l_boundary_frac.falloff_exponent = 0.25;
    let lights = vec![
        DynamicLight::point("zero_dist", [200.0, 0.0, 0.0], [2.0, 2.0, 2.0], 2.0, 200.0),
        l_boundary_high,
        l_boundary_frac,
        DynamicLight::spot(
            "degen_spot",
            [100.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [3.0, 2.0, 1.0],
            2.0,
            300.0,
            30.0,
            30.0,
        ),
        DynamicLight::point("neg_rgb", [100.0, 0.0, 0.0], [-5.0, -5.0, -5.0], 2.0, 300.0),
        DynamicLight::point("valid_warm", [100.0, 0.0, 0.0], [0.9, 0.8, 0.7], 2.0, 350.0),
    ];

    // 1. Terrain quad facing the camera with a zero-length vertex normal on corner 0 and
    //    horizontal-ray (eye_z == frag_z == 0.0) exponential height fog.
    let terrain_mesh = synthetic_terrain_wall("wave28_terrain_quad", "Tex.Wave28Snow_Dif");
    let snow_tex = solid_rgba_texture("Wave28Snow", [210, 210, 210, 255]);
    let mut terrain = TerrainRenderer::from_meshes(
        &device,
        &queue,
        SCENE_HDR_FORMAT,
        &[terrain_mesh],
        &mut |_| Ok(snow_tex.clone()),
    )
    .expect("terrain renderer uploads");
    terrain.set_dynamic_lights(&queue, &lights);

    let (t_tex, t_view, t_depth) = create_hdr_and_depth(&device, w, h);
    let t_cam = TerrainCameraUniform {
        view_proj: vp,
        camera_pos: cam.position,
    };
    let mut t_light = TerrainLightingUniform::viewer()
        .with_fog([0.45, 0.55, 0.70], 10.0, 1000.0, 0.5)
        .with_height_fog(0.0, 0.002, 0.001, 0.5);
    t_light.sun_direction = [-1.0, 0.0, 0.25];
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave28 terrain pass"),
    });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave28 terrain"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        terrain
            .draw(&queue, &mut pass, &t_cam, &t_light)
            .expect("terrain draw succeeds");
    }
    queue.submit(Some(enc.finish()));
    let t_pixels = readback_rgba16f(&device, &queue, &t_tex, w, h);
    for (idx, px) in t_pixels.iter().enumerate() {
        for c in px {
            assert!(
                c.is_finite() && *c >= 0.0 && *c <= 4.001,
                "terrain pixel {idx} out of finite [0, 4] bounds: {px:?}"
            );
        }
    }
    let center_t = t_pixels[(h / 2 * w + w / 2) as usize];
    assert!(
        center_t[0] > 0.05 && center_t[1] > 0.05 && center_t[2] > 0.05,
        "terrain center pixel should be cleanly lit without negative-light corruption: {center_t:?}"
    );

    // 2. BSP quad under the same adversarial lights + zero-length normal + horizontal fog ray.
    let bsp_batch = synthetic_bsp_wall_batch(true);
    let bsp_tex = solid_rgba_texture("Wave28BspRoad", [220, 220, 220, 255]);
    let mut bsp = BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &[bsp_batch], |_| {
        BspMaterialInput::new(Some(bsp_tex.clone()), None, SANCTUARY_ROAD_TINT_LINEAR)
            .with_roughness(0.95)
    })
    .expect("bsp renderer uploads");
    bsp.set_skip_inline_fog(false);
    bsp.set_dynamic_lights(&queue, &lights);

    let (b_tex, b_view, b_depth) = create_hdr_and_depth(&device, w, h);
    let b_cam = BspCameraUniform::new(vp, cam.position);
    let mut b_light = BspLightingUniform::viewer();
    b_light.sun_direction = [-1.0, 0.0, 0.25];
    b_light.fog = BspFogParams {
        color: [0.45, 0.55, 0.70],
        start: 10.0,
        end: 1000.0,
        density: 0.5,
        height: 0.0,
        height_falloff: 0.002,
        exp_density: 0.001,
        inscatter_strength: 0.5,
        is_slab: false,
        extinction_distance: 2000.0,
        secondary: None,
        sky_twilight_weight: 0.0,
    };

    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave28 bsp pass"),
    });
    {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave28 bsp"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &b_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &b_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        bsp.draw(&mut pass, &b_cam, &b_light)
            .expect("bsp draw succeeds");
    }
    queue.submit(Some(enc.finish()));
    let b_pixels = readback_rgba16f(&device, &queue, &b_tex, w, h);
    for (idx, px) in b_pixels.iter().enumerate() {
        for c in px {
            assert!(
                c.is_finite() && *c >= 0.0 && *c <= 4.001,
                "bsp pixel {idx} out of finite [0, 4] bounds: {px:?}"
            );
        }
    }
    let center_b = b_pixels[(h / 2 * w + w / 2) as usize];
    assert!(
        center_b[0] > 0.05 && center_b[1] > 0.05 && center_b[2] > 0.05,
        "bsp center pixel should be cleanly lit: {center_b:?}"
    );
    assert_no_gpu_errors(&errors);
}

#[test]
fn gpu_bsp_specular_clamping_and_indoor_fog_inscatter_guard() {
    let _gpu_guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    let (w, h) = (16u32, 16u32);
    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(w, h).expect("valid camera projection");
    let quad = synthetic_bsp_wall_batch(false);

    let render_center = |mat: BspMaterialInput, lighting: &BspLightingUniform| -> [f32; 4] {
        let mut renderer =
            BspRenderer::from_batches(&device, &queue, SCENE_HDR_FORMAT, &[quad.clone()], |_| {
                mat.clone()
            })
            .expect("bsp renderer uploads");
        renderer.set_skip_inline_fog(false);
        let (tex, view, depth) = create_hdr_and_depth(&device, w, h);
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave28 bsp compare"),
        });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wave28 bsp compare"),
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
                .draw(&mut pass, &BspCameraUniform::new(vp, cam.position), lighting)
                .expect("draw succeeds");
        }
        queue.submit(Some(enc.finish()));
        let pixels = readback_rgba16f(&device, &queue, &tex, w, h);
        pixels[(h / 2 * w + w / 2) as usize]
    };

    // 1. Direct sun glint (sun_dir == view_dir == -X, perfect mirror reflection):
    //    matte rough-stone plaza must eliminate the specular highlight spike cleanly.
    let mut glint_light = BspLightingUniform::viewer();
    glint_light.sun_direction = [-1.0, 0.0, 0.0];
    glint_light.sun_color = [3.0, 2.8, 2.5];
    glint_light.sky_upper = [0.2, 0.25, 0.3];
    glint_light.sky_lower = [0.1, 0.1, 0.1];
    glint_light.exposure = 1.0;
    glint_light.fog = BspFogParams::disabled();

    let bright_tex = solid_rgba_texture("Wave28BrightPlaza", [220, 220, 220, 255]);
    let default_px = render_center(
        BspMaterialInput::new(Some(bright_tex.clone()), None, [1.0, 1.0, 1.0]),
        &glint_light,
    );
    let same_tint_matte_px = render_center(
        BspMaterialInput::new(Some(bright_tex.clone()), None, [1.0, 1.0, 1.0])
            .with_roughness(0.95),
        &glint_light,
    );
    let matte_plaza_px = render_center(
        BspMaterialInput::new(Some(bright_tex), None, SANCTUARY_ROAD_TINT_LINEAR)
            .with_roughness(0.95),
        &glint_light,
    );
    assert!(
        same_tint_matte_px[0] < default_px[0] - 0.01,
        "roughness=0.95 must strictly remove the direct sun specular glint: default={default_px:?}, matte_same_tint={same_tint_matte_px:?}"
    );
    assert!(
        matte_plaza_px[0] < default_px[0] * 0.66 && matte_plaza_px[0] < 1.6,
        "matte Sanctuary plaza should stay grounded without blowing out: default={default_px:?}, matte={matte_plaza_px:?}"
    );
    assert!(
        matte_plaza_px[2] / matte_plaza_px[0] > default_px[2] / default_px[0],
        "matte Sanctuary plaza should keep cool slate balance instead of shifting warm/cream: default={default_px:?}, matte={matte_plaza_px:?}"
    );

    // 2. Indoor sun_occluded BSP must suppress warm directional sun fog inscatter when camera ray
    //    points straight into the sun (+X).
    let mut fog_light = BspLightingUniform::viewer();
    fog_light.sun_direction = [1.0, 0.0, 0.0]; // aligned with view ray (+X) -> cos_angle = 1.0
    fog_light.sun_color = [3.0, 2.4, 1.6];
    fog_light.sky_upper = [0.0, 0.0, 0.0];
    fog_light.sky_lower = [0.0, 0.0, 0.0];
    fog_light.exposure = 1.0;
    fog_light.fog = BspFogParams {
        color: [0.08, 0.10, 0.14],
        start: 10.0,
        end: 200.0,
        density: 0.80,
        height: 0.0,
        height_falloff: 0.0,
        exp_density: 0.0,
        inscatter_strength: 1.0,
        is_slab: false,
        extinction_distance: 2000.0,
        secondary: None,
        sky_twilight_weight: 0.0,
    };

    let black_tex = solid_rgba_texture("Wave28Black", [0, 0, 0, 255]);
    let outdoor_fog_px = render_center(
        BspMaterialInput::new(Some(black_tex.clone()), None, [1.0, 1.0, 1.0]),
        &fog_light,
    );
    let indoor_fog_px = render_center(
        BspMaterialInput::new(Some(black_tex), None, [1.0, 1.0, 1.0]).with_sun_occluded(true),
        &fog_light,
    );
    assert!(
        outdoor_fog_px[0] > indoor_fog_px[0] * 3.0,
        "indoor sun_occluded BSP must gate out outdoor sun fog inscatter: outdoor={outdoor_fog_px:?}, indoor={indoor_fog_px:?}"
    );
    assert!(
        (indoor_fog_px[0] - 0.08 * 0.80).abs() < 0.03,
        "indoor fog should match base fog color without sun glare: {indoor_fog_px:?}"
    );

    assert_no_gpu_errors(&errors);
}
