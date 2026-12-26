//! Wave 33-B synthetic unit + Naga/WGSL + headless-`wgpu` GPU pixel-readback E2E tests for
//! SM3 indoor roof-occluded `SkyLight` parity (`crates/ow-host/src/sm3_runtime.rs`):
//! 1. Verifies calibrated indoor `SkyLight` floor constants (`INDOOR_ENCLOSED_SKYLIGHT_FLOOR = 0.15`,
//!    `INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR = 0.30`, `INDOOR_ENCLOSED_TERRAIN_SKYLIGHT_FLOOR = 0.55`,
//!    all `UNVERIFIED` against live `Borderlands2.exe`) and hemisphere roof-occlusion helpers
//!    (`compute_indoor_hemisphere_skylight_floor`, `compute_indoor_skylight_factor_hemisphere`)
//!    including NaN/Inf/out-of-range safety.
//! 2. Verifies `generate_adapter_vs_wgsl_with_extras_and_indoor_zones` emits hemisphere-weighted
//!    roof-occlusion attenuation (`lm_zenith = clamp(wn.z, 0.0, 1.0)`) on lightmapped static meshes
//!    and world-baked/instanced origin fallback (`select(v.m3.xyz, world.xyz, length(v.m3.xyz) < 1e-3)`)
//!    on unlightmapped indoor movers while leaving empty-zone outdoor shaders untouched.
//! 3. Proves on real `GPU_LOCK`-serialized headless `wgpu` pixel readback that:
//!    - Outdoor meshes remain bit-identical (`100%` baked lightmap + `100%` `SkyLight`, finite)
//!      for upward, vertical, and downward surface normals.
//!    - Indoor roof-occluded upward-facing meshes (`wn.z = +1`) suppress outdoor cobalt `SkyLight`
//!      to `INDOOR_ENCLOSED_SKYLIGHT_FLOOR` (`15%`) while keeping `100%` warm baked lightmap.
//!    - Indoor vertical walls (`wn.z = 0`) and downward ceiling soffits (`wn.z = -1`) preserve
//!      subtle indirect bounce at `INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR` (`30%`).
//!    - Indoor transition doorway vertices ramp smoothly between indoor floor and `1.0`.
//!    - `ShadowMode::Occluded` indoor meshes stay at exact `0%` `SkyLight` + `100%` baked lightmap.
//!    - Unlightmapped indoor movers (`BasePassNoLm`) zero outdoor `SkyLight` for both instanced
//!      (`v.m3.xyz`) and world-baked (`v.m3.xyz == 0`) positions while keeping outdoor instances
//!      at `100%` `SkyLight`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). 100% synthetic fixtures (`AGENTS.md` Rule 9).

use std::sync::{Arc, Mutex};

use ow_host::draw::{Sm3MaterialData, VERTEX_BYTES};
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::sm3_runtime::{
    INDOOR_ENCLOSED_SKYLIGHT_FLOOR, INDOOR_ENCLOSED_TERRAIN_SKYLIGHT_FLOOR,
    INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR, Sm3AdapterMode, Sm3AdapterSemantics, Sm3BatchUniforms,
    Sm3FrameUniforms, compute_indoor_enclosure_factor, compute_indoor_hemisphere_skylight_floor,
    compute_indoor_occlusion_zones, compute_indoor_skylight_factor,
    compute_indoor_skylight_factor_hemisphere, generate_adapter_vs_wgsl_with_extras_and_indoor_zones,
    pack_sm3_constants, sm3_constants_layout, wrap_static_sm3_ps_wgsl,
};
use ow_host::sm3_wgsl::{
    CompiledSm3Shader, SM3_END_TOKEN, SM3_PS_VERSION, Sm3InputSemantic, Sm3OutputSemantic,
    Sm3ParamBinding, Sm3ParamRegSet, Sm3Semantic, Sm3Stage, Sm3UniformExpressionSet,
    compile_sm3_to_wgsl,
};
use wgpu::util::DeviceExt;

const STATIC_GLOBALS_BYTES: usize = 480;
const INSTANCE_STRIDE_BYTES: usize = 176;
const VERTEX_LIGHT_STRIDE_BYTES: usize = 16;

/// Serializes headless `wgpu` device creation and GPU readback across parallel tests.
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
        label: Some("wave33-sm3-indoor-skylight-e2e"),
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

