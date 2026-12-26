//! Wave 14 #1 synthetic unit + headless-GPU regression suite covering the root-cause fixes
//! from the `Glacial_P` ORACLE-LIVE-3 SSIM bisect and recovery:
//! 1. Exact UE3 `FTerrainComponent` lightmap/shadowmap UV border padding
//!    (`compute_terrain_lightmap_uv_scale_bias`, `border = max(StaticLightingResolution, 4)`),
//!    including non-zero `(x0, y0)`, `coord_bias`, and non-finite / zero-size guards.
//! 2. `TMR:` `FTerrainVertexFactory` `TWeightMap*` positional `Texture { texture_index }` index
//!    alignment in `resolve_sampler_sources` (shifting indices past preceding `TWeightMap*` slots
//!    while leaving non-`TMR` expression sets completely unchanged).
//! 3. Per-layer `layer_has_lightmap` packing in `pack_layer_params_with_normals_and_layer_lightmaps`
//!    (`uv_rot[0..4].w`) and headless `wgpu` validation of `terrain_wgsl_source()` (`fs_main` +
//!    `fs_dynamic_lights` weighted `lm_coverage` / `static_weight`).
//! 4. `EDGE_APPLY_SHADER` real-BL2 `<= 1080p` 2px silhouette width & `edge_lo = 0.10` with
//!    `> 1080p` proportional scaling (`1440p -> 3px`, `4K -> 4px`) and HeightFog ink dissolve
//!    preserved (`UNVERIFIED` against live `Borderlands2.exe`).
//! 5. `SceneRenderer` Pass-0 directional terrain shadow skip when `shadow_caster_mesh_count() == 0`
//!    (`cast_dynamic_shadow = false`) vs active Pass-0 draw when `cast_dynamic_shadow = true`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). 100% synthetic fixtures (`AGENTS.md` Rule 9).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::draw::{DrawPlan, Sm3MaterialData};
use ow_host::executor::block_on;
use ow_host::material::compute_terrain_lightmap_uv_scale_bias;
use ow_host::render::{
    DEPTH_FORMAT, EDGE_APPLY_SHADER, EDGE_APPLY_UNIFORM_BYTES, FogParams, Lighting, SceneRenderer,
    edge_apply_uniform_bytes_ex,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_host::sm3_runtime::{Sm3SamplerSource, resolve_sampler_sources};
use ow_host::sm3_wgsl::{
    CompiledSm3Shader, Sm3ParamBinding, Sm3ParamRegSet, Sm3SamplerDecl, Sm3SamplerDim, Sm3Stage,
    Sm3UniformExpr, Sm3UniformExpressionSet,
};
use ow_host::terrain_draw::{
    TERRAIN_LAYER_PARAMS_BYTES, TerrainRenderer,
    pack_layer_params_with_normals_and_layer_lightmaps,
    pack_layer_params_with_normals_and_lightmap, terrain_wgsl_source,
};
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;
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
        "expected zero wgpu validation errors, got: {list:?}"
    );
}

