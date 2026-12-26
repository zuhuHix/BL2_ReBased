//! Wave 22B #2 synthetic unit, headless-wgpu GPU pixel-readback E2E, and optional real-install
//! 4-map census tests for `sm3_runtime.rs`:
//! 1. Per-component `ShadowMap2D` linear (`bIsShadowFactorTexture = true`, `ShadowMode::Factor`)
//!    vs signed-distance-field (`bIsShadowFactorTexture = false`, `ShadowMode::DistanceField`)
//!    `DistanceFieldParameters` routing (`resolve_distance_field_parameters`, `pack_sm3_constants`,
//!    `select_additive_sun_ps_ref_for_vf`, and per-instance `o_sh_lin` / `_ow_sh_lin` WGSL wrap).
//! 2. Cooked-data-driven indoor roof-enclosed `SkyLight` attenuation
//!    (`compute_indoor_enclosure_factor`, `compute_indoor_skylight_factor`,
//!    `INDOOR_ENCLOSED_SKYLIGHT_FLOOR`, `wrap_static_sm3_ps_wgsl`,
//!    `generate_adapter_vs_wgsl_with_extras_and_indoor_zones`,
//!    `wrap_terrain_layer_ps_wgsl_with_indoor_sky_vis`,
//!    `generate_terrain_adapter_vs_wgsl_with_indoor_zones`): outdoor meshes keep 100% `SkyLight`,
//!    roof-enclosed indoor surfaces smoothly attenuate ONLY outdoor cobalt `SkyLight` down to
//!    `INDOOR_ENCLOSED_SKYLIGHT_FLOOR` without touching baked lightmap irradiance, and
//!    `ShadowMode::Occluded` indoor surfaces stay at `0.0` `SkyLight`.
//! 3. NaN / Inf / negative-radius sanitization across every helper and constant packer.
//! 4. Optional `#[ignore = "requires local BL2 install"]` 4-map (`Glacial_P`, `SouthernShelf_P`,
//!    `Ice_P`, `Sanctuary_P`) `ShadowMap2D` linear-vs-SDF census test.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). 100% synthetic fixtures for all default
//! tests (`AGENTS.md` Rule 9). All host runtime shader heuristics remain `UNVERIFIED` against
//! live `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ow_host::draw::{ShadowMode, Sm3MaterialData, VERTEX_BYTES};
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::sm3_runtime::{
    DEFAULT_SDF_SHADOW_DF_PARAMS, INDOOR_ENCLOSED_SKYLIGHT_FLOOR, LINEAR_SHADOW_FACTOR_DF_PARAMS,
    Sm3AdapterMode, Sm3AdapterSemantics, Sm3BatchUniforms, Sm3FrameUniforms, Sm3VertexFactoryKind,
    TERRAIN_SM3_GLOBALS_BYTES, compute_indoor_enclosure_factor, compute_indoor_occlusion_zones,
    compute_indoor_skylight_factor, current_scene_indoor_occlusion_zones,
    generate_adapter_vs_wgsl_with_extras, generate_adapter_vs_wgsl_with_extras_and_indoor_zones,
    generate_terrain_adapter_vs_wgsl_with_indoor_zones, pack_sm3_constants,
    pack_terrain_sm3_globals_with_lm, resolve_distance_field_parameters,
    select_additive_sun_ps_ref_for_vf, set_scene_indoor_occlusion_zones, sm3_constants_layout,
    wrap_static_sm3_ps_wgsl, wrap_terrain_layer_ps_wgsl_with_indoor_sky_vis,
};
use ow_host::sm3_wgsl::{
    CompiledSm3Shader, MaterialShaderMapEntry, MaterialShaderRef, MeshMaterialShaderMapEntry,
    SM3_END_TOKEN, SM3_PS_VERSION, Sm3InputSemantic, Sm3ParamBinding, Sm3ParamRegSet, Sm3Semantic,
    Sm3Stage, Sm3StaticParameterSet, Sm3UniformExpressionSet, compile_sm3_to_wgsl,
};
use ow_host::terrain_draw::TERRAIN_VERTEX_BYTES;
use wgpu::util::DeviceExt;

type ValidationErrors = Arc<Mutex<Vec<String>>>;

const STATIC_GLOBALS_BYTES: usize = 2 * 64 + 22 * 16; // 2 mat4 + 22 vec4 = 480 bytes
const INSTANCE_STRIDE_BYTES: usize = 176; // 4*16 (m0..3) + 3*16 (n0..2) + 4*16 (l0..3)
const VERTEX_LIGHT_STRIDE_BYTES: usize = 16; // vec4<u32>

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
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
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

fn synth_ps_copy_const_bytes(const_reg: u32) -> Vec<u8> {
    let words: [u32; 5] = [
        SM3_PS_VERSION,
        0x0200_0001, // mov
        0x800F_0800, // dst oC0.xyzw
        0xA0E4_0000 | (const_reg & 0x7FF),
        SM3_END_TOKEN,
    ];
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes
}

fn synth_frame_uniforms(sdf: [f32; 3]) -> Sm3FrameUniforms {
    Sm3FrameUniforms {
        view_proj: Mat4::IDENTITY,
        inv_view_proj: Mat4::IDENTITY,
        viewport_size: [64, 64],
        near_plane: 10.0,
        camera_pos: [0.0, 0.0, 0.0],
        sun_dir: [0.0, 0.0, 1.0],
        sun_color: [1.0, 0.95, 0.9],
        sky_upper: [0.134, 0.290, 0.648],
        sky_lower: [0.05, 0.05, 0.05],
        raw_sky_upper: [0.134, 0.290, 0.648],
        raw_sky_lower: [0.05, 0.05, 0.05],
        lightmap_tint: [1.0, 1.0, 1.0],
        tod_specular_tint: [1.0, 1.0, 1.0],
        sdf_shadow_params: sdf,
        rim_color: [0.0, 0.0, 0.0],
        exposure: 1.0,
        time_sec: 1.0,
        receive_dynamic_shadows: false,
        sky_time_of_day_override: None,
        sky_brightness_override: None,
        cloud_brightness_override: None,
        cloud_cap_opacity_override: None,
        sun_spot_brightness_override: None,
        enable_aurora_override: None,
        sky_horizon_color_multiplier_override: None,
    }
}