fn synth_frame_uniforms() -> Sm3FrameUniforms {
    Sm3FrameUniforms {
        view_proj: Mat4::IDENTITY,
        inv_view_proj: Mat4::IDENTITY,
        viewport_size: [1280, 720],
        near_plane: 10.0,
        camera_pos: [0.0, 0.0, 0.0],
        sun_dir: [0.0, 0.0, 1.0],
        sun_color: [1.0, 0.95, 0.9],
        sky_upper: [0.12, 0.28, 0.72],
        sky_lower: [0.05, 0.06, 0.08],
        raw_sky_upper: [0.12, 0.28, 0.72],
        raw_sky_lower: [0.05, 0.06, 0.08],
        lightmap_tint: [1.0, 1.0, 1.0],
        tod_specular_tint: [1.0, 1.0, 1.0],
        sdf_shadow_params: [-0.45, 10.0, 2.0],
        rim_color: [0.4, 0.5, 0.8],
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

fn pack_static_globals(view_proj: &Mat4, exposure: f32) -> Vec<u8> {
    let mut words = vec![0.0f32; STATIC_GLOBALS_BYTES / 4];
    for c in 0..4 {
        for r in 0..4 {
            words[c * 4 + r] = view_proj.cols[c][r];
        }
    }
    words[16 + 2] = 1.0; // sun_dir = +Z
    words[16 + 4 * 4] = exposure; // params.x
    let mut out = Vec::with_capacity(STATIC_GLOBALS_BYTES);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

fn pack_static_fullscreen_vertices(normal: [f32; 3], offset: [f32; 3]) -> Vec<u8> {
    let positions = [
        [-1.0 + offset[0], -1.0 + offset[1], offset[2]],
        [3.0 + offset[0], -1.0 + offset[1], offset[2]],
        [-1.0 + offset[0], 3.0 + offset[1], offset[2]],
    ];
    let mut out = Vec::with_capacity(3 * VERTEX_BYTES);
    for pos in positions {
        for f in [
            pos[0], pos[1], pos[2], normal[0], normal[1], normal[2], 0.5, 0.5, 0.5, 0.5, 1.0, 0.0,
            0.0, 1.0,
        ] {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
    assert_eq!(out.len(), 3 * VERTEX_BYTES);
    out
}

fn pack_static_instance(
    translation: [f32; 3],
    lm_scale_0: [f32; 3],
    light_mode_f: f32,
    shadow_mode_f: f32,
) -> Vec<u8> {
    let mut words = Vec::with_capacity(INSTANCE_STRIDE_BYTES / 4);
    words.extend_from_slice(&[
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        translation[0],
        translation[1],
        translation[2],
        1.0,
    ]);
    words.extend_from_slice(&[
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
    ]);
    words.extend_from_slice(&[1.0, 1.0, 0.0, 0.0]);
    words.extend_from_slice(&[1.0, 1.0, 0.0, 0.0]);
    words.extend_from_slice(&[lm_scale_0[0], lm_scale_0[1], lm_scale_0[2], light_mode_f]);
    words.extend_from_slice(&[1.0, 1.0, 1.0, shadow_mode_f]);
    let mut out = Vec::with_capacity(INSTANCE_STRIDE_BYTES);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    assert_eq!(out.len(), INSTANCE_STRIDE_BYTES);
    out
}

fn readback_rgba32f_center_pixel(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
) -> [f32; 4] {
    let bytes_per_row = 256u32;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave33 readback"),
        size: u64::from(bytes_per_row * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("wave33 copy"),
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
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(4),
            },
        },
        wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(enc.finish()));

    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("map channel")
        .expect("map staging buffer");
    let data = slice.get_mapped_range().expect("mapped range");
    let off = (2 * bytes_per_row + 2 * 16) as usize;
    let px = [
        f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]),
        f32::from_le_bytes([data[off + 4], data[off + 5], data[off + 6], data[off + 7]]),
        f32::from_le_bytes([data[off + 8], data[off + 9], data[off + 10], data[off + 11]]),
        f32::from_le_bytes([
            data[off + 12],
            data[off + 13],
            data[off + 14],
            data[off + 15],
        ]),
    ];
    drop(data);
    staging.unmap();
    px
}

fn synth_skylight_basepass_ps() -> CompiledSm3Shader {
    CompiledSm3Shader {
        stage: Sm3Stage::Fragment,
        wgsl: "struct Sm3Constants {\n\
                   c: array<vec4<f32>, 8>,\n\
               }\n\
               @group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;\n\
               struct FsIn {\n\
                   @location(0) i0: vec4<f32>,\n\
               }\n\
               struct FsOut {\n\
                   @location(0) oC0: vec4<f32>,\n\
               }\n\
               @fragment\n\
               fn fs_main(inp: FsIn) -> FsOut {\n\
                   let lm_term = sm3_c.c[4u].rgb;\n\
                   let sky_term = sm3_c.c[6u].rgb * sm3_c.c[7u].w;\n\
                   let oC0 = vec4<f32>(lm_term + sky_term, 1.0);\n\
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
        outputs: vec![Sm3OutputSemantic {
            semantic: Sm3Semantic::Color,
            usage_index: 0,
            reg: 0,
            wgsl_location: Some(0),
            is_builtin_depth: false,
            is_builtin_position: false,
        }],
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
    }
}

#[test]
fn wave33_indoor_hemisphere_skylight_floors_and_nan_safety() {
    // Calibrated floors strictly ordered in (0, 1).
    assert!((INDOOR_ENCLOSED_SKYLIGHT_FLOOR - 0.15).abs() < 1e-6);
    assert!((INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR - 0.30).abs() < 1e-6);
    assert!((INDOOR_ENCLOSED_TERRAIN_SKYLIGHT_FLOOR - 0.55).abs() < 1e-6);
    assert!(INDOOR_ENCLOSED_SKYLIGHT_FLOOR > 0.0);
    assert!(INDOOR_ENCLOSED_SKYLIGHT_FLOOR < INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR);
    assert!(INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR < INDOOR_ENCLOSED_TERRAIN_SKYLIGHT_FLOOR);
    assert!(INDOOR_ENCLOSED_TERRAIN_SKYLIGHT_FLOOR < 1.0);

    // Hemisphere roof-occlusion floor: zenith (+Z) gets deepest attenuation, walls/soffits preserve bounce.
    assert!(
        (compute_indoor_hemisphere_skylight_floor(1.0) - INDOOR_ENCLOSED_SKYLIGHT_FLOOR).abs()
            < 1e-6
    );
    assert!(
        (compute_indoor_hemisphere_skylight_floor(0.0) - INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR).abs()
            < 1e-6
    );
    assert!(
        (compute_indoor_hemisphere_skylight_floor(-1.0) - INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR)
            .abs()
            < 1e-6
    );
    let mid_floor = compute_indoor_hemisphere_skylight_floor(0.5);
    assert!(
        (mid_floor - 0.5 * (INDOOR_ENCLOSED_SKYLIGHT_FLOOR + INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR))
            .abs()
            < 1e-6
    );
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let f = compute_indoor_hemisphere_skylight_floor(bad);
        assert!(f.is_finite() && (f - INDOOR_ENCLOSED_SKYLIGHT_FLOOR).abs() < 1e-6);
    }

    // Hemisphere SkyLight factor: outdoor always 1.0, fully_occluded always 0.0, indoor normal-weighted.
    for nz in [-1.0, 0.0, 0.5, 1.0] {
        assert_eq!(compute_indoor_skylight_factor_hemisphere(0.0, 1.0, nz, false), 1.0);
        assert_eq!(compute_indoor_skylight_factor_hemisphere(1.0, 0.0, nz, false), 1.0);
        assert_eq!(compute_indoor_skylight_factor_hemisphere(1.0, 1.0, nz, true), 0.0);
        assert_eq!(compute_indoor_skylight_factor_hemisphere(0.0, 0.0, nz, true), 0.0);
    }
    let indoor_up = compute_indoor_skylight_factor_hemisphere(1.0, 1.0, 1.0, false);
    let indoor_wall = compute_indoor_skylight_factor_hemisphere(1.0, 1.0, 0.0, false);
    assert!((indoor_up - INDOOR_ENCLOSED_SKYLIGHT_FLOOR).abs() < 1e-6);
    assert!((indoor_wall - INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR).abs() < 1e-6);
    assert!(indoor_up < indoor_wall && indoor_wall < 1.0);

    // Consistency with scalar `compute_indoor_skylight_factor` at zenith (+Z).
    for enc in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let a = compute_indoor_skylight_factor(enc, 1.0, false);
        let b = compute_indoor_skylight_factor_hemisphere(enc, 1.0, 1.0, false);
        assert!((a - b).abs() < 1e-6, "enc={enc}: {a} vs {b}");
    }

    // Non-finite inputs never produce NaN/Inf.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0] {
        let v = compute_indoor_skylight_factor_hemisphere(bad, 1.0, 1.0, false);
        assert!(v.is_finite() && (0.0..=1.0).contains(&v));
        let v2 = compute_indoor_skylight_factor_hemisphere(1.0, bad, 1.0, false);
        assert!(v2.is_finite() && (0.0..=1.0).contains(&v2));
        let v3 = compute_indoor_skylight_factor_hemisphere(1.0, 1.0, bad, false);
        assert!(v3.is_finite() && (0.0..=1.0).contains(&v3));
    }
}