#[test]
fn terrain_lightmap_uv_border_padding_matches_ue3_across_resolutions_and_guards_invalid() {
    // 1. High-resolution terrain (`res = 16`, `border = 16`, `sx = 50`, `sy = 50`, `total = 833`).
    let total_16 = 50.0 * 16.0 + 2.0 * 16.0 + 1.0;
    let cs = [833.0 / 2048.0, 833.0 / 2048.0];
    let cb = [0.25, 0.125];
    let uv = compute_terrain_lightmap_uv_scale_bias(cs, cb, 0, 0, 50, 50, 16);
    let eval_u = |u: f32| u * uv[0] + uv[2];
    let eval_v = |v: f32| v * uv[1] + uv[3];
    let expected_u0 = cb[0] + cs[0] * (16.5 / total_16);
    let expected_u1 = cb[0] + cs[0] * ((50.0 * 16.0 + 16.5) / total_16);
    assert!((eval_u(0.0) - expected_u0).abs() < 1e-6);
    assert!((eval_u(50.0) - expected_u1).abs() < 1e-6);
    assert!((eval_v(0.0) - (cb[1] + cs[1] * (16.5 / total_16))).abs() < 1e-6);
    // Verify border shift is strictly > 0 relative to raw `coord_bias` (regression check).
    assert!(eval_u(0.0) > cb[0] + 1e-3);

    // 2. Medium-resolution terrain (`res = 8`, `border = 8`, non-zero section base `x0 = 16, y0 = 32`).
    let total_8x = 32.0 * 8.0 + 2.0 * 8.0 + 1.0;
    let total_8y = 24.0 * 8.0 + 2.0 * 8.0 + 1.0;
    let uv8 = compute_terrain_lightmap_uv_scale_bias([0.5, 0.25], [0.1, 0.2], 16, 32, 32, 24, 8);
    let u_start = 16.0 * uv8[0] + uv8[2];
    let u_end = 48.0 * uv8[0] + uv8[2];
    let v_start = 32.0 * uv8[1] + uv8[3];
    let v_end = 56.0 * uv8[1] + uv8[3];
    assert!((u_start - (0.1 + 0.5 * (8.5 / total_8x))).abs() < 1e-6);
    assert!((u_end - (0.1 + 0.5 * ((32.0 * 8.0 + 8.5) / total_8x))).abs() < 1e-6);
    assert!((v_start - (0.2 + 0.25 * (8.5 / total_8y))).abs() < 1e-6);
    assert!((v_end - (0.2 + 0.25 * ((24.0 * 8.0 + 8.5) / total_8y))).abs() < 1e-6);

    // 3. Low-resolution terrain (`res = 1`, `border = max(1, 4) = 4`, `total = sx + 9`).
    let total_1 = 64.0 * 1.0 + 2.0 * 4.0 + 1.0;
    let uv1 = compute_terrain_lightmap_uv_scale_bias([0.75, 0.75], [0.0, 0.0], 0, 0, 64, 64, 1);
    assert!((uv1[2] - 0.75 * (4.5 / total_1)).abs() < 1e-6);
    assert!(((64.0 * uv1[0] + uv1[2]) - 0.75 * ((64.0 + 4.5) / total_1)).abs() < 1e-6);

    // 4. Non-positive `res` clamps to 1 (border 4); invalid dimensions/scales return identity safely.
    let uv_res0 = compute_terrain_lightmap_uv_scale_bias([0.75, 0.75], [0.0, 0.0], 0, 0, 64, 64, 0);
    assert_eq!(uv_res0, uv1);
    for bad in [
        compute_terrain_lightmap_uv_scale_bias([0.5, 0.5], [0.0, 0.0], 0, 0, 0, 16, 4),
        compute_terrain_lightmap_uv_scale_bias([0.5, 0.5], [0.0, 0.0], 0, 0, 16, -4, 4),
        compute_terrain_lightmap_uv_scale_bias([f32::NAN, 0.5], [0.0, 0.0], 0, 0, 16, 16, 4),
        compute_terrain_lightmap_uv_scale_bias([-0.5, 0.5], [0.0, 0.0], 0, 0, 16, 16, 4),
        compute_terrain_lightmap_uv_scale_bias([0.5, 0.5], [f32::INFINITY, 0.0], 0, 0, 16, 16, 4),
    ] {
        assert_eq!(bad, [1.0, 1.0, 0.0, 0.0]);
    }
}