fn read_vec4_le(buf: &[u8], slot: usize) -> [f32; 4] {
    let off = slot * 16;
    [
        f32::from_le_bytes(buf[off..off + 4].try_into().unwrap()),
        f32::from_le_bytes(buf[off + 4..off + 8].try_into().unwrap()),
        f32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap()),
        f32::from_le_bytes(buf[off + 12..off + 16].try_into().unwrap()),
    ]
}

fn eval_df_shadow(sample: f32, df: [f32; 4]) -> f32 {
    let remapped = ((sample + df[0]) * df[1]).clamp(0.0, 1.0);
    ow_core::num::pow_f32(remapped, df[2])
}

/// Packs a 4-vertex fullscreen NDC quad placed at `world_origin` via `model` translation while
/// compensating in `view_proj = Translate(-world_origin)` so clip coordinates span `[-1, 1]`
/// regardless of world position.
fn pack_static_globals(world_origin: [f32; 3]) -> Vec<u8> {
    let mut vp = Mat4::IDENTITY;
    vp.cols[3][0] = -world_origin[0];
    vp.cols[3][1] = -world_origin[1];
    vp.cols[3][2] = -world_origin[2];
    vp.cols[3][3] = 1.0;

    let mut out = vec![0u8; STATIC_GLOBALS_BYTES];
    let mut write_f32 = |byte_off: usize, val: f32| {
        out[byte_off..byte_off + 4].copy_from_slice(&val.to_le_bytes());
    };
    for c in 0..4 {
        for r in 0..4 {
            write_f32((c * 4 + r) * 4, vp.cols[c][r]);
        }
    }
    // sun_dir (offset 64): +Z
    write_f32(64 + 8, 1.0);
    // params (offset 128): exposure = 1.0
    write_f32(128, 1.0);
    out
}