#[test]
fn wave33_adapter_wgsl_hemisphere_roof_weighting_and_mover_origin_guard() {
    let mut compiled = compile_sm3_to_wgsl(&synth_ps_copy_const_bytes(1)).expect("compile ps");
    compiled.param_map.push(Sm3ParamBinding {
        name: "AmbientColorAndSkyFactor".into(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 1,
        num_registers: 1,
    });
    let (_, extras) = wrap_static_sm3_ps_wgsl(&compiled, Sm3AdapterMode::BasePassTextureLm);
    assert!(extras.occ_vis_loc.is_some());

    let zone = [[10000.0f32, 10000.0, 5000.0, 600.0]];
    let vs_lm = generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
        &compiled,
        Sm3AdapterMode::BasePassTextureLm,
        false,
        Sm3AdapterSemantics::default(),
        extras,
        &zone,
    );
    assert!(
        vs_lm.contains("let lm_zenith = clamp(wn.z, 0.0, 1.0);"),
        "expected hemisphere zenith weight in lightmapped adapter VS"
    );
    assert!(
        vs_lm.contains("mix(0.300, 0.150, lm_zenith)"),
        "expected calibrated wall(0.300)->zenith(0.150) floor mix in VS"
    );

    let vs_outdoor = generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
        &compiled,
        Sm3AdapterMode::BasePassTextureLm,
        false,
        Sm3AdapterSemantics::default(),
        extras,
        &[],
    );
    assert!(
        !vs_outdoor.contains("lm_zenith") && !vs_outdoor.contains("lm_sky_vis"),
        "empty indoor zones must not emit indoor SkyLight attenuation code"
    );

    let (_, mover_extras) = wrap_static_sm3_ps_wgsl(&compiled, Sm3AdapterMode::BasePassNoLm);
    let vs_mover = generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
        &compiled,
        Sm3AdapterMode::BasePassNoLm,
        false,
        Sm3AdapterSemantics::default(),
        mover_extras,
        &zone,
    );
    assert!(
        vs_mover.contains("select(v.m3.xyz, world.xyz, length(v.m3.xyz) < 1e-3)"),
        "unlightmapped mover VS must fall back to world.xyz for zero-origin world-baked batches"
    );
}

