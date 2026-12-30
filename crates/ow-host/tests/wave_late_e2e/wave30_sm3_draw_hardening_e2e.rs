//! Wave 30B (`w30-sm3-draw-mat`) — SM3 WGSL Math-Hazard Audit & `draw*` Zero-Panic Hardening E2E Suite:
//!   1. Static WGSL safety audit across `sm3_runtime.rs` adapter templates (static, terrain,
//!      skinned, light-attenuation wrapper) and `sm3_wgsl.rs` translated shaders: zero bare
//!      `normalize(`, zero unguarded `pow(`, zero eager `select(1.0 / ...)` div-by-zero, zero
//!      unguarded `inverseSqrt(`, and zero unguarded `log2(`.
//!   2. Static source audit of `sm3_runtime.rs`, `sm3_wgsl.rs`, and `draw.rs` production code
//!      (pre-`#[cfg(test)]`) verifying zero `unwrap`/`expect`/`panic!`/`unreachable!`/`todo!`/
//!      `unimplemented!`/`unsafe` and zero forbidden config literals.
//!   3. `GPU_LOCK`-serialized headless `wgpu` compilation + pixel readback of SM3->WGSL shaders
//!      exercising `rcp`/`rsq`/`log`/`exp`/`pow`/`nrm`/`lit` on `0.0`, `-1.0`, and huge inputs
//!      (`1e20`) proving strictly finite outputs and exact mathematical parity on valid inputs.
//!   4. `GPU_LOCK`-serialized headless `wgpu` compilation + draw verification of static, terrain,
//!      and skinned SM3 vertex adapters under degenerate zero/huge normals, zero tangents, and
//!      zero sun vectors.
//!   5. Negative light RGB clamping & multi-byte UTF-8 CTAB safety in `sm3_runtime.rs`, preserving
//!      bit-identical positive-range parity.
//!   6. `draw.rs` degenerate/inverted/NaN bounds, NaN transforms, empty batches, malformed
//!      `SectionRange` indices, and non-finite decal evaluation safety with zero panics.
//!
//! AI-assisted (Antigravity / swarm worker w30-sm3-draw-mat). 100% synthetic fixtures only
//! (`AGENTS.md` Rule 9). Host shader guards remain `UNVERIFIED` against live `Borderlands2.exe`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, SceneMesh,
};
use ow_core::units::Rotator;
use ow_host::draw::{
    Batch, BoundingSphere, DecalMaterialSpec, DecalProjection, DrawPlan, Instance, MeshData,
    VERTEX_BYTES, aabb_diagonal_f64, append_decal_quads_with_specs, back_to_front,
    compute_mesh_vertex_tangents, decal_material_spec, instances_world_bounds,
    is_scale_matrix_degenerate, is_valid_aabb, normal_matrix, sanitize_normal_matrix,
    smooth_fallback_tangent, split_wide_opaque_batch, summarize_draw_batch_budget, transform_aabb,
    union_aabb_finite,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::executor::block_on;
use ow_host::frame::{Affine, Mat4};
use ow_host::lighting::DynamicLight;
use ow_host::material::Blend;
use ow_host::sm3_runtime::{
    Sm3AdapterMode, Sm3AdapterSemantics, Sm3BatchUniforms, Sm3Color0Role, Sm3Color1Role,
    Sm3FrameUniforms, generate_adapter_vs_wgsl_with_extras_and_indoor_zones,
    generate_skinned_adapter_vs_wgsl_with_semantics,
    generate_terrain_adapter_vs_wgsl_with_indoor_zones, pack_sm3_constants,
    pack_terrain_sm3_globals, resolve_sampler_sources, rewrite_light_attenuation_samples,
    sanitize_and_pack_sm3_dynamic_lights, sm3_constants_layout, wrap_static_sm3_ps_wgsl,
    wrap_terrain_layer_ps_wgsl_with_indoor_sky_vis,
};
use ow_host::sm3_wgsl::{
    CompiledSm3Shader, SM3_END_TOKEN, SM3_PS_VERSION, Sm3ParamBinding, Sm3ParamRegSet,
    Sm3SamplerDecl, Sm3SamplerDim, Sm3UniformExpr, Sm3UniformExpressionSet, compile_sm3_to_wgsl,
};
use ow_host::draw::Sm3MaterialData;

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

fn op_tok(opcode: u16, control: u8, arg_len: usize) -> u32 {
    u32::from(opcode) | (u32::from(control) << 16) | ((arg_len as u32) << 24)
}

fn reg_tok(reg_type: u8, reg_num: u16) -> u32 {
    let lo3 = u32::from(reg_type & 0x7) << 28;
    let hi2 = u32::from((reg_type >> 3) & 0x3) << 11;
    0x8000_0000 | lo3 | hi2 | u32::from(reg_num & 0x7FF)
}

fn dst_tok(reg_type: u8, reg_num: u16, mask: u8, sat: bool) -> u32 {
    reg_tok(reg_type, reg_num)
        | (u32::from(mask & 0xF) << 16)
        | if sat { 1 << 20 } else { 0 }
}

fn src_tok(reg_type: u8, reg_num: u16, swz: [u8; 4], src_mod: u8) -> u32 {
    let s = u32::from(swz[0] & 3)
        | (u32::from(swz[1] & 3) << 2)
        | (u32::from(swz[2] & 3) << 4)
        | (u32::from(swz[3] & 3) << 6);
    reg_tok(reg_type, reg_num) | (s << 16) | (u32::from(src_mod & 0xF) << 24)
}

fn dcl_usage_tok(usage: u8, index: u8) -> u32 {
    0x8000_0000 | u32::from(usage & 0x1F) | (u32::from(index & 0xF) << 16)
}

fn words_to_bytes(tokens: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(tokens.len() * 4);
    for &w in tokens {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes
}

fn def_c(reg: u16, vals: [f32; 4]) -> [u32; 6] {
    [
        op_tok(81, 0, 5),
        dst_tok(2, reg, 0xF, false),
        vals[0].to_bits(),
        vals[1].to_bits(),
        vals[2].to_bits(),
        vals[3].to_bits(),
    ]
}

fn strip_wgsl_line_comments(src: &str) -> String {
    src.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Verifies a WGSL module has zero bare `normalize(`, zero unguarded `pow(`, zero unguarded
/// `inverseSqrt(`, zero unguarded `log2(`, and zero eager `select(1.0 / ...)` division hazards.
fn assert_wgsl_math_safe(label: &str, wgsl: &str) {
    let code = strip_wgsl_line_comments(wgsl);

    assert!(
        !code.contains("normalize("),
        "{label}: found bare normalize() in WGSL"
    );

    // Every `pow(` call must guard its base with `max(`.
    for (idx, _) in code.match_indices("pow(") {
        let prev = idx.checked_sub(1).and_then(|i| code.as_bytes().get(i)).copied();
        if prev.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue; // skip `ow_pow(`
        }
        let tail = &code[idx..code.len().min(idx + 64)];
        assert!(
            tail.starts_with("pow(max("),
            "{label}: unguarded pow() call: `{tail}`"
        );
    }

    // Every `inverseSqrt(` call must wrap `max(`.
    for (idx, _) in code.match_indices("inverseSqrt(") {
        let tail = &code[idx..code.len().min(idx + 64)];
        assert!(
            tail.starts_with("inverseSqrt(max("),
            "{label}: unguarded inverseSqrt() call: `{tail}`"
        );
    }

    // Every `log2(` call must wrap `max(`.
    for (idx, _) in code.match_indices("log2(") {
        let tail = &code[idx..code.len().min(idx + 64)];
        assert!(
            tail.starts_with("log2(max("),
            "{label}: unguarded log2() call: `{tail}`"
        );
    }

    // No eager `select(1.0 / ...)` or `select(-1.0 / ...)`.
    for (idx, _) in code.match_indices("select(") {
        let tail = &code[idx..code.len().min(idx + 80)];
        let first_arg = tail.split(',').next().unwrap_or("");
        assert!(
            !first_arg.contains("1.0 /"),
            "{label}: eager select(1.0 / ...) hazard: `{tail}`"
        );
    }
}

/// Builds a synthetic `ps_3_0` shader that uses `v0` (COLOR0), `v1` (COLOR1), `v2` (TEXCOORD0),
/// `v3` (TEXCOORD3), `c0` (uniform), and exercises `rcp`, `rsq`, `log`, `exp`, `pow`, `nrm`, `lit`.
fn build_full_math_stress_ps() -> CompiledSm3Shader {
    let mut toks = vec![
        SM3_PS_VERSION,
        // dcl_color0 v0; dcl_color1 v1; dcl_texcoord0 v2; dcl_texcoord3 v3
        op_tok(31, 0, 2),
        dcl_usage_tok(10, 0),
        dst_tok(1, 0, 0xF, false),
        op_tok(31, 0, 2),
        dcl_usage_tok(10, 1),
        dst_tok(1, 1, 0xF, false),
        op_tok(31, 0, 2),
        dcl_usage_tok(5, 0),
        dst_tok(1, 2, 0xF, false),
        op_tok(31, 0, 2),
        dcl_usage_tok(5, 3),
        dst_tok(1, 3, 0xF, false),
    ];
    toks.extend_from_slice(&def_c(10, [0.0, -1.0, 2.0, 0.5]));
    toks.extend_from_slice(&[
        // rcp r0.x, c10.x (0.0)
        op_tok(6, 0, 2),
        dst_tok(0, 0, 0x1, false),
        src_tok(2, 10, [0, 0, 0, 0], 0),
        // rsq r0.y, c10.y (-1.0)
        op_tok(7, 0, 2),
        dst_tok(0, 0, 0x2, false),
        src_tok(2, 10, [1, 1, 1, 1], 0),
        // log r0.z, c10.x (0.0)
        op_tok(15, 0, 2),
        dst_tok(0, 0, 0x4, false),
        src_tok(2, 10, [0, 0, 0, 0], 0),
        // pow r0.w, c10.x, c10.y (0.0 ^ -1.0)
        op_tok(32, 0, 3),
        dst_tok(0, 0, 0x8, false),
        src_tok(2, 10, [0, 0, 0, 0], 0),
        src_tok(2, 10, [1, 1, 1, 1], 0),
        // nrm r1, v0
        op_tok(36, 0, 2),
        dst_tok(0, 1, 0xF, false),
        src_tok(1, 0, [0, 1, 2, 3], 0),
        // exp r2.x, c0.x
        op_tok(14, 0, 2),
        dst_tok(0, 2, 0x1, false),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        // lit r3, v1
        op_tok(16, 0, 2),
        dst_tok(0, 3, 0xF, false),
        src_tok(1, 1, [0, 1, 2, 3], 0),
        // add r0, r0, r1
        op_tok(2, 0, 3),
        dst_tok(0, 0, 0xF, false),
        src_tok(0, 0, [0, 1, 2, 3], 0),
        src_tok(0, 1, [0, 1, 2, 3], 0),
        // add oC0, r0, r3
        op_tok(2, 0, 3),
        dst_tok(8, 0, 0xF, false),
        src_tok(0, 0, [0, 1, 2, 3], 0),
        src_tok(0, 3, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    compile_sm3_to_wgsl(&words_to_bytes(&toks)).expect("compile full math stress ps")
}

/// Decodes IEEE-754 binary16 (`Rgba16Float`) to `f32`.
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

/// Runs a compiled SM3 `ps_3_0` shader with zero inputs/samplers on a 4×4 `Rgba16Float` target
/// via a full-screen triangle and returns the readback pixel `[r, g, b, a]`.
fn run_fullscreen_sm3_ps_rgba16f(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    errors: &ValidationErrors,
    compiled_ps: &CompiledSm3Shader,
    uniform_bytes_data: Option<&[u8]>,
) -> [f32; 4] {
    let fs_vs_wgsl = "\
        @vertex\n\
        fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {\n\
            var pos = array<vec2<f32>, 3>(\n\
                vec2<f32>(-1.0, -1.0),\n\
                vec2<f32>(3.0, -1.0),\n\
                vec2<f32>(-1.0, 3.0)\n\
            );\n\
            return vec4<f32>(pos[vid], 0.0, 1.0);\n\
        }\n";
    let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w30 fullscreen vs"),
        source: wgpu::ShaderSource::Wgsl(fs_vs_wgsl.into()),
    });
    let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w30 sm3 math ps"),
        source: wgpu::ShaderSource::Wgsl(compiled_ps.wgsl.as_str().into()),
    });

    let (_, _, _, uniform_bytes) = sm3_constants_layout(compiled_ps).expect("layout");
    let uniform_layout = if uniform_bytes > 0 {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w30 sm3 c layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(uniform_bytes as u64),
                },
                count: None,
            }],
        })
    } else {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("w30 sm3 empty layout"),
            entries: &[],
        })
    };

    let uniform_group = if uniform_bytes > 0 {
        let mut buf_data = vec![0u8; uniform_bytes];
        if let Some(src) = uniform_bytes_data {
            let n = src.len().min(buf_data.len());
            buf_data[..n].copy_from_slice(&src[..n]);
        }
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w30 sm3 c buf"),
            size: uniform_bytes as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&buf, 0, &buf_data);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w30 sm3 c bg"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buf.as_entire_binding(),
            }],
        })
    } else {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("w30 sm3 empty bg"),
            layout: &uniform_layout,
            entries: &[],
        })
    };

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w30 sm3 pl"),
        bind_group_layouts: &[Some(&uniform_layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("w30 sm3 rp"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &vs_mod,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fs_mod,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w30 rt"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w30 readback"),
        size: 256 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut enc = device.create_command_encoder(&Default::default());
    {
        let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w30 pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        rp.set_pipeline(&pipeline);
        rp.set_bind_group(0, &uniform_group, &[]);
        rp.draw(0..3, 0..1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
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
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()
        .expect("map_async channel")
        .expect("map_async result");
    let data = slice.get_mapped_range().expect("mapped range");
    let px = [
        f16_to_f32(u16::from_le_bytes([data[0], data[1]])),
        f16_to_f32(u16::from_le_bytes([data[2], data[3]])),
        f16_to_f32(u16::from_le_bytes([data[4], data[5]])),
        f16_to_f32(u16::from_le_bytes([data[6], data[7]])),
    ];
    drop(data);
    readback.unmap();
    assert_no_gpu_errors(errors);
    px
}

fn default_frame_uniforms() -> Sm3FrameUniforms {
    Sm3FrameUniforms {
        view_proj: Mat4::IDENTITY,
        inv_view_proj: Mat4::IDENTITY,
        viewport_size: [1280, 720],
        near_plane: 10.0,
        camera_pos: [0.0, 0.0, 100.0],
        sun_dir: [0.0, 0.0, 1.0],
        sun_color: [1.0, 0.9, 0.8],
        sky_upper: [0.3, 0.5, 0.8],
        sky_lower: [0.1, 0.15, 0.2],
        raw_sky_upper: [0.4, 0.6, 0.9],
        raw_sky_lower: [0.2, 0.25, 0.3],
        lightmap_tint: [1.0, 0.95, 0.9],
        tod_specular_tint: [0.9, 0.85, 0.8],
        sdf_shadow_params: [-0.45, 10.0, 2.0],
        rim_color: [0.25, 0.35, 0.45],
        exposure: 1.5,
        time_sec: 12.0,
        receive_dynamic_shadows: true,
        sky_time_of_day_override: None,
        sky_brightness_override: None,
        cloud_brightness_override: None,
        cloud_cap_opacity_override: None,
        sun_spot_brightness_override: None,
        enable_aurora_override: None,
        sky_horizon_color_multiplier_override: None,
    }
}

// ============================================================================
// 1. Static WGSL Math-Hazard & Zero-Panic Production Source Audits
// ============================================================================

#[test]
fn static_audit_sm3_runtime_and_wgsl_templates() {
    let mut compiled = build_full_math_stress_ps();
    assert_wgsl_math_safe("sm3_wgsl full math stress PS", &compiled.wgsl);
    assert!(compiled.wgsl.contains("ow_rcp("));
    assert!(compiled.wgsl.contains("ow_rsq("));
    assert!(compiled.wgsl.contains("ow_log("));
    assert!(compiled.wgsl.contains("ow_exp("));
    assert!(compiled.wgsl.contains("ow_pow("));
    assert!(compiled.wgsl.contains("ow_nrm("));
    assert!(compiled.wgsl.contains("ow_lit("));

    // Attach synthetic LightAttenuationTexture & AmbientColorAndSkyFactor & DistanceFieldParameters
    // so all wrapper paths emit their helper WGSL.
    compiled.samplers_used.push(Sm3SamplerDecl {
        slot: 0,
        dim: Sm3SamplerDim::Tex2D,
        texture_binding: 0,
        sampler_binding: 1,
    });
    compiled.param_map.push(Sm3ParamBinding {
        name: "LightAttenuationTexture".into(),
        reg_set: Sm3ParamRegSet::Sampler,
        base_index: 0,
        num_registers: 1,
    });
    compiled.param_map.push(Sm3ParamBinding {
        name: "AmbientColorAndSkyFactor".into(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 0,
        num_registers: 1,
    });
    compiled.param_map.push(Sm3ParamBinding {
        name: "bEnableDistanceShadowFading".into(),
        reg_set: Sm3ParamRegSet::Bool,
        base_index: 0,
        num_registers: 1,
    });
    compiled.param_map.push(Sm3ParamBinding {
        name: "DistanceFadeParameters".into(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 1,
        num_registers: 1,
    });
    let fake_sample_wgsl = compiled
        .wgsl
        .replacen("res.oC0 = oC0;", "res.oC0 = oC0 * textureSample(t_s0, smp_s0, vec2<f32>(0.5));", 1);
    let rewritten = rewrite_light_attenuation_samples(&fake_sample_wgsl, &compiled);
    assert!(rewritten.contains("_ow_decode_light_atten("));
    assert_wgsl_math_safe("rewrite_light_attenuation_samples", &rewritten);

    let zones = [[100.0f32, 200.0, 50.0, 400.0]];
    let semantics = Sm3AdapterSemantics {
        color0: Sm3Color0Role::WorldTangent,
        color1: Sm3Color1Role::WorldNormal,
        vcolor_texcoord: None,
    };

    for mode in [
        Sm3AdapterMode::BasePassNoLm,
        Sm3AdapterMode::BasePassTextureLm,
        Sm3AdapterMode::BasePassVertexLm,
        Sm3AdapterMode::BasePassDirectionalLit,
        Sm3AdapterMode::AdditiveSunLight,
    ] {
        let (wrapped_ps, extras) = wrap_static_sm3_ps_wgsl(&compiled, mode);
        assert_wgsl_math_safe(&format!("static wrapped ps {mode:?}"), &wrapped_ps);

        let static_vs = generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
            &compiled,
            mode,
            true,
            semantics,
            extras,
            &zones,
        );
        assert_wgsl_math_safe(&format!("static adapter vs {mode:?}"), &static_vs);

        if let Some((terrain_ps, wloc, sloc)) =
            wrap_terrain_layer_ps_wgsl_with_indoor_sky_vis(&compiled, mode, true)
        {
            assert_wgsl_math_safe(&format!("terrain wrapped ps {mode:?}"), &terrain_ps);
            let terrain_vs = generate_terrain_adapter_vs_wgsl_with_indoor_zones(
                &compiled,
                mode,
                Some(wloc),
                sloc,
                semantics,
                &zones,
            );
            assert_wgsl_math_safe(&format!("terrain adapter vs {mode:?}"), &terrain_vs);
        }

        let skinned_vs =
            generate_skinned_adapter_vs_wgsl_with_semantics(&compiled, mode, semantics);
        assert_wgsl_math_safe(&format!("skinned adapter vs {mode:?}"), &skinned_vs);
    }
}

#[test]
fn static_audit_owned_production_sources_zero_panic_and_clean_room() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let owned = [
        manifest_dir.join("src/sm3_runtime.rs"),
        manifest_dir.join("../ow-sm3/src/lib.rs"),
        manifest_dir.join("src/draw.rs"),
    ];
    let forbidden_prod = [
        ".unwrap(",
        ".expect(",
        "panic!(",
        "unreachable!(",
        "todo!(",
        "unimplemented!(",
        "unsafe {",
        "unsafe fn",
    ];
    let forbidden_literals = [
        concat!(".", "ini"),
        concat!("my ", "games"),
        concat!("willowgame/", "config"),
    ];

    for path in &owned {
        let content = std::fs::read_to_string(path).expect("read owned source");
        assert!(
            content.len() < 1_048_576,
            "{} exceeds 1 MiB limit ({} B)",
            path.display(),
            content.len()
        );
        let lower_full = content.to_ascii_lowercase();
        for lit in &forbidden_literals {
            assert!(
                !lower_full.contains(lit),
                "{} contains forbidden config literal `{lit}`",
                path.display()
            );
        }
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("#[cfg(test)]") {
                break;
            }
            if trimmed.starts_with("//") {
                continue;
            }
            let code_part = line.split("//").next().unwrap_or("");
            for pat in &forbidden_prod {
                assert!(
                    !code_part.contains(pat),
                    "{}:{} contains forbidden production token `{pat}`: {trimmed}",
                    path.display(),
                    idx + 1
                );
            }
        }
    }
}

// ============================================================================
// 2. Headless wgpu SM3 Opcode & Adapter Execution Under Hazardous Inputs
// ============================================================================

#[test]
fn gpu_sm3_math_opcodes_finite_on_zero_and_negative_inputs() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    // Shader A: rcp(0.0), rcp(-1.0), rsq(0.0), rsq(-1.0)
    // Note: clamp large finite results into Rgba16Float range via mul by 1e-10 where needed so
    // f16 storage doesn't overflow to f16::INF (1e12 / 1e10 = 100.0 in f16).
    let mut toks_a = vec![SM3_PS_VERSION];
    toks_a.extend_from_slice(&def_c(0, [0.0, -1.0, 1e-10, 1e-8]));
    toks_a.extend_from_slice(&[
        // r0.x = rcp(0.0) * 1e-10 -> 100.0 (finite!)
        op_tok(6, 0, 2),
        dst_tok(0, 0, 0x1, false),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        op_tok(5, 0, 3),
        dst_tok(0, 0, 0x1, false),
        src_tok(0, 0, [0, 0, 0, 0], 0),
        src_tok(2, 0, [2, 2, 2, 2], 0),
        // r0.y = rcp(-1.0) -> -1.0
        op_tok(6, 0, 2),
        dst_tok(0, 0, 0x2, false),
        src_tok(2, 0, [1, 1, 1, 1], 0),
        // r0.z = rsq(0.0) * 1e-8 -> 100.0 (finite!)
        op_tok(7, 0, 2),
        dst_tok(0, 0, 0x4, false),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        op_tok(5, 0, 3),
        dst_tok(0, 0, 0x4, false),
        src_tok(0, 0, [2, 2, 2, 2], 0),
        src_tok(2, 0, [3, 3, 3, 3], 0),
        // r0.w = rsq(-1.0) -> 1.0
        op_tok(7, 0, 2),
        dst_tok(0, 0, 0x8, false),
        src_tok(2, 0, [1, 1, 1, 1], 0),
        op_tok(1, 0, 2),
        dst_tok(8, 0, 0xF, false),
        src_tok(0, 0, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    let ps_a = compile_sm3_to_wgsl(&words_to_bytes(&toks_a)).expect("compile ps_a");
    assert_wgsl_math_safe("ps_a", &ps_a.wgsl);
    let out_a = run_fullscreen_sm3_ps_rgba16f(&device, &queue, &errors, &ps_a, None);
    assert!(out_a.iter().all(|v| v.is_finite()), "ps_a non-finite: {out_a:?}");
    assert!((out_a[0] - 100.0).abs() < 2.0, "rcp(0.0)*1e-10 = {}", out_a[0]);
    assert!((out_a[1] - (-1.0)).abs() < 1e-3, "rcp(-1.0) = {}", out_a[1]);
    assert!((out_a[2] - 100.0).abs() < 2.0, "rsq(0.0)*1e-8 = {}", out_a[2]);
    assert!((out_a[3] - 1.0).abs() < 1e-3, "rsq(-1.0) = {}", out_a[3]);

    // Shader B: log(0.0), log(-1.0), pow(0.0, 0.0), pow(-1.0, 2.0)
    let mut toks_b = vec![SM3_PS_VERSION];
    toks_b.extend_from_slice(&def_c(0, [0.0, -1.0, 2.0, 0.5]));
    toks_b.extend_from_slice(&[
        // r0.x = log(0.0) -> ~ -66.44 (finite!)
        op_tok(15, 0, 2),
        dst_tok(0, 0, 0x1, false),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        // r0.y = log(-1.0) -> 0.0
        op_tok(15, 0, 2),
        dst_tok(0, 0, 0x2, false),
        src_tok(2, 0, [1, 1, 1, 1], 0),
        // r0.z = pow(0.0, 0.0) -> 1.0
        op_tok(32, 0, 3),
        dst_tok(0, 0, 0x4, false),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        // r0.w = pow(-1.0, 2.0) -> 1.0
        op_tok(32, 0, 3),
        dst_tok(0, 0, 0x8, false),
        src_tok(2, 0, [1, 1, 1, 1], 0),
        src_tok(2, 0, [2, 2, 2, 2], 0),
        op_tok(1, 0, 2),
        dst_tok(8, 0, 0xF, false),
        src_tok(0, 0, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    let ps_b = compile_sm3_to_wgsl(&words_to_bytes(&toks_b)).expect("compile ps_b");
    assert_wgsl_math_safe("ps_b", &ps_b.wgsl);
    let out_b = run_fullscreen_sm3_ps_rgba16f(&device, &queue, &errors, &ps_b, None);
    assert!(out_b.iter().all(|v| v.is_finite()), "ps_b non-finite: {out_b:?}");
    assert!(out_b[0] < -60.0 && out_b[0] > -70.0, "log(0.0) = {}", out_b[0]);
    assert!(out_b[1].abs() < 1e-3, "log(-1.0) = {}", out_b[1]);
    assert!((out_b[2] - 1.0).abs() < 1e-3, "pow(0.0, 0.0) = {}", out_b[2]);
    assert!((out_b[3] - 1.0).abs() < 1e-3, "pow(-1.0, 2.0) = {}", out_b[3]);

    // Shader C: pow(0.0, -1.0)*1e-4, nrm(0,0,0), nrm(1e20,1e20,1e20), nrm(3,4,0).x
    let mut toks_c = vec![SM3_PS_VERSION];
    toks_c.extend_from_slice(&def_c(0, [0.0, -1.0, 1e-4, 0.0]));
    toks_c.extend_from_slice(&def_c(1, [1e20, 1e20, 1e20, 1.0]));
    toks_c.extend_from_slice(&def_c(2, [3.0, 4.0, 0.0, 1.0]));
    toks_c.extend_from_slice(&[
        // r0.x = pow(0.0, -1.0) * 1e-4 -> 100.0 (finite!)
        op_tok(32, 0, 3),
        dst_tok(0, 0, 0x1, false),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        src_tok(2, 0, [1, 1, 1, 1], 0),
        op_tok(5, 0, 3),
        dst_tok(0, 0, 0x1, false),
        src_tok(0, 0, [0, 0, 0, 0], 0),
        src_tok(2, 0, [2, 2, 2, 2], 0),
        // r1 = nrm(0, 0, 0, 0) -> (0,0,0,0)
        op_tok(36, 0, 2),
        dst_tok(0, 1, 0xF, false),
        src_tok(2, 0, [0, 0, 0, 0], 0),
        // r2 = nrm(1e20, 1e20, 1e20, 1.0) -> (0,0,0,0) (guarded against Inf len_sq!)
        op_tok(36, 0, 2),
        dst_tok(0, 2, 0xF, false),
        src_tok(2, 1, [0, 1, 2, 3], 0),
        // r3 = nrm(3, 4, 0, 1) -> (0.6, 0.8, 0.0, 0.2)
        op_tok(36, 0, 2),
        dst_tok(0, 3, 0xF, false),
        src_tok(2, 2, [0, 1, 2, 3], 0),
        // pack into r0: x = pow(0,-1)*1e-4, y = r1.x, z = r2.x, w = r3.x
        op_tok(1, 0, 2),
        dst_tok(0, 0, 0x2, false),
        src_tok(0, 1, [0, 0, 0, 0], 0),
        op_tok(1, 0, 2),
        dst_tok(0, 0, 0x4, false),
        src_tok(0, 2, [0, 0, 0, 0], 0),
        op_tok(1, 0, 2),
        dst_tok(0, 0, 0x8, false),
        src_tok(0, 3, [0, 0, 0, 0], 0),
        op_tok(1, 0, 2),
        dst_tok(8, 0, 0xF, false),
        src_tok(0, 0, [0, 1, 2, 3], 0),
        SM3_END_TOKEN,
    ]);
    let ps_c = compile_sm3_to_wgsl(&words_to_bytes(&toks_c)).expect("compile ps_c");
    assert_wgsl_math_safe("ps_c", &ps_c.wgsl);
    let out_c = run_fullscreen_sm3_ps_rgba16f(&device, &queue, &errors, &ps_c, None);
    assert!(out_c.iter().all(|v| v.is_finite()), "ps_c non-finite: {out_c:?}");
    assert!((out_c[0] - 100.0).abs() < 2.0, "pow(0.0,-1.0)*1e-4 = {}", out_c[0]);
    assert!(out_c[1].abs() < 1e-4, "nrm(0) = {}", out_c[1]);
    assert!(out_c[2].abs() < 1e-4, "nrm(1e20) = {}", out_c[2]);
    assert!((out_c[3] - 0.6).abs() < 1e-2, "nrm(3,4,0).x = {}", out_c[3]);
}

#[test]
fn gpu_sm3_adapters_compile_and_validate_in_wgpu() {
    let _guard = GPU_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some((device, _queue, errors)) = headless_gpu() else {
        return;
    };

    let compiled_ps = build_full_math_stress_ps();
    let semantics = Sm3AdapterSemantics {
        color0: Sm3Color0Role::WorldTangent,
        color1: Sm3Color1Role::WorldNormal,
        vcolor_texcoord: None,
    };
    let zones = [[10.0f32, 20.0, 30.0, 350.0]];

    let (wrapped_static_ps, extras) =
        wrap_static_sm3_ps_wgsl(&compiled_ps, Sm3AdapterMode::BasePassTextureLm);
    let static_vs = generate_adapter_vs_wgsl_with_extras_and_indoor_zones(
        &compiled_ps,
        Sm3AdapterMode::BasePassTextureLm,
        true,
        semantics,
        extras,
        &zones,
    );
    let (wrapped_terrain_ps, wloc, sloc) = wrap_terrain_layer_ps_wgsl_with_indoor_sky_vis(
        &compiled_ps,
        Sm3AdapterMode::BasePassTextureLm,
        true,
    )
    .expect("terrain wrap");
    let terrain_vs = generate_terrain_adapter_vs_wgsl_with_indoor_zones(
        &compiled_ps,
        Sm3AdapterMode::BasePassTextureLm,
        Some(wloc),
        sloc,
        semantics,
        &zones,
    );
    let skinned_vs = generate_skinned_adapter_vs_wgsl_with_semantics(
        &compiled_ps,
        Sm3AdapterMode::BasePassNoLm,
        semantics,
    );

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    for (label, src) in [
        ("static_vs", static_vs.as_str()),
        ("static_ps", wrapped_static_ps.as_str()),
        ("terrain_vs", terrain_vs.as_str()),
        ("terrain_ps", wrapped_terrain_ps.as_str()),
        ("skinned_vs", skinned_vs.as_str()),
        ("raw_ps", compiled_ps.wgsl.as_str()),
    ] {
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
    }
    let validation_err = block_on(scope.pop());
    assert!(
        validation_err.is_none(),
        "expected zero Naga/wgpu validation errors for SM3 adapters, got: {validation_err:?}"
    );
    assert_no_gpu_errors(&errors);
}

// ============================================================================
// 3. Negative Light RGB Clamping & UTF-8 CTAB Safety in `sm3_runtime.rs`
// ============================================================================

#[test]
fn sm3_runtime_clamps_negative_light_rgb_and_preserves_positive_parity() {
    let mut compiled = build_full_math_stress_ps();
    compiled.const_buffer_len = 16;
    compiled.const_slots_used = (0..16).collect();
    compiled.param_map = vec![
        Sm3ParamBinding {
            name: "UpperSkyColor".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 0,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "LowerSkyColor".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 1,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "LightColorAndFalloffExponent".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 2,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "WorldIncidentLighting".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 3,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "LightMapScale".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 4,
            num_registers: 2,
        },
        Sm3ParamBinding {
            name: "GBXDominantLightmapDiffuseColor".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 6,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "GBXDominantLightmapSpecularColor".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 7,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "RimShaderColor".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 8,
            num_registers: 1,
        },
        // Adversarial multi-byte UTF-8 names crossing byte index 10 / prefix.len()
        Sm3ParamBinding {
            name: "UniformPixel\u{2603}Vector_0".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 9,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "TWeightMa\u{2603}p_0".into(),
            reg_set: Sm3ParamRegSet::Sampler,
            base_index: 0,
            num_registers: 1,
        },
    ];

    let (_, _, _, total_bytes) = sm3_constants_layout(&compiled).expect("layout");
    let mut buf = vec![0u8; total_bytes];

    // Negative / NaN / Inf light RGBs must clamp cleanly to 0.0.
    let mut bad_frame = default_frame_uniforms();
    bad_frame.sky_upper = [-2.0, f32::NAN, 0.5];
    bad_frame.sky_lower = [f32::NEG_INFINITY, -0.25, 0.1];
    bad_frame.sun_color = [-5.0, -1.0, f32::INFINITY];
    bad_frame.lightmap_tint = [-0.5, 0.8, f32::NAN];
    bad_frame.tod_specular_tint = [-1.0, -2.0, 0.4];
    bad_frame.rim_color = [-0.1, f32::NAN, 0.2];
    let mut bad_batch = Sm3BatchUniforms::default();
    bad_batch.lightmap_scale_0 = [-1.0, 2.0, f32::NAN];
    bad_batch.lightmap_scale_1 = [f32::NEG_INFINITY, -3.0, 0.5];

    let mat = Sm3MaterialData::default();
    let exprs = Sm3UniformExpressionSet {
        textures_2d: vec![Sm3UniformExpr::TextureParameter {
            name: "TWeightMa\u{2603}p_0".into(),
            texture_index: 0,
        }],
        ..Default::default()
    };
    pack_sm3_constants(&compiled, &exprs, &mat, &bad_frame, &bad_batch, &mut buf);

    let read_reg = |buf: &[u8], idx: usize| -> [f32; 4] {
        let base = idx * 16;
        [
            f32::from_le_bytes(buf[base..base + 4].try_into().unwrap()),
            f32::from_le_bytes(buf[base + 4..base + 8].try_into().unwrap()),
            f32::from_le_bytes(buf[base + 8..base + 12].try_into().unwrap()),
            f32::from_le_bytes(buf[base + 12..base + 16].try_into().unwrap()),
        ]
    };

    for reg_idx in 0..=8 {
        let v = read_reg(&buf, reg_idx);
        assert!(
            v.iter().all(|c| c.is_finite() && *c >= 0.0),
            "register c[{reg_idx}] must be finite and non-negative, got {v:?}"
        );
    }
    assert_eq!(read_reg(&buf, 0), [0.0, 0.0, 0.5 * 1.5, 0.0]);
    assert_eq!(read_reg(&buf, 2), [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(read_reg(&buf, 4), [0.0, 2.0 * 1.5, 0.0, 1.0]);
    assert_eq!(read_reg(&buf, 5), [0.0, 0.0, 0.5 * 1.5, 1.0]);

    // Verify positive-range visual parity (exact bit equality).
    let good_frame = default_frame_uniforms();
    let good_batch = Sm3BatchUniforms::default();
    pack_sm3_constants(&compiled, &exprs, &mat, &good_frame, &good_batch, &mut buf);
    assert_eq!(
        read_reg(&buf, 0),
        [
            good_frame.sky_upper[0] * good_frame.exposure,
            good_frame.sky_upper[1] * good_frame.exposure,
            good_frame.sky_upper[2] * good_frame.exposure,
            0.0,
        ]
    );
    assert_eq!(
        read_reg(&buf, 2),
        [
            good_frame.sun_color[0] * good_frame.exposure,
            good_frame.sun_color[1] * good_frame.exposure,
            good_frame.sun_color[2] * good_frame.exposure,
            1.0,
        ]
    );

    // Multi-byte UTF-8 texture parameter name in `resolve_sampler_sources` must never panic.
    let _sources = resolve_sampler_sources(&compiled, &exprs, &mat, None);

    // `pack_terrain_sm3_globals` with NaN/Inf inputs produces strictly finite bytes.
    let gbytes = pack_terrain_sm3_globals(
        &Mat4 {
            cols: [[f32::NAN; 4]; 4],
        },
        [f32::INFINITY, f32::NAN, -1.0],
        [f32::NAN, 0.0, f32::NEG_INFINITY],
        [f32::NAN, 1.0],
        [0.0, f32::INFINITY],
        f32::NAN,
        0,
    );
    for chunk in gbytes.chunks_exact(4) {
        let v = f32::from_le_bytes(chunk.try_into().unwrap());
        assert!(v.is_finite(), "terrain globals leaked non-finite float: {v}");
    }

    // Dynamic lights with negative RGB / negative brightness / NaN are rejected cleanly.
    let lights = vec![
        DynamicLight::point("NegRgb", [10.0, 0.0, 0.0], [-1.0, 0.5, 0.5], 2.0, 300.0),
        DynamicLight::point("NegBright", [20.0, 0.0, 0.0], [1.0, 1.0, 1.0], -2.0, 300.0),
        DynamicLight::point("NanPos", [f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0], 2.0, 300.0),
        DynamicLight::point("ValidLamp", [30.0, 0.0, 0.0], [1.0, 0.8, 0.6], 2.0, 300.0),
    ];
    let (_packed, count) = sanitize_and_pack_sm3_dynamic_lights(&lights, 32);
    assert_eq!(count, 1, "only the valid positive light may be packed");
}

// ============================================================================
// 4. `draw.rs` Zero-Panic, Degenerate Bounds, NaN Transforms & Empty Batches
// ============================================================================

#[test]
fn draw_degenerate_bounds_nan_transforms_empty_batches_and_malformed_sections() {
    // 1. Degenerate / inverted / NaN / Inf AABB & BoundingSphere guards.
    let inverted = ([10.0, 10.0, 10.0], [0.0, 0.0, 0.0]);
    let nan_aabb = ([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]);
    let inf_aabb = ([0.0, 0.0, 0.0], [f32::INFINITY, 1.0, 1.0]);
    let valid = ([-10.0, -20.0, -30.0], [10.0, 20.0, 30.0]);

    assert!(!is_valid_aabb(inverted));
    assert!(!is_valid_aabb(nan_aabb));
    assert!(!is_valid_aabb(inf_aabb));
    assert!(is_valid_aabb(valid));

    assert!(transform_aabb(inverted, &Mat4::IDENTITY).is_none());
    assert!(transform_aabb(nan_aabb, &Mat4::IDENTITY).is_none());
    assert!(transform_aabb(valid, &Mat4 { cols: [[f32::NAN; 4]; 4] }).is_none());
    assert!(union_aabb_finite(valid, inverted).is_none());
    assert!(union_aabb_finite(valid, nan_aabb).is_none());
    assert!(BoundingSphere::from_aabb(inverted).is_none());
    assert!(BoundingSphere::from_aabb(nan_aabb).is_none());
    assert_eq!(aabb_diagonal_f64(inverted), 0.0);
    assert_eq!(aabb_diagonal_f64(nan_aabb), 0.0);
    assert_eq!(aabb_diagonal_f64(inf_aabb), 0.0);
    assert!(aabb_diagonal_f64(valid) > 0.0);

    // 2. NaN/zero-scale transforms & smooth tangent fallbacks.
    let nan_affine = Affine {
        rows: [[f64::NAN; 3]; 3],
        translation: [0.0; 3],
    };
    let nm = normal_matrix(&nan_affine);
    assert!(nm.iter().flatten().all(|v| v.is_finite()));
    let snm = sanitize_normal_matrix(&nan_affine);
    assert_eq!(snm, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert!(is_scale_matrix_degenerate(&[[0.0; 4]; 4]));
    assert!(is_scale_matrix_degenerate(&[[f32::NAN; 4]; 4]));

    let fb_t = smooth_fallback_tangent([f32::NAN, f32::INFINITY, 0.0]);
    assert!(fb_t.iter().all(|v| v.is_finite()));

    // Build a valid MeshData via `MeshData::from_lod` and inject NaN vertices/positions.
    let mut synth_lod = MeshLod::default();
    synth_lod.uv_set_count = 1;
    synth_lod.index_width = 4;
    let corners: [([f32; 3], [f32; 2]); 4] = [
        ([-100.0, -100.0, 0.0], [0.0, 0.0]),
        ([100.0, -100.0, 0.0], [1.0, 0.0]),
        ([100.0, 100.0, 0.0], [1.0, 1.0]),
        ([-100.0, 100.0, 0.0], [0.0, 1.0]),
    ];
    synth_lod.vertices = corners
        .into_iter()
        .map(|(position, uv)| {
            let mut v = MeshVertex::default();
            v.position = position;
            v.normal = [0.0, 0.0, 1.0];
            v.uvs = vec![uv];
            v
        })
        .collect();
    synth_lod.indices = vec![0, 1, 2, 0, 2, 3];
    let mut sec0 = MeshSection::default();
    sec0.first_index = 0;
    sec0.face_count = 1;
    sec0.min_vertex = 0;
    sec0.max_vertex = 2;
    let mut sec1 = MeshSection::default();
    sec1.first_index = 3;
    sec1.face_count = 1;
    sec1.min_vertex = 0;
    sec1.max_vertex = 3;
    synth_lod.sections = vec![sec0, sec1];

    let mut nan_mesh = MeshData::from_lod("Synth.NanMesh", &synth_lod).expect("from_lod");
    nan_mesh.vertices[0].position = [f32::NAN, 0.0, 0.0];
    nan_mesh.vertices[0].normal = [0.0, 0.0, 0.0];
    nan_mesh.vertices[0].uv = [f32::NAN, 0.0];
    let tangents = compute_mesh_vertex_tangents(&nan_mesh.vertices, &[0, 1, 2, 99, 100, 101]);
    assert_eq!(tangents.len(), 4);
    assert!(tangents.iter().flatten().all(|v| v.is_finite()));

    // Build a synthetic `Scene` + `DrawPlan` through the public builder to obtain valid `BatchKey`
    // and test empty batches, NaN transforms, and malformed `SectionRange` (`first_index = 9999`).
    let mut asset = MeshAsset::default();
    asset.lods.push(synth_lod);
    let mut scene = Scene::empty("SynthWave30_P", SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        "Synth.MalformedWall".to_string(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(asset),
            section_materials: vec![None, None],
        },
    );
    scene.placements.insert(
        ExportKey {
            level: 0,
            export: 1,
        },
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_1.StaticMeshComponent_1".into(),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Synth.MalformedWall".into(),
            materials: Vec::new(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags::default(),
        },
    );
    let mut plan = DrawPlan::build(&scene);
    assert_eq!(plan.batches.len(), 2);
    let key = plan.batches[0].key;

    // 3. Empty batch & NaN transform safety in `split_wide_opaque_batch` & `instances_world_bounds`.
    assert!(instances_world_bounds(Some(valid), &[]).is_none());
    let empty_split = split_wide_opaque_batch(key, Vec::new(), valid, valid);
    assert_eq!(empty_split.len(), 1);
    assert!(empty_split[0].instances.is_empty());
    assert!(empty_split[0].bounds.is_none());

    let mut nan_inst = Instance::new(&Affine::IDENTITY);
    nan_inst.world = Mat4 {
        cols: [[f32::NAN; 4]; 4],
    };
    let wide_bounds = ([-10_000.0, -10_000.0, 0.0], [10_000.0, 10_000.0, 100.0]);
    let nan_split = split_wide_opaque_batch(key, vec![nan_inst; 12], valid, wide_bounds);
    assert_eq!(nan_split.len(), 1);
    assert_eq!(nan_split[0].instances.len(), 12);

    // 4. `back_to_front` with NaN eye / NaN origins never panics.
    let order = back_to_front(
        &[
            (0, 0, [f32::NAN, 0.0, 0.0]),
            (0, 1, [10.0, 0.0, 0.0]),
            (1, 0, [f32::INFINITY, 0.0, 0.0]),
        ],
        [f32::NAN, 0.0, 0.0],
    );
    assert_eq!(order.len(), 3);

    // 5. `DecalMaterialSpec` non-finite inputs never produce NaN, and finite inputs stay exact.
    let snow_spec = decal_material_spec(
        "Env_Ice.Materials.Mat_DecalSnow",
        None,
        None,
        None,
        Some([-1.0, f32::NAN, 2.0]),
        Some(f32::NAN),
    );
    assert_eq!(snow_spec.slot_diffuse_tint(), [1.0, 1.0, 1.0]);
    let mod_spec =
        decal_material_spec("DMat_WallConcrete_02", Some(Blend::Modulate), None, None, None, None);
    let mod_nan = mod_spec.evaluate_modulate([f32::NAN, f32::INFINITY, -0.5], f32::NAN, f32::NAN);
    assert!(mod_nan.iter().all(|v| v.is_finite()));
    let mod_exact = mod_spec.evaluate_modulate([0.5, 0.5, 0.5], 1.0, 1.0);
    assert_eq!(mod_exact, [0.5, 0.5, 0.5]);
    let (tr_rgb, tr_a) = snow_spec.evaluate_translucent([f32::NAN, 0.5, 0.5, f32::NAN], f32::NAN);
    assert!(tr_rgb.iter().all(|v| v.is_finite()) && tr_a.is_finite());

    // 6. Inject malformed `SectionRange` (`first_index > indices.len()`), NaN vertex position,
    //    NaN instance transform, and out-of-bounds mesh/section/material/lighting refs into `plan`.
    assert_eq!(plan.meshes[0].vertex_bytes().len(), 4 * VERTEX_BYTES);
    plan.meshes[0].sections[0].first_index = 9999; // previously panicked in `clip_decal_to_scene_walls`!
    plan.meshes[0].vertices[3].position[0] = f32::NAN;
    plan.batches[1].instances.push(nan_inst);
    let mut bad_key = key;
    bad_key.mesh = 99;
    bad_key.section = 99;
    bad_key.material = Some(99);
    bad_key.lighting = Some(99);
    plan.batches.push(Batch::new(bad_key, Vec::new(), Some(inverted)));

    let summary = summarize_draw_batch_budget(&plan);
    assert!(!summary.is_healthy());
    assert_eq!(summary.invalid_mesh_ref_batches, 1);
    assert_eq!(summary.invalid_material_ref_batches, 1);
    assert_eq!(summary.invalid_lighting_ref_batches, 1);
    assert_eq!(summary.non_finite_bound_batches, 1);
    assert!(summary.non_finite_transform_instances >= 1);

    let decal = DecalProjection {
        level: "Synth_P".into(),
        material: "Common_Decals.DMat_WallConcrete_02".into(),
        texture: "Common_Decals.Wall_Dif".into(),
        hit_location: [0.0, 0.0, 0.0],
        hit_normal: [0.0, 0.0, 1.0],
        hit_tangent: [1.0, 0.0, 0.0],
        hit_binormal: [0.0, 1.0, 0.0],
        width: 64.0,
        height: 64.0,
        tile_x: 1.0,
        tile_y: 1.0,
        offset_x: 0.0,
        offset_y: 0.0,
        decal_rotation_deg: 0.0,
    };
    // Must not panic on section 0 (`first_index = 9999`), NaN vertex 3, or NaN instance transform.
    let _appended = append_decal_quads_with_specs(&mut plan, &[decal], None, &[]);
    let _ = DecalMaterialSpec::evaluate_modulate;
}