#[test]
fn tmr_weightmap_index_shift_resolves_exact_cooked_textures_without_affecting_non_tmr() {
    let make_compiled = |num_samplers: u16| CompiledSm3Shader {
        stage: Sm3Stage::Fragment,
        wgsl: String::new(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        const_slots_used: Vec::new(),
        inline_defs: Vec::new(),
        samplers_used: (0..num_samplers)
            .map(|slot| Sm3SamplerDecl {
                slot,
                dim: Sm3SamplerDim::Tex2D,
                texture_binding: u32::from(slot) * 2,
                sampler_binding: u32::from(slot) * 2 + 1,
            })
            .collect(),
        bool_regs_used: Vec::new(),
        int_regs_used: Vec::new(),
        param_map: (0..num_samplers)
            .map(|slot| Sm3ParamBinding {
                name: format!("PixelUE_Texture2D_{slot}"),
                reg_set: Sm3ParamRegSet::Sampler,
                base_index: slot,
                num_registers: 1,
            })
            .collect(),
        const_buffer_len: 0,
        uses_relative_const: false,
        instruction_count: 0,
    };

    let mat = Sm3MaterialData {
        cooked_textures: vec![
            Some("SynthPkg:Synth.Tex_LayerA_Dif".into()),
            Some("SynthPkg:Synth.Tex_LayerA_Nrm".into()),
            Some("SynthPkg:Synth.Tex_LayerB_Dif".into()),
            Some("SynthPkg:Synth.Tex_LayerB_Msk".into()),
        ],
        ..Default::default()
    };

    // 1. TMR expression set with `TWeightMap1` inserted at texture_index = 2:
    //    indices 0, 1 map directly; index 2 resolves to `TerrainWeightMap`; indices 3, 4 shift by -1
    //    to `cooked_textures[2]` and `cooked_textures[3]`.
    let tmr_exprs = Sm3UniformExpressionSet {
        textures_2d: vec![
            Sm3UniformExpr::Texture { texture_index: 0 },
            Sm3UniformExpr::Texture { texture_index: 1 },
            Sm3UniformExpr::TextureParameter {
                name: "TWeightMap1".into(),
                texture_index: 2,
            },
            Sm3UniformExpr::Texture { texture_index: 3 },
            Sm3UniformExpr::Texture { texture_index: 4 },
        ],
        ..Default::default()
    };
    let tmr_resolved = resolve_sampler_sources(&make_compiled(5), &tmr_exprs, &mat, None);
    assert_eq!(tmr_resolved.len(), 5);
    assert!(matches!(
        &tmr_resolved[0].2,
        Sm3SamplerSource::MaterialTex2D { path, .. } if path == "SynthPkg:Synth.Tex_LayerA_Dif"
    ));
    assert!(matches!(
        &tmr_resolved[1].2,
        Sm3SamplerSource::MaterialTex2D { path, .. } if path == "SynthPkg:Synth.Tex_LayerA_Nrm"
    ));
    assert_eq!(tmr_resolved[2].2, Sm3SamplerSource::TerrainWeightMap);
    assert!(matches!(
        &tmr_resolved[3].2,
        Sm3SamplerSource::MaterialTex2D { path, .. } if path == "SynthPkg:Synth.Tex_LayerB_Dif"
    ));
    assert!(matches!(
        &tmr_resolved[4].2,
        Sm3SamplerSource::MaterialTex2D { path, .. } if path == "SynthPkg:Synth.Tex_LayerB_Msk"
    ));

    // 2. Non-TMR expression set without `TWeightMap*` leaves positional indices completely unchanged.
    let plain_exprs = Sm3UniformExpressionSet {
        textures_2d: vec![
            Sm3UniformExpr::Texture { texture_index: 0 },
            Sm3UniformExpr::Texture { texture_index: 1 },
            Sm3UniformExpr::Texture { texture_index: 2 },
            Sm3UniformExpr::Texture { texture_index: 3 },
        ],
        ..Default::default()
    };
    let plain_resolved = resolve_sampler_sources(&make_compiled(4), &plain_exprs, &mat, None);
    assert_eq!(plain_resolved.len(), 4);
    for (i, expected) in [
        "SynthPkg:Synth.Tex_LayerA_Dif",
        "SynthPkg:Synth.Tex_LayerA_Nrm",
        "SynthPkg:Synth.Tex_LayerB_Dif",
        "SynthPkg:Synth.Tex_LayerB_Msk",
    ]
    .iter()
    .enumerate()
    {
        assert!(matches!(
            &plain_resolved[i].2,
            Sm3SamplerSource::MaterialTex2D { path, .. } if path == expected
        ));
    }
}

#[test]
fn terrain_per_layer_lightmap_packing_and_shader_validation() {
    let layers: Vec<TerrainLayerInfo> = (0..4)
        .map(|i| {
            TerrainLayerInfo::new(
                i,
                format!("SynthLayer_{i}"),
                TerrainUvMapping {
                    scale: [0.25, 0.25],
                    pan: [0.0, 0.0],
                    rotation_deg: 0.0,
                },
            )
        })
        .collect();

    let mixed = pack_layer_params_with_normals_and_layer_lightmaps(
        &layers,
        [0.5, 0.75, 1.0, 0.0],
        [true, false, true, false],
    )
    .expect("valid mixed layer lightmap flags must pack");
    assert_eq!(mixed.len(), TERRAIN_LAYER_PARAMS_BYTES);

    let read_f32 = |bytes: &[u8], offset: usize| -> f32 {
        f32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ])
    };
    // `uv_scale_pan` occupies 4 * 16 = 64 bytes; `uv_rot[slot]` starts at 64 + slot * 16.
    // Lane .z (+8) is normal_strength, lane .w (+12) is per-layer has_lightmap.
    let expected_w = [1.0f32, 0.0, 1.0, 0.0];
    let expected_n = [0.5f32, 0.75, 1.0, 0.0];
    for slot in 0..4 {
        let base = 64 + slot * 16;
        assert_eq!(read_f32(&mixed, base + 8), expected_n[slot]);
        assert_eq!(read_f32(&mixed, base + 12), expected_w[slot]);
    }

    // Legacy mesh-wide helper splats `[true; 4]` across all 4 slots.
    let splatted = pack_layer_params_with_normals_and_lightmap(&layers, [0.5; 4], true)
        .expect("splatted helper must pack");
    for slot in 0..4 {
        assert_eq!(read_f32(&splatted, 64 + slot * 16 + 12), 1.0);
    }

    // Non-finite or negative normal strength fails cleanly without panicking.
    assert!(
        pack_layer_params_with_normals_and_layer_lightmaps(
            &layers,
            [f32::NAN, 0.5, 0.5, 0.5],
            [true; 4],
        )
        .is_err()
    );
    assert!(
        pack_layer_params_with_normals_and_layer_lightmaps(
            &layers,
            [-0.1, 0.5, 0.5, 0.5],
            [true; 4],
        )
        .is_err()
    );

    // Headless wgpu shader module validation of `terrain_wgsl_source()` (including `lm_coverage`
    // and `static_weight` in `fs_dynamic_lights`).
    let Some((device, _queue, errors)) = headless_gpu() else {
        return;
    };
    let wgsl = terrain_wgsl_source();
    assert!(wgsl.contains("let lm_coverage = clamp("));
    assert!(wgsl.contains("let static_weight = 1.0 - lm_coverage;"));
    let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w14 terrain wgsl validation"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    assert_no_gpu_errors(&errors);
}