#[test]
fn wave33_headless_gpu_hemisphere_roof_occlusion_and_outdoor_parity_e2e() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        eprintln!("skipping GPU readback: no headless wgpu adapter available");
        return;
    };

    // Synthetic indoor room cluster + distant outdoor cluster.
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
    let indoor_zones = compute_indoor_occlusion_zones(&occ, &open);
    assert_eq!(indoor_zones.len(), 1);
    let z = indoor_zones[0];
    assert!(
        (compute_indoor_enclosure_factor([z[0], z[1], z[2]], &indoor_zones) - 1.0).abs() < 1e-6
    );

    let bp_ps = synth_skylight_basepass_ps();
    let frame = synth_frame_uniforms();
    let cobalt_sky = frame.raw_sky_upper;
    let baked_fireplace_lm = [0.65f32, 0.32, 0.10];

    let (_, _, _, cb_bytes) = sm3_constants_layout(&bp_ps).expect("cb layout");
    let mut cb_data = vec![0u8; cb_bytes];
    pack_sm3_constants(
        &bp_ps,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &frame,
        &Sm3BatchUniforms {
            lightmap_scale_0: baked_fireplace_lm,
            use_raw_sky: true,
            ..Default::default()
        },
        &mut cb_data,
    );

    let cb_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w33 cb layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(cb_bytes as u64),
            },
            count: None,
        }],
    });
    let cb_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("w33 cb"),
        contents: &cb_data,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let cb_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("w33 cb bg"),
        layout: &cb_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: cb_buf.as_entire_binding(),
        }],
    });
    let empty_sampler_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w33 empty sampler layout"),
        entries: &[],
    });
    let empty_sampler_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("w33 empty sampler bg"),
        layout: &empty_sampler_layout,
        entries: &[],
    });
    let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w33 globals layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(STATIC_GLOBALS_BYTES as u64),
            },
            count: None,
        }],
    });
    let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w33 pipe layout"),
        bind_group_layouts: &[
            Some(&cb_layout),
            Some(&empty_sampler_layout),
            Some(&globals_layout),
        ],
        immediate_size: 0,
    });

    let build_pipe = |mode: Sm3AdapterMode| -> wgpu::RenderPipeline {
        let (ps_wgsl, extras) = wrap_static_sm3_ps_wgsl(&bp_ps, mode);
        assert!(extras.occ_vis_loc.is_some());
        let vs_wgsl = generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
            &bp_ps,
            mode,
            false,
            Sm3AdapterSemantics::default(),
            extras,
            &indoor_zones,
        );
        let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w33 vs"),
            source: wgpu::ShaderSource::Wgsl(vs_wgsl.into()),
        });
        let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("w33 fs"),
            source: wgpu::ShaderSource::Wgsl(ps_wgsl.into()),
        });
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("w33 pipe"),
            layout: Some(&pipe_layout),
            vertex: wgpu::VertexState {
                module: &vs_mod,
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
                module: &fs_mod,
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
        })
    };

    let lm_pipe = build_pipe(Sm3AdapterMode::BasePassTextureLm);
    let mover_pipe = build_pipe(Sm3AdapterMode::BasePassNoLm);

    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w33 target"),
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
    let vl_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("w33 vl"),
        contents: &vec![0u8; 3 * VERTEX_LIGHT_STRIDE_BYTES],
        usage: wgpu::BufferUsages::VERTEX,
    });

    let draw = |pipe: &wgpu::RenderPipeline,
                vertex_offset: [f32; 3],
                inst_translation: [f32; 3],
                normal: [f32; 3],
                light_mode_f: f32,
                shadow_mode_f: f32|
     -> [f32; 4] {
        let world_center = [
            vertex_offset[0] + inst_translation[0],
            vertex_offset[1] + inst_translation[1],
            vertex_offset[2] + inst_translation[2],
        ];
        let mut vp = Mat4::IDENTITY;
        vp.cols[3][0] = -world_center[0];
        vp.cols[3][1] = -world_center[1];
        vp.cols[3][2] = -world_center[2];
        vp.cols[3][3] = 1.0;
        let g_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w33 globals"),
            contents: &pack_static_globals(&vp, 1.0),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let g_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w33 globals bg"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: g_buf.as_entire_binding(),
            }],
        });
        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w33 vb"),
            contents: &pack_static_fullscreen_vertices(normal, vertex_offset),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("w33 ib"),
            contents: &pack_static_instance(
                inst_translation,
                baked_fireplace_lm,
                light_mode_f,
                shadow_mode_f,
            ),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("w33 pass"),
        });
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w33 rp"),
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
            rp.set_bind_group(0, &cb_bg, &[]);
            rp.set_bind_group(1, &empty_sampler_bg, &[]);
            rp.set_bind_group(2, &g_bg, &[]);
            rp.set_vertex_buffer(0, vb.slice(..));
            rp.set_vertex_buffer(1, ib.slice(..));
            rp.set_vertex_buffer(2, vl_buf.slice(..));
            rp.draw(0..3, 0..1);
        }
        queue.submit(Some(enc.finish()));
        let px = readback_rgba32f_center_pixel(&device, &queue, &target_tex);
        assert!(
            px.iter().all(|v| v.is_finite()),
            "GPU readback must be finite, got {px:?}"
        );
        px
    };

    let indoor_pos = [z[0], z[1], z[2]];
    let outdoor_pos = [20000.0, 10000.0, 5000.0];

    // 1. Outdoor meshes remain 100% bit-identical regardless of normal orientation.
    for normal in [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]] {
        let px = draw(&lm_pipe, [0.0; 3], outdoor_pos, normal, 2.0, 2.0);
        for ch in 0..3 {
            let expected = baked_fireplace_lm[ch] + cobalt_sky[ch];
            assert!(
                (px[ch] - expected).abs() < 1e-3,
                "outdoor normal={normal:?} ch={ch}: expected {expected}, got {}",
                px[ch]
            );
        }
    }

    // 2. Indoor roof-occluded upward-facing mesh (`wn.z = +1`): SkyLight attenuated to 15% floor,
    //    warm baked fireplace lightmap 100% intact.
    let px_in_up = draw(&lm_pipe, [0.0; 3], indoor_pos, [0.0, 0.0, 1.0], 2.0, 2.0);
    for ch in 0..3 {
        let expected = baked_fireplace_lm[ch] + INDOOR_ENCLOSED_SKYLIGHT_FLOOR * cobalt_sky[ch];
        assert!(
            (px_in_up[ch] - expected).abs() < 1e-3,
            "indoor upward ch={ch}: expected {expected}, got {}",
            px_in_up[ch]
        );
    }

    // 3. Indoor vertical wall (`wn.z = 0`) & downward soffit (`wn.z = -1`): preserve subtle
    //    indirect wall/bounce floor (`30%`), strictly between upward roof-occluded (`15%`) and outdoor (`100%`).
    for normal in [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0]] {
        let px_in_wall = draw(&lm_pipe, [0.0; 3], indoor_pos, normal, 2.0, 2.0);
        for ch in 0..3 {
            let expected =
                baked_fireplace_lm[ch] + INDOOR_ENCLOSED_WALL_SKYLIGHT_FLOOR * cobalt_sky[ch];
            assert!(
                (px_in_wall[ch] - expected).abs() < 1e-3,
                "indoor wall/soffit normal={normal:?} ch={ch}: expected {expected}, got {}",
                px_in_wall[ch]
            );
        }
        assert!(px_in_wall[2] > px_in_up[2]);
    }

    // 4. Indoor transition doorway band (`r_inner < dist < r_outer`): smooth interpolation.
    let r_outer = z[3].max(200.0);
    let r_inner = (r_outer - 150.0).max(0.0);
    let mid_pos = [z[0] + 0.5 * (r_inner + r_outer), z[1], z[2]];
    let px_doorway = draw(&lm_pipe, [0.0; 3], mid_pos, [0.0, 0.0, 1.0], 2.0, 2.0);
    let expected_mid_sky = 0.5 * (INDOOR_ENCLOSED_SKYLIGHT_FLOOR + 1.0);
    for ch in 0..3 {
        let expected = baked_fireplace_lm[ch] + expected_mid_sky * cobalt_sky[ch];
        assert!(
            (px_doorway[ch] - expected).abs() < 5e-3,
            "doorway transition ch={ch}: expected {expected}, got {}",
            px_doorway[ch]
        );
    }

    // 5. Indoor `ShadowMode::Occluded` (`v.l3.w = 3.0`): exact 0% SkyLight + 100% baked lightmap.
    let px_occ = draw(&lm_pipe, [0.0; 3], indoor_pos, [0.0, 0.0, 1.0], 2.0, 3.0);
    for ch in 0..3 {
        assert!(
            (px_occ[ch] - baked_fireplace_lm[ch]).abs() < 1e-3,
            "ShadowMode::Occluded ch={ch}: expected {}, got {}",
            baked_fireplace_lm[ch],
            px_occ[ch]
        );
    }

    // 6. Unlightmapped indoor movers (`BasePassNoLm`): both instanced (`v.m3.xyz = indoor_pos`)
    //    and world-baked (`v.m3.xyz = 0`, vertices at `indoor_pos`) suppress outdoor SkyLight to 0%,
    //    while outdoor instances keep 100% SkyLight.
    let px_mover_inst_in = draw(&mover_pipe, [0.0; 3], indoor_pos, [0.0, 0.0, 1.0], 0.0, 0.0);
    let px_mover_baked_in = draw(&mover_pipe, indoor_pos, [0.0; 3], [0.0, 0.0, 1.0], 0.0, 0.0);
    let px_mover_out = draw(&mover_pipe, [0.0; 3], outdoor_pos, [0.0, 0.0, 1.0], 0.0, 0.0);
    for ch in 0..3 {
        assert!(
            (px_mover_inst_in[ch] - baked_fireplace_lm[ch]).abs() < 1e-3,
            "instanced indoor mover ch={ch}: expected {}, got {}",
            baked_fireplace_lm[ch],
            px_mover_inst_in[ch]
        );
        assert!(
            (px_mover_baked_in[ch] - baked_fireplace_lm[ch]).abs() < 1e-3,
            "world-baked indoor mover ch={ch}: expected {}, got {}",
            baked_fireplace_lm[ch],
            px_mover_baked_in[ch]
        );
        let expected_out = baked_fireplace_lm[ch] + cobalt_sky[ch];
        assert!(
            (px_mover_out[ch] - expected_out).abs() < 1e-3,
            "outdoor mover ch={ch}: expected {expected_out}, got {}",
            px_mover_out[ch]
        );
    }

    assert_no_gpu_errors(&errors);
}