fn pack_static_fullscreen_vertices() -> Vec<u8> {
    // 3 vertices (1 oversized triangle covering [-1, 1] NDC with z = 0.5).
    // Vertex layout (56 bytes): pos(12), normal(12), uvs(16), tangent(16).
    let positions: [[f32; 3]; 3] = [[-1.0, -1.0, 0.5], [3.0, -1.0, 0.5], [-1.0, 3.0, 0.5]];
    let mut out = Vec::with_capacity(3 * VERTEX_BYTES);
    for p in positions {
        for v in p {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0.0f32, 0.0, 1.0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0.5f32, 0.5, 0.5, 0.5] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [1.0f32, 0.0, 0.0, 1.0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    assert_eq!(out.len(), 3 * VERTEX_BYTES);
    out
}

fn pack_static_instance(
    world_pos: [f32; 3],
    light_mode_f: f32,
    shadow_mode_f: f32,
    lm_scale_0: [f32; 3],
    lm_scale_1: [f32; 3],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(INSTANCE_STRIDE_BYTES);
    let cols: [[f32; 4]; 11] = [
        [1.0, 0.0, 0.0, 0.0], // m0
        [0.0, 1.0, 0.0, 0.0], // m1
        [0.0, 0.0, 1.0, 0.0], // m2
        [world_pos[0], world_pos[1], world_pos[2], 1.0], // m3
        [1.0, 0.0, 0.0, 0.0], // n0
        [0.0, 1.0, 0.0, 0.0], // n1
        [0.0, 0.0, 1.0, 0.0], // n2
        [1.0, 1.0, 0.0, 0.0], // l0
        [1.0, 1.0, 0.0, 0.0], // l1
        [lm_scale_0[0], lm_scale_0[1], lm_scale_0[2], light_mode_f], // l2
        [lm_scale_1[0], lm_scale_1[1], lm_scale_1[2], shadow_mode_f], // l3
    ];
    for c in cols {
        for v in c {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    assert_eq!(out.len(), INSTANCE_STRIDE_BYTES);
    out
}

fn pack_terrain_fullscreen_vertices(world_origin: [f32; 3]) -> Vec<u8> {
    // TerrainVertex (80 bytes): pos(12), normal(12), uv(8), weights(16), layer_indices(16), tangent(16).
    let offsets: [[f32; 3]; 3] = [[-1.0, -1.0, 0.5], [3.0, -1.0, 0.5], [-1.0, 3.0, 0.5]];
    let mut out = Vec::with_capacity(3 * TERRAIN_VERTEX_BYTES);
    for o in offsets {
        for (k, v) in o.iter().enumerate() {
            out.extend_from_slice(&(world_origin[k] + v).to_le_bytes());
        }
        for v in [0.0f32, 0.0, 1.0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0.5f32, 0.5] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [1.0f32, 0.0, 0.0, 0.0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [0u32, 0, 0, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [1.0f32, 0.0, 0.0, 1.0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    assert_eq!(out.len(), 3 * TERRAIN_VERTEX_BYTES);
    out
}

fn readback_rgba32f_center_pixel(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
) -> [f32; 4] {
    // 1x1 copy with 256-byte aligned row stride (Rgba32Float = 16 bytes/pixel).
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave22 readback staging"),
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave22 readback encoder"),
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d { x: 2, y: 2, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(enc.finish()));
    let slice = staging.slice(..16);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("map_async callback channel must deliver")
        .expect("staging buffer map must succeed");
    let data = slice
        .get_mapped_range()
        .expect("mapped staging buffer range must succeed");
    let px = [
        f32::from_le_bytes(data[0..4].try_into().unwrap()),
        f32::from_le_bytes(data[4..8].try_into().unwrap()),
        f32::from_le_bytes(data[8..12].try_into().unwrap()),
        f32::from_le_bytes(data[12..16].try_into().unwrap()),
    ];
    drop(data);
    staging.unmap();
    px
}

#[test]
fn shadow_map_2d_linear_vs_sdf_parameter_routing_and_nan_inf_safety() {
    let glacial_sdf = [-0.45f32, 10.0, 2.0];
    let sanctuary_sdf = [-0.4167f32, 6.0, 2.0];

    // 1. Linear `bIsShadowFactorTexture = true` always returns exact identity `[0, 1, 1, 0]`,
    //    even when frame SDF params carry penumbra sharpening or non-finite values.
    assert_eq!(
        resolve_distance_field_parameters(true, glacial_sdf),
        LINEAR_SHADOW_FACTOR_DF_PARAMS
    );
    assert_eq!(
        resolve_distance_field_parameters(true, [f32::NAN, f32::INFINITY, f32::NEG_INFINITY]),
        [0.0, 1.0, 1.0, 0.0]
    );

    // 2. SDF `bIsShadowFactorTexture = false` preserves 100% of finite Glacial_P & Sanctuary_P
    //    cooked SDF parameters bit-identically.
    assert_eq!(
        resolve_distance_field_parameters(false, glacial_sdf),
        [-0.45, 10.0, 2.0, 0.0]
    );
    assert_eq!(
        resolve_distance_field_parameters(false, sanctuary_sdf),
        [-0.4167, 6.0, 2.0, 0.0]
    );

    // 3. NaN / Inf / non-positive scale or exponent lanes sanitize cleanly per lane.
    assert_eq!(
        resolve_distance_field_parameters(false, [f32::NAN, 8.0, 1.5]),
        [DEFAULT_SDF_SHADOW_DF_PARAMS[0], 8.0, 1.5, 0.0]
    );
    assert_eq!(
        resolve_distance_field_parameters(false, [-0.3, 0.0, -2.0]),
        [
            -0.3,
            DEFAULT_SDF_SHADOW_DF_PARAMS[1],
            DEFAULT_SDF_SHADOW_DF_PARAMS[2],
            0.0,
        ]
    );
    assert_eq!(
        resolve_distance_field_parameters(false, [f32::INFINITY, f32::NAN, f32::NEG_INFINITY]),
        DEFAULT_SDF_SHADOW_DF_PARAMS
    );

    // 4. Mathematical identity check: linear params preserve every sample d in [0, 1] verbatim,
    //    whereas SDF params crush d = 0.40 (below 0.45 iso-surface) to 0.0.
    for d in [0.0f32, 0.15, 0.40, 0.50, 0.75, 1.0] {
        let lin_vis = eval_df_shadow(d, LINEAR_SHADOW_FACTOR_DF_PARAMS);
        assert!(
            (lin_vis - d).abs() < 1e-6,
            "linear DistanceFieldParameters must be identity for d={d}, got {lin_vis}"
        );
    }
    assert_eq!(eval_df_shadow(0.40, [-0.45, 10.0, 2.0, 0.0]), 0.0);
    assert!((eval_df_shadow(0.50, [-0.45, 10.0, 2.0, 0.0]) - 0.25).abs() < 1e-6);

    // 5. `pack_sm3_constants` dispatches per-component `Sm3BatchUniforms::shadow_factor`.
    let mut compiled = compile_sm3_to_wgsl(&synth_ps_copy_const_bytes(2)).expect("compile synth ps");
    compiled.param_map.push(Sm3ParamBinding {
        name: "DistanceFieldParameters".into(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 2,
        num_registers: 1,
    });
    let (_, _, _, byte_len) = sm3_constants_layout(&compiled).expect("layout");
    let frame = synth_frame_uniforms(glacial_sdf);

    let mut buf_linear = vec![0u8; byte_len];
    pack_sm3_constants(
        &compiled,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &frame,
        &Sm3BatchUniforms {
            shadow_factor: true,
            ..Default::default()
        },
        &mut buf_linear,
    );
    assert_eq!(read_vec4_le(&buf_linear, 2), LINEAR_SHADOW_FACTOR_DF_PARAMS);

    let mut buf_sdf = vec![0u8; byte_len];
    pack_sm3_constants(
        &compiled,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &frame,
        &Sm3BatchUniforms {
            shadow_factor: false,
            ..Default::default()
        },
        &mut buf_sdf,
    );
    assert_eq!(read_vec4_le(&buf_sdf, 2), [-0.45, 10.0, 2.0, 0.0]);
}

#[test]
fn additive_sun_shader_policy_selection_linear_fallback_to_sdf_and_no_shadow() {
    let make_ref = |shader_type: &str, id_byte: u8| MaterialShaderRef {
        shader_type: shader_type.to_string(),
        shader_id: [id_byte; 16],
    };
    let make_map = |vf: &str, shaders: Vec<MaterialShaderRef>| MaterialShaderMapEntry {
        base_material_id: [0x11; 16],
        material_id: [0x11; 16],
        friendly_name: "SynthMat".into(),
        material_shaders: Vec::new(),
        static_params: Sm3StaticParameterSet::default(),
        uniform_expressions: Sm3UniformExpressionSet::default(),
        mesh_shader_maps: vec![MeshMaterialShaderMapEntry {
            vertex_factory_type: vf.to_string(),
            shaders,
        }],
    };

    for (vf_name, vf_kind) in [
        ("FLocalVertexFactory", Sm3VertexFactoryKind::Local),
        ("FTerrainVertexFactory", Sm3VertexFactoryKind::Terrain),
    ] {
        // 1. Direct `FShadowTexturePolicy` wins when present for `ShadowMode::Factor`.
        let both = make_map(
            vf_name,
            vec![
                make_ref(
                    "TLightPixelShaderFDirectionalLightPolicyFSignedDistanceFieldShadowTexturePolicy",
                    0x01,
                ),
                make_ref(
                    "TLightPixelShaderFDirectionalLightPolicyFShadowTexturePolicy",
                    0x02,
                ),
                make_ref(
                    "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
                    0x03,
                ),
            ],
        );
        assert_eq!(
            select_additive_sun_ps_ref_for_vf(&both, vf_kind, ShadowMode::Factor, true)
                .map(|r| r.shader_id[0]),
            Some(0x02)
        );
        assert_eq!(
            select_additive_sun_ps_ref_for_vf(&both, vf_kind, ShadowMode::DistanceField, true)
                .map(|r| r.shader_id[0]),
            Some(0x01)
        );
        assert!(
            select_additive_sun_ps_ref_for_vf(&both, vf_kind, ShadowMode::Occluded, true).is_none()
        );

        // 2. When cooked shader map omits `FShadowTexturePolicy` (common on SouthernShelf_P / Ice_P),
        //    `ShadowMode::Factor` falls back to `FSignedDistanceFieldShadowTexturePolicy` (which
        //    receives linear identity `[0, 1, 1, 0]`) instead of dropping static shadows!
        let sdf_only = make_map(
            vf_name,
            vec![
                make_ref(
                    "TLightPixelShaderFDirectionalLightPolicyFSignedDistanceFieldShadowTexturePolicy",
                    0x01,
                ),
                make_ref(
                    "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
                    0x03,
                ),
            ],
        );
        assert_eq!(
            select_additive_sun_ps_ref_for_vf(&sdf_only, vf_kind, ShadowMode::Factor, true)
                .map(|r| r.shader_id[0]),
            Some(0x01),
            "{vf_name}: ShadowMode::Factor must fall back to SDF shader with linear identity params"
        );
        // Without a valid shadow texture (`shadow_tex_ok = false`), fall back to NoStaticShadowing.
        assert_eq!(
            select_additive_sun_ps_ref_for_vf(&sdf_only, vf_kind, ShadowMode::Factor, false)
                .map(|r| r.shader_id[0]),
            Some(0x03)
        );

        // 3. When neither shadow texture shader exists, fall back cleanly to NoStaticShadowing.
        let no_shadow = make_map(
            vf_name,
            vec![make_ref(
                "TLightPixelShaderFDirectionalLightPolicyFNoStaticShadowingPolicy",
                0x03,
            )],
        );
        assert_eq!(
            select_additive_sun_ps_ref_for_vf(&no_shadow, vf_kind, ShadowMode::Factor, true)
                .map(|r| r.shader_id[0]),
            Some(0x03)
        );
    }
}

#[test]
fn indoor_roof_enclosed_skylight_attenuation_cpu_and_nan_inf_safety() {
    // 1. Build synthetic indoor room cluster + distant outdoor cluster.
    let mut occ = Vec::new();
    for i in 0..10 {
        let gx = ((i % 5) as f32 - 2.0) * 40.0;
        let gy = ((i / 5) as f32 - 0.5) * 80.0;
        occ.push([10000.0 + gx, 10000.0 + gy, 5000.0, 75.0]);
    }
    let open = vec![
        [12000.0, 10000.0, 5000.0, 100.0],
        [12150.0, 10050.0, 5000.0, 100.0],
    ];
    let zones = compute_indoor_occlusion_zones(&occ, &open);
    assert_eq!(zones.len(), 1);
    let z = zones[0];

    // Deep indoor center -> enclosure == 1.0 -> SkyLight attenuated to INDOOR_ENCLOSED_SKYLIGHT_FLOOR.
    let enc_center = compute_indoor_enclosure_factor([z[0], z[1], z[2]], &zones);
    assert!((enc_center - 1.0).abs() < 1e-6);
    let sky_indoor = compute_indoor_skylight_factor(enc_center, 1.0, false);
    assert!((sky_indoor - INDOOR_ENCLOSED_SKYLIGHT_FLOOR).abs() < 1e-6);
    assert!(sky_indoor > 0.0 && sky_indoor < 1.0);

    // Transition band (r_inner < dist < r_outer) -> strictly monotonic smoothstep.
    let r_outer = z[3].max(200.0);
    let r_inner = (r_outer - 150.0).max(0.0);
    let mid_d = 0.5 * (r_inner + r_outer);
    let enc_mid = compute_indoor_enclosure_factor([z[0] + mid_d, z[1], z[2]], &zones);
    assert!(
        (enc_mid - 0.5).abs() < 1e-4,
        "midpoint of smoothstep falloff band must yield ~0.5 enclosure, got {enc_mid}"
    );
    let sky_mid = compute_indoor_skylight_factor(enc_mid, 1.0, false);
    assert!(sky_mid > INDOOR_ENCLOSED_SKYLIGHT_FLOOR && sky_mid < 1.0);

    // Outdoor mesh (even when in outdoor sun shadow, sun_shadow_occlusion = 1.0!) retains 100% SkyLight.
    let enc_out = compute_indoor_enclosure_factor([z[0] + r_outer + 50.0, z[1], z[2]], &zones);
    assert_eq!(enc_out, 0.0);
    assert_eq!(compute_indoor_skylight_factor(enc_out, 1.0, false), 1.0);
    assert_eq!(compute_indoor_skylight_factor(enc_out, 0.0, false), 1.0);

    // Indoor sunlit doorway/skylight (`sun_shadow_occlusion = 0.0`) retains 100% SkyLight.
    assert_eq!(compute_indoor_skylight_factor(1.0, 0.0, false), 1.0);

    // Fully `ShadowMode::Occluded` indoor mesh returns exact `0.0`.
    assert_eq!(compute_indoor_skylight_factor(0.0, 0.0, true), 0.0);
    assert_eq!(compute_indoor_skylight_factor(1.0, 1.0, true), 0.0);

    // 2. NaN / Inf / out-of-range safety.
    assert_eq!(
        compute_indoor_enclosure_factor([f32::NAN, 10000.0, 5000.0], &zones),
        0.0
    );
    assert_eq!(
        compute_indoor_enclosure_factor([f32::INFINITY, 10000.0, 5000.0], &zones),
        0.0
    );
    assert_eq!(
        compute_indoor_enclosure_factor(
            [10000.0, 10000.0, 5000.0],
            &[[f32::NAN, 0.0, 0.0, 400.0], [10000.0, 10000.0, 5000.0, -50.0]]
        ),
        0.0
    );
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0] {
        let s = compute_indoor_skylight_factor(bad, 1.0, false);
        assert!(s.is_finite() && (0.0..=1.0).contains(&s));
        assert_eq!(s, 1.0);
        let s2 = compute_indoor_skylight_factor(1.0, bad, false);
        assert!(s2.is_finite() && (0.0..=1.0).contains(&s2));
        assert_eq!(s2, 1.0);
    }
    assert_eq!(
        compute_indoor_skylight_factor(5.0, 5.0, false),
        INDOOR_ENCLOSED_SKYLIGHT_FLOOR
    );

    // 3. `pack_sm3_constants` AmbientColorAndSkyFactor routing + NaN safety.
    let mut compiled = compile_sm3_to_wgsl(&synth_ps_copy_const_bytes(1)).expect("compile ps");
    compiled.param_map.push(Sm3ParamBinding {
        name: "AmbientColorAndSkyFactor".into(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 1,
        num_registers: 1,
    });
    let (_, _, _, byte_len) = sm3_constants_layout(&compiled).expect("layout");
    let frame = synth_frame_uniforms([-0.45, 10.0, 2.0]);

    for (batch, expected_w) in [
        (Sm3BatchUniforms::default(), 1.0f32),
        (
            Sm3BatchUniforms {
                indoor_sky_enclosure: 1.0,
                ..Default::default()
            },
            INDOOR_ENCLOSED_SKYLIGHT_FLOOR,
        ),
        (
            Sm3BatchUniforms {
                indoor_sky_enclosure: f32::NAN,
                ..Default::default()
            },
            1.0,
        ),
        (
            Sm3BatchUniforms {
                sky_occluded: true,
                indoor_sky_enclosure: 0.0,
                ..Default::default()
            },
            0.0,
        ),
    ] {
        let mut buf = vec![0u8; byte_len];
        pack_sm3_constants(
            &compiled,
            &Sm3UniformExpressionSet::default(),
            &Sm3MaterialData::default(),
            &frame,
            &batch,
            &mut buf,
        );
        let amb = read_vec4_le(&buf, 1);
        assert!(
            (amb[3] - expected_w).abs() < 1e-6,
            "AmbientColorAndSkyFactor.w expected {expected_w}, got {}",
            amb[3]
        );
    }

    // 4. `set_scene_indoor_occlusion_zones` filters NaN/Inf/non-positive radii and caps cleanly.
    let mut noisy = vec![
        [f32::NAN, 0.0, 0.0, 300.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, -10.0],
    ];
    for i in 0..20 {
        noisy.push([i as f32 * 1000.0, 0.0, 0.0, 300.0]);
    }
    set_scene_indoor_occlusion_zones(&noisy);
    let stored = current_scene_indoor_occlusion_zones();
    assert_eq!(stored.len(), 12);
    assert!(stored.iter().all(|s| s.iter().all(|v| v.is_finite()) && s[3] > 0.0));
    set_scene_indoor_occlusion_zones(&[]);
    assert!(current_scene_indoor_occlusion_zones().is_empty());
}

#[test]
fn headless_gpu_per_instance_linear_vs_sdf_and_indoor_skylight_readback_e2e() {
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("SKIP: no headless wgpu adapter available in environment");
        return;
    };

    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave22 rgba32f target"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let static_globals_layout =
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wave22 static globals layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(STATIC_GLOBALS_BYTES as u64),
                },
                count: None,
            }],
        });
    let empty_sampler_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave22 empty sampler layout"),
        entries: &[],
    });
    let empty_sampler_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wave22 empty sampler bg"),
        layout: &empty_sampler_layout,
        entries: &[],
    });
    let static_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wave22 static fullscreen vb"),
        contents: &pack_static_fullscreen_vertices(),
        usage: wgpu::BufferUsages::VERTEX,
    });
    let static_vlb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wave22 static vlight vb"),
        contents: &[0u8; 3 * VERTEX_LIGHT_STRIDE_BYTES],
        usage: wgpu::BufferUsages::VERTEX,
    });

    // =========================================================================
    // Subtest A: Per-instance Linear (`ShadowMode::Factor`) vs SDF (`DistanceField`)
    //            vs `Occluded` GPU pixel readback on wrapped `AdditiveSunLight`
    // =========================================================================
    let sun_ps = CompiledSm3Shader {
        stage: Sm3Stage::Fragment,
        wgsl: "\
struct Sm3Constants { c: array<vec4<f32>, 4>, }\n\
@group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;\n\
struct FsIn {\n\
    @location(0) v0: vec4<f32>,\n\
}\n\
struct FsOut {\n\
    @location(0) oC0: vec4<f32>,\n\
}\n\
@fragment\n\
fn fs_main(inp: FsIn) -> FsOut {\n\
    let df = sm3_c.c[2u];\n\
    let sample_val = 0.40;\n\
    let vis = pow(clamp((sample_val + df.x) * df.y, 0.0, 1.0), df.z);\n\
    var oC0: vec4<f32> = vec4<f32>(vis, vis, vis, 1.0) + inp.v0 * 0.0;\n\
    var res: FsOut;\n\
    res.oC0 = oC0;\n\
    return res;\n\
}\n"
        .to_string(),
        inputs: vec![Sm3InputSemantic {
            semantic: Sm3Semantic::TexCoord,
            usage_index: 0,
            reg: 0,
            write_mask: 0xF,
            wgsl_location: Some(0),
        }],
        outputs: Vec::new(),
        const_slots_used: vec![2],
        inline_defs: Vec::new(),
        samplers_used: Vec::new(),
        bool_regs_used: Vec::new(),
        int_regs_used: Vec::new(),
        param_map: vec![Sm3ParamBinding {
            name: "DistanceFieldParameters".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 2,
            num_registers: 1,
        }],
        const_buffer_len: 4,
        uses_relative_const: false,
        instruction_count: 4,
    };

    let (sun_ps_wgsl, sun_extras) =
        wrap_static_sm3_ps_wgsl(&sun_ps, Sm3AdapterMode::AdditiveSunLight);
    assert_eq!(sun_extras.occ_vis_loc, Some(1));
    assert_eq!(sun_extras.shadow_linear_loc, Some(2));
    assert!(sun_ps_wgsl.contains("_ow_sh_lin"));
    let sun_vs_wgsl = generate_adapter_vs_wgsl_with_extras(
        &sun_ps,
        Sm3AdapterMode::AdditiveSunLight,
        false,
        Sm3AdapterSemantics::default(),
        sun_extras,
    );

    let (_, _, _, sun_cb_bytes) = sm3_constants_layout(&sun_ps).expect("sun cb layout");
    let mut sun_cb_data = vec![0u8; sun_cb_bytes];
    pack_sm3_constants(
        &sun_ps,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &synth_frame_uniforms([-0.45, 10.0, 2.0]),
        &Sm3BatchUniforms::default(),
        &mut sun_cb_data,
    );
    let sun_cb_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave22 sun cb layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(sun_cb_bytes as u64),
            },
            count: None,
        }],
    });
    let sun_cb_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wave22 sun cb"),
        contents: &sun_cb_data,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let sun_cb_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wave22 sun cb bg"),
        layout: &sun_cb_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: sun_cb_buf.as_entire_binding(),
        }],
    });
    let sun_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave22 sun pipe layout"),
        bind_group_layouts: &[
            Some(&sun_cb_layout),
            Some(&empty_sampler_layout),
            Some(&static_globals_layout),
        ],
        immediate_size: 0,
    });
    let sun_vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave22 sun vs"),
        source: wgpu::ShaderSource::Wgsl(sun_vs_wgsl.into()),
    });
    let sun_fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave22 sun fs"),
        source: wgpu::ShaderSource::Wgsl(sun_ps_wgsl.into()),
    });
    let sun_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave22 sun pipe"),
        layout: Some(&sun_pipe_layout),
        vertex: wgpu::VertexState {
            module: &sun_vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x3,
                        2 => Float32x4,
                        10 => Float32x4
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: INSTANCE_STRIDE_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x4,
                        4 => Float32x4,
                        5 => Float32x4,
                        6 => Float32x4,
                        7 => Float32x4,
                        8 => Float32x4,
                        9 => Float32x4,
                        11 => Float32x4,
                        12 => Float32x4,
                        13 => Float32x4,
                        14 => Float32x4
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_LIGHT_STRIDE_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                }),
            ],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &sun_fs_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba32Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let draw_static = |pipe: &wgpu::RenderPipeline,
                       cb_bg: &wgpu::BindGroup,
                       world_pos: [f32; 3],
                       light_mode_f: f32,
                       shadow_mode_f: f32|
     -> [f32; 4] {
        let g_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave22 draw globals"),
            contents: &pack_static_globals(world_pos),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let g_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave22 draw globals bg"),
            layout: &static_globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: g_buf.as_entire_binding(),
            }],
        });
        let inst_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave22 draw inst"),
            contents: &pack_static_instance(
                world_pos,
                light_mode_f,
                shadow_mode_f,
                [1.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
            ),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave22 static pass"),
        });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wave22 static rp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(pipe);
            rp.set_bind_group(0, cb_bg, &[]);
            rp.set_bind_group(1, &empty_sampler_bg, &[]);
            rp.set_bind_group(2, &g_bg, &[]);
            rp.set_vertex_buffer(0, static_vb.slice(..));
            rp.set_vertex_buffer(1, inst_buf.slice(..));
            rp.set_vertex_buffer(2, static_vlb.slice(..));
            rp.draw(0..3, 0..1);
        }
        queue.submit(Some(enc.finish()));
        readback_rgba32f_center_pixel(&device, &queue, &target_tex)
    };

    // Instance 1: ShadowMode::Factor (`v.l3.w = 1.0`) -> linear identity `0.40` (NOT crushed!).
    let px_linear = draw_static(&sun_pipe, &sun_cb_bg, [0.0, 0.0, 0.0], 2.0, 1.0);
    assert!(
        (px_linear[0] - 0.40).abs() < 1e-3,
        "ShadowMode::Factor instance must evaluate linear shadow 0.40, got {px_linear:?}"
    );
    // Instance 2: ShadowMode::DistanceField (`v.l3.w = 2.0`) -> SDF `((0.40 - 0.45)*10)^2 = 0.0`.
    let px_sdf = draw_static(&sun_pipe, &sun_cb_bg, [0.0, 0.0, 0.0], 2.0, 2.0);
    assert!(
        px_sdf[0].abs() < 1e-3,
        "ShadowMode::DistanceField instance must evaluate SDF 0.0 at d=0.40, got {px_sdf:?}"
    );
    // Instance 3: ShadowMode::Occluded (`v.l3.w = 3.0`) -> occluded `0.0`.
    let px_occ = draw_static(&sun_pipe, &sun_cb_bg, [0.0, 0.0, 0.0], 2.0, 3.0);
    assert!(
        px_occ[0].abs() < 1e-3,
        "ShadowMode::Occluded instance must suppress AdditiveSun to 0.0, got {px_occ:?}"
    );

    // =========================================================================
    // Subtest B: Outdoor vs Indoor Roof-Enclosed `BasePassTextureLm` GPU readback
    //            (proves ONLY cobalt SkyLight attenuates; warm fireplace LightMap is untouched!)
    // =========================================================================
    let indoor_zone = [[10000.0f32, 10000.0, 5000.0, 400.0]];
    let baked_fireplace_lm = [0.40f32, 0.20, 0.05];
    let cobalt_sky = [0.134f32, 0.290, 0.648];

    let c0_outputs = compile_sm3_to_wgsl(&synth_ps_copy_const_bytes(0))
        .expect("compile synth ps for oC0 output descriptor")
        .outputs;
    let bp_ps = CompiledSm3Shader {
        stage: Sm3Stage::Fragment,
        wgsl: "\
struct Sm3Constants { c: array<vec4<f32>, 8>, }\n\
@group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;\n\
struct FsIn {\n\
    @location(0) v0: vec4<f32>,\n\
}\n\
struct FsOut {\n\
    @location(0) oC0: vec4<f32>,\n\
}\n\
@fragment\n\
fn fs_main(inp: FsIn) -> FsOut {\n\
    let lm = vec3<f32>(0.40, 0.20, 0.05) * sm3_c.c[4u].xyz;\n\
    let sky = sm3_c.c[6u].xyz * sm3_c.c[7u].w;\n\
    var oC0: vec4<f32> = vec4<f32>(lm + sky, 1.0) + inp.v0 * 0.0;\n\
    var res: FsOut;\n\
    res.oC0 = oC0;\n\
    return res;\n\
}\n"
        .to_string(),
        inputs: vec![Sm3InputSemantic {
            semantic: Sm3Semantic::TexCoord,
            usage_index: 0,
            reg: 0,
            write_mask: 0xF,
            wgsl_location: Some(0),
        }],
        outputs: c0_outputs,
        const_slots_used: vec![4, 5, 6, 7],
        inline_defs: Vec::new(),
        samplers_used: Vec::new(),
        bool_regs_used: Vec::new(),
        int_regs_used: Vec::new(),
        param_map: vec![
            Sm3ParamBinding {
                name: "LightMapScale".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 4,
                num_registers: 2,
            },
            Sm3ParamBinding {
                name: "UpperSkyColor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 6,
                num_registers: 1,
            },
            Sm3ParamBinding {
                name: "AmbientColorAndSkyFactor".into(),
                reg_set: Sm3ParamRegSet::Float4,
                base_index: 7,
                num_registers: 1,
            },
        ],
        const_buffer_len: 8,
        uses_relative_const: false,
        instruction_count: 6,
    };

    let (bp_ps_wgsl, bp_extras) =
        wrap_static_sm3_ps_wgsl(&bp_ps, Sm3AdapterMode::BasePassTextureLm);
    assert!(bp_extras.occ_vis_loc.is_some());
    let bp_vs_wgsl = generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
        &bp_ps,
        Sm3AdapterMode::BasePassTextureLm,
        false,
        Sm3AdapterSemantics::default(),
        bp_extras,
        &indoor_zone,
    );

    let (_, _, _, bp_cb_bytes) = sm3_constants_layout(&bp_ps).expect("bp cb layout");
    let mut bp_cb_data = vec![0u8; bp_cb_bytes];
    pack_sm3_constants(
        &bp_ps,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &synth_frame_uniforms([-0.45, 10.0, 2.0]),
        &Sm3BatchUniforms {
            use_raw_sky: true,
            ..Default::default()
        },
        &mut bp_cb_data,
    );
    let bp_cb_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave22 bp cb layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(bp_cb_bytes as u64),
            },
            count: None,
        }],
    });
    let bp_cb_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("wave22 bp cb"),
        contents: &bp_cb_data,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let bp_cb_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wave22 bp cb bg"),
        layout: &bp_cb_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: bp_cb_buf.as_entire_binding(),
        }],
    });
    let bp_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave22 bp pipe layout"),
        bind_group_layouts: &[
            Some(&bp_cb_layout),
            Some(&empty_sampler_layout),
            Some(&static_globals_layout),
        ],
        immediate_size: 0,
    });
    let bp_vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave22 bp vs"),
        source: wgpu::ShaderSource::Wgsl(bp_vs_wgsl.into()),
    });
    let bp_fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave22 bp fs"),
        source: wgpu::ShaderSource::Wgsl(bp_ps_wgsl.into()),
    });
    let bp_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave22 bp pipe"),
        layout: Some(&bp_pipe_layout),
        vertex: wgpu::VertexState {
            module: &bp_vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x3,
                        2 => Float32x4,
                        10 => Float32x4
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: INSTANCE_STRIDE_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x4,
                        4 => Float32x4,
                        5 => Float32x4,
                        6 => Float32x4,
                        7 => Float32x4,
                        8 => Float32x4,
                        9 => Float32x4,
                        11 => Float32x4,
                        12 => Float32x4,
                        13 => Float32x4,
                        14 => Float32x4
                    ],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_LIGHT_STRIDE_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![15 => Uint32x4],
                }),
            ],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &bp_fs_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba32Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    // 1. Outdoor lightmapped mesh: 100% SkyLight + 100% baked lightmap.
    let px_outdoor = draw_static(&bp_pipe, &bp_cb_bg, [20000.0, 10000.0, 5000.0], 2.0, 2.0);
    for ch in 0..3 {
        let expected = baked_fireplace_lm[ch] + cobalt_sky[ch];
        assert!(
            (px_outdoor[ch] - expected).abs() < 1e-3,
            "outdoor ch={ch}: expected {expected}, got {}",
            px_outdoor[ch]
        );
    }

    // 2. Indoor roof-enclosed lightmapped mesh (`ShadowMode::DistanceField`): SkyLight attenuated
    //    to `INDOOR_ENCLOSED_SKYLIGHT_FLOOR`, warm baked lightmap 100% untouched!
    let px_indoor_lm = draw_static(&bp_pipe, &bp_cb_bg, [10000.0, 10000.0, 5000.0], 2.0, 2.0);
    for ch in 0..3 {
        let expected = baked_fireplace_lm[ch] + INDOOR_ENCLOSED_SKYLIGHT_FLOOR * cobalt_sky[ch];
        assert!(
            (px_indoor_lm[ch] - expected).abs() < 1e-3,
            "indoor enclosed ch={ch}: expected {expected}, got {}",
            px_indoor_lm[ch]
        );
    }
    // Verify blue sky excess was reduced much more than warm red lightmap.
    assert!(
        (px_outdoor[2] - px_indoor_lm[2]) > 4.0 * (px_outdoor[0] - px_indoor_lm[0]),
        "cobalt sky attenuation must reduce blue channel ~4.8x more than red"
    );

    // 3. Indoor `ShadowMode::Occluded` mesh (`v.l3.w = 3.0`): 0% SkyLight, 100% baked lightmap!
    let px_indoor_occ = draw_static(&bp_pipe, &bp_cb_bg, [10000.0, 10000.0, 5000.0], 2.0, 3.0);
    for ch in 0..3 {
        assert!(
            (px_indoor_occ[ch] - baked_fireplace_lm[ch]).abs() < 1e-3,
            "ShadowMode::Occluded ch={ch}: expected pure baked lm {}, got {}",
            baked_fireplace_lm[ch],
            px_indoor_occ[ch]
        );
    }

    // =========================================================================
    // Subtest C: Terrain indoor roof-enclosed `SkyLight` attenuation GPU readback
    // =========================================================================
    let (terr_ps_wgsl, w_loc, sky_loc) = wrap_terrain_layer_ps_wgsl_with_indoor_sky_vis(
        &bp_ps,
        Sm3AdapterMode::BasePassTextureLm,
        true,
    )
    .expect("wrap terrain ps with indoor sky vis");
    assert!(sky_loc.is_some());
    let terr_vs_wgsl = generate_terrain_adapter_vs_wgsl_with_indoor_zones(
        &bp_ps,
        Sm3AdapterMode::BasePassTextureLm,
        Some(w_loc),
        sky_loc,
        Sm3AdapterSemantics::default(),
        &indoor_zone,
    );
    let terr_globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave22 terrain globals layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(TERRAIN_SM3_GLOBALS_BYTES),
            },
            count: None,
        }],
    });
    let terr_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave22 terrain pipe layout"),
        bind_group_layouts: &[
            Some(&bp_cb_layout),
            Some(&empty_sampler_layout),
            Some(&terr_globals_layout),
        ],
        immediate_size: 0,
    });
    let terr_vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave22 terrain vs"),
        source: wgpu::ShaderSource::Wgsl(terr_vs_wgsl.into()),
    });
    let terr_fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave22 terrain fs"),
        source: wgpu::ShaderSource::Wgsl(terr_ps_wgsl.into()),
    });
    let terr_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave22 terrain pipe"),
        layout: Some(&terr_pipe_layout),
        vertex: wgpu::VertexState {
            module: &terr_vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: TERRAIN_VERTEX_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3,
                    1 => Float32x3,
                    2 => Float32x2,
                    3 => Float32x4,
                    4 => Uint32x4,
                    5 => Float32x4
                ],
            })],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &terr_fs_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba32Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let draw_terrain = |world_origin: [f32; 3]| -> [f32; 4] {
        let mut vp = Mat4::IDENTITY;
        vp.cols[3][0] = -world_origin[0];
        vp.cols[3][1] = -world_origin[1];
        vp.cols[3][2] = -world_origin[2];
        vp.cols[3][3] = 1.0;
        let tg_bytes = pack_terrain_sm3_globals_with_lm(
            &vp,
            world_origin,
            [0.0, 0.0, 1.0],
            [1.0, 1.0],
            [0.0, 0.0],
            0.0,
            0,
            [1.0, 1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0, 0.0],
        );
        let tg_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave22 terrain globals"),
            contents: &tg_bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let tg_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave22 terrain globals bg"),
            layout: &terr_globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: tg_buf.as_entire_binding(),
            }],
        });
        let tvb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("wave22 terrain vb"),
            contents: &pack_terrain_fullscreen_vertices(world_origin),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wave22 terrain pass"),
        });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wave22 terrain rp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&terr_pipe);
            rp.set_bind_group(0, &bp_cb_bg, &[]);
            rp.set_bind_group(1, &empty_sampler_bg, &[]);
            rp.set_bind_group(2, &tg_bg, &[]);
            rp.set_vertex_buffer(0, tvb.slice(..));
            rp.draw(0..3, 0..1);
        }
        queue.submit(Some(enc.finish()));
        readback_rgba32f_center_pixel(&device, &queue, &target_tex)
    };

    let px_terr_out = draw_terrain([20000.0, 10000.0, 5000.0]);
    let px_terr_in = draw_terrain([10000.0, 10000.0, 5000.0]);
    for ch in 0..3 {
        let exp_out = baked_fireplace_lm[ch] + cobalt_sky[ch];
        let exp_in = baked_fireplace_lm[ch] + INDOOR_ENCLOSED_SKYLIGHT_FLOOR * cobalt_sky[ch];
        assert!(
            (px_terr_out[ch] - exp_out).abs() < 1e-3,
            "outdoor terrain ch={ch}: expected {exp_out}, got {}",
            px_terr_out[ch]
        );
        assert!(
            (px_terr_in[ch] - exp_in).abs() < 1e-3,
            "indoor roof-covered terrain ch={ch}: expected {exp_in}, got {}",
            px_terr_in[ch]
        );
    }

    assert_no_gpu_errors(&errors);
}