fn run_edge_apply_step_pass(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: (u32, u32),
    near: f32,
    depth_uu: f32,
) -> Vec<u8> {
    let (w, h) = size;
    let color_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w14 edge color"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("w14 edge depth"),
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

    let rev_z = (near / depth_uu).clamp(1e-6, 1.0);
    let fill_wgsl = format!(
        r#"
@vertex
fn vs_left(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {{
    var pos = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, -1.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(0.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    return vec4<f32>(pos[vid], {rev_z:?}, 1.0);
}}
"#
    );
    let fill_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w14 depth fill"),
        source: wgpu::ShaderSource::Wgsl(fill_wgsl.into()),
    });
    let fill_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w14 fill pl"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let fill_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("w14 fill pipe"),
        layout: Some(&fill_pl),
        vertex: wgpu::VertexState {
            module: &fill_mod,
            entry_point: Some("vs_left"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: None,
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    let uniform_bytes =
        edge_apply_uniform_bytes_ex(w, h, near, false, 1.0, [0.0, 0.0, 0.0], false);
    assert_eq!(uniform_bytes.len() as u64, EDGE_APPLY_UNIFORM_BYTES);
    let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("w14 edge uniform"),
        contents: &uniform_bytes,
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w14 edge bgl"),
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
                    min_binding_size: std::num::NonZeroU64::new(EDGE_APPLY_UNIFORM_BYTES),
                },
                count: None,
            },
        ],
    });
    let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("w14 edge bg"),
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&depth_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: uniform_buf.as_entire_binding(),
            },
        ],
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w14 edge shader"),
        source: wgpu::ShaderSource::Wgsl(EDGE_APPLY_SHADER.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("w14 edge pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("w14 edge pipe"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_edge_apply"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_edge_apply"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::Src,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::OVER,
                }),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let padded_bpr = (w * 4).div_ceil(256) * 256;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("w14 edge readback"),
        size: u64::from(padded_bpr) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut dpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w14 depth fill pass"),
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
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("w14 edge pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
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
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &color_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bpr),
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
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("map recv").expect("map ok");
    let mapped = slice.get_mapped_range().expect("mapped range");
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let start = (y * padded_bpr) as usize;
        out.extend_from_slice(&mapped[start..start + (w * 4) as usize]);
    }
    drop(mapped);
    readback.unmap();
    out
}

#[test]
fn edge_apply_preserves_2px_720p_and_scales_3px_at_1440p_gpu_proof() {
    assert!(EDGE_APPLY_SHADER.contains("max(w / 1920.0, 1.0)"));
    assert!(EDGE_APPLY_SHADER.contains("max(h / 1080.0, 1.0)"));
    assert!(EDGE_APPLY_SHADER.contains("let edge_lo = 0.10;"));
    assert!(EDGE_APPLY_SHADER.contains("fog_keep = clamp("));

    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let px = |img: &[u8], w: u32, x: u32, y: u32| -> u8 { img[((y * w + x) * 4) as usize] };

    // 720p: 2px silhouette ink (`sx = 2`), clean 3px away.
    let img_720 = run_edge_apply_step_pass(&device, &queue, (1280, 720), 10.0, 300.0);
    assert!(px(&img_720, 1280, 639, 360) < 20);
    assert!(px(&img_720, 1280, 638, 360) < 30);
    assert_eq!(px(&img_720, 1280, 637, 360), 255);

    // 1440p: proportional 3px silhouette ink (`sx = round(2 * 2560 / 1920) = 3`), clean 4px away.
    let img_1440 = run_edge_apply_step_pass(&device, &queue, (2560, 1440), 10.0, 300.0);
    assert!(px(&img_1440, 2560, 1279, 720) < 20);
    assert!(px(&img_1440, 2560, 1277, 720) < 30);
    assert_eq!(px(&img_1440, 2560, 1276, 720), 255);

    assert_no_gpu_errors(&errors);
}