fn find_local_bl2_cooked_dir() -> Option<PathBuf> {
    let check = |cand: &Path| -> Option<PathBuf> {
        if cand.join("Glacial_P.upk").is_file() || cand.join("glacial_p.upk").is_file() {
            return Some(cand.to_path_buf());
        }
        for sub in [
            "WillowGame/CookedPCConsole",
            "steamassets/willowgame/cookedpcconsole",
        ] {
            let p = cand.join(sub);
            if p.join("Glacial_P.upk").is_file() || p.join("glacial_p.upk").is_file() {
                return Some(p);
            }
        }
        None
    };
    for key in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
        "OW_GAME_DIR",
        "BL2_GAME_DIR",
    ] {
        if let Some(val) = std::env::var_os(key)
            && let Some(found) = check(Path::new(&val))
        {
            return Some(found);
        }
    }
    let mut fallbacks = vec![
        PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2"),
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
    ];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        fallbacks.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
    }
    fallbacks.into_iter().find_map(|p| check(&p))
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_4map_shadow_map_2d_linear_vs_sdf_census() {
    let cooked = find_local_bl2_cooked_dir()
        .expect("local Borderlands 2 CookedPCConsole directory not found");
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let mut total_shadowed = 0usize;
    let mut total_linear = 0usize;
    let mut total_sdf = 0usize;

    for map in maps {
        let mut defs = ow_defs::DefStore::open(
            cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .unwrap_or_else(|e| panic!("{map}: DefStore::open failed: {e}"));
        let mut space = ow_object::heap::ObjectSpace::new();
        let pkg = ow_core::PackageName::parse(map).expect("parse map package name");
        let scene = ow_assets::scene::Scene::load(
            &mut defs,
            &mut space,
            &ow_assets::scene::SceneAssets::new(cooked.clone()),
            &pkg,
        )
        .unwrap_or_else(|e| panic!("{map}: Scene::load failed: {e}"));
        let lights = ow_host::lighting::SceneLights::read(&mut defs, &mut space, &scene);
        let sun = lights
            .sun
            .as_ref()
            .unwrap_or_else(|| panic!("{map}: missing dominant sun"));
        let baked = ow_host::lightmap::SceneLighting::read(&defs, &scene, sun.light_guid);
        assert_eq!(
            baked.census.refused, 0,
            "{map}: lightmap refusals: {:?}",
            baked.errors
        );

        let sdf_params = lights.sun_tod.sdf_shadow_params();
        let mut map_linear = 0usize;
        let mut map_sdf = 0usize;
        for comp in baked.components.values() {
            if let Some(ref sm) = comp.shadow {
                let resolved = resolve_distance_field_parameters(sm.shadow_factor, sdf_params);
                assert!(resolved.iter().all(|v| v.is_finite()));
                if sm.shadow_factor {
                    map_linear += 1;
                    assert_eq!(resolved, LINEAR_SHADOW_FACTOR_DF_PARAMS);
                } else {
                    map_sdf += 1;
                    assert!(resolved[1] > 0.0 && resolved[2] > 0.0);
                }
            }
        }
        let map_total = map_linear + map_sdf;
        total_shadowed += map_total;
        total_linear += map_linear;
        total_sdf += map_sdf;
        eprintln!(
            "[wave22 census] {map}: shadowed={map_total} (linear_factor={map_linear}, sdf={map_sdf}, occluded={})",
            baked.census.sun_occluded
        );
    }
    assert!(
        total_shadowed > 0,
        "expected non-zero ShadowMap2D components across 4 maps"
    );
    eprintln!(
        "[wave22 census] TOTAL across 4 maps: shadowed={total_shadowed} (linear_factor={total_linear}, sdf={total_sdf})"
    );
}