fn synthetic_terrain_quad(cast_dynamic_shadow: bool) -> TerrainMesh {
    let name = if cast_dynamic_shadow {
        "SynthTerrainCaster"
    } else {
        "SynthTerrainNoCast"
    };
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, name, Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.bool_tag("bCastShadow", true));
    p.extend(b.bool_tag("bCastDynamicShadow", cast_dynamic_shadow));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), "synth_w14".into(), b.build())
        .expect("build synth terrain package");
    let mut mesh = decode_terrain_mesh(&pkg, tref).expect("decode synth terrain mesh");
    let mk_v = |pos: [f32; 3], uv: [f32; 2]| TerrainVertex {
        position: pos,
        normal: [0.0, 0.0, 1.0],
        uv,
        layer_weights: [1.0, 0.0, 0.0, 0.0],
        layer_indices: [0, 0, 0, 0],
    };
    mesh.vertices = vec![
        mk_v([100.0, -400.0, 0.0], [0.0, 0.0]),
        mk_v([900.0, -400.0, 0.0], [1.0, 0.0]),
        mk_v([900.0, 400.0, 0.0], [1.0, 1.0]),
        mk_v([100.0, 400.0, 0.0], [0.0, 1.0]),
    ];
    mesh.indices = vec![0, 3, 2, 0, 2, 1];
    mesh.layers = vec![TerrainLayerInfo::new(
        0,
        "SynthSnow",
        TerrainUvMapping::default(),
    )];
    mesh
}

#[test]
fn scene_renderer_skips_pass0_terrain_shadow_when_no_terrain_casts_dynamic_shadow() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };
    let scene = Scene::empty("SynthW14Pass0_P", SceneAssets::new(PathBuf::new()));
    let plan = DrawPlan::build(&scene);
    let mut lighting = Lighting::viewer();
    lighting.sun = [1.0, 0.95, 0.9];
    lighting.sun_direction = [0.3, 0.3, 0.9];
    lighting.sky_upper = [0.2, 0.3, 0.5];
    lighting.sky_lower = [0.1, 0.1, 0.12];
    lighting.fog = FogParams::disabled();
    let eye = [120.0, 120.0, 260.0];
    let cam = FlyCamera::at(
        eye,
        Rotator {
            pitch: -5825,
            yaw: 0,
            roll: 0,
        },
    );
    let vp = cam.view_projection(64, 64).expect("view_projection");
    let mut no_tex = |path: &str| -> Result<TextureAsset, String> { Err(format!("none: {path}")) };

    // 1. `cast_dynamic_shadow = false`: `shadow_caster_mesh_count() == 0`, Pass-0 skipped.
    let mut r_nocast = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        lighting.clone(),
        &mut no_tex,
    )
    .expect("create nocast renderer");
    r_nocast.set_shadow_strength(0.85);
    let t_nocast = TerrainRenderer::from_meshes(
        &device,
        &queue,
        r_nocast.scene_color_format(),
        &[synthetic_terrain_quad(false)],
        &mut no_tex,
    )
    .expect("create nocast terrain");
    assert_eq!(t_nocast.shadow_caster_mesh_count(), 0);
    r_nocast.set_terrain(Some(t_nocast));
    let _ = r_nocast
        .capture(&device, &queue, (64, 64), &vp, eye)
        .expect("capture nocast");
    assert!(
        !r_nocast.last_terrain_shadow_pass_drawn(),
        "Pass-0 terrain shadow pass must be skipped when shadow_caster_mesh_count() == 0"
    );

    // 2. `cast_dynamic_shadow = true`: `shadow_caster_mesh_count() == 1`, Pass-0 drawn.
    let mut r_cast = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        lighting,
        &mut no_tex,
    )
    .expect("create cast renderer");
    r_cast.set_shadow_strength(0.85);
    let t_cast = TerrainRenderer::from_meshes(
        &device,
        &queue,
        r_cast.scene_color_format(),
        &[synthetic_terrain_quad(true)],
        &mut no_tex,
    )
    .expect("create cast terrain");
    assert_eq!(t_cast.shadow_caster_mesh_count(), 1);
    r_cast.set_terrain(Some(t_cast));
    let _ = r_cast
        .capture(&device, &queue, (64, 64), &vp, eye)
        .expect("capture cast");
    assert!(
        r_cast.last_terrain_shadow_pass_drawn(),
        "Pass-0 terrain shadow pass must draw when a terrain mesh has cast_dynamic_shadow = true"
    );

    assert_no_gpu_errors(&errors);
}
