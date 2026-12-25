//! Wave 8B #6 E2E & unit tests for terrain linear directional shadow attenuation (`terrain_draw.rs`)
//! and UE3 `LightAttenuationTexture` / `bEnableDistanceShadowFading` / `DistanceFadeParameters`
//! parity across `Sm3TerrainRuntime` and static/skinned SM3 `AdditiveSunLight` shaders
//! (`sm3_runtime.rs`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Synthetic fixtures only (`AGENTS.md` Rule 9).
//! Live `Borderlands2.exe` pre-Uber HDR parity remains `UNVERIFIED` (`AGENTS.md` Rule 7).

use std::sync::{Arc, Mutex};

use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_assets::texture::TextureAsset;
use ow_core::units::Rotator;
use ow_host::camera::FlyCamera;
use ow_host::draw::Sm3MaterialData;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::sm3_runtime::{
    DEFAULT_CSM_SHADOW_FADE_RANGE_UU, DEFAULT_CSM_SHADOW_FADE_START_UU, Sm3AdapterMode,
    Sm3AdapterSemantics, Sm3BatchUniforms, Sm3FrameUniforms,
    generate_terrain_adapter_vs_wgsl_with_semantics, pack_sm3_constants,
    ps_supports_distance_shadow_fading, rewrite_light_attenuation_samples, sm3_constants_layout,
    wrap_static_sm3_ps_wgsl, wrap_terrain_layer_ps_wgsl,
};
use ow_host::sm3_wgsl::{
    CompiledSm3Shader, Sm3InputSemantic, Sm3OutputSemantic, Sm3ParamBinding, Sm3ParamRegSet,
    Sm3SamplerDecl, Sm3SamplerDim, Sm3Semantic, Sm3Stage, Sm3UniformExpressionSet,
};
use ow_host::terrain_draw::{
    TerrainCameraUniform, TerrainLightingUniform, TerrainRenderer,
};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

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
    let package = Package::from_decoded(Default::default(), "tex".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

fn synthetic_quad_terrain(
    positions: [[f32; 3]; 4],
    normal: [f32; 3],
    diffuse_path: &str,
) -> TerrainMesh {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let tref = b.add_export(cls_terrain, "Terrain_Wave8bQuad", Vec::new());
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        p.extend(32768u16.to_le_bytes());
    }
    p.extend(4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    b.set_payload(tref, p);
    let pkg = Package::from_decoded(Default::default(), "synth_quad".into(), b.build()).unwrap();
    let mut mesh = decode_terrain_mesh(&pkg, tref).unwrap();

    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let vertices = (0..4)
        .map(|i| TerrainVertex {
            position: positions[i],
            normal,
            uv: uvs[i],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 0, 0, 0],
        })
        .collect();
    let mut layer = TerrainLayerInfo::new(0, "SynthSnow", TerrainUvMapping::default());
    layer.diffuse_texture_path = Some(diffuse_path.to_string());
    mesh.vertices = vertices;
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    mesh.layers = vec![layer];
    mesh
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

fn synthetic_frame(receive_dynamic_shadows: bool) -> Sm3FrameUniforms {
    Sm3FrameUniforms {
        view_proj: Mat4::IDENTITY,
        inv_view_proj: Mat4::IDENTITY,
        viewport_size: [1280, 720],
        near_plane: ow_host::camera::NEAR,
        camera_pos: [10.0, 20.0, 30.0],
        sun_dir: [0.4, -0.68, 0.62],
        sun_color: [3.0, 2.92, 2.88],
        sky_upper: [1.0, 1.35, 2.15],
        sky_lower: [1.1, 0.97, 0.87],
        raw_sky_upper: [0.134, 0.300, 0.672],
        raw_sky_lower: [0.063, 0.053, 0.044],
        lightmap_tint: [0.031, 0.069, 0.155],
        tod_specular_tint: [1.8, 1.8, 1.8],
        sdf_shadow_params: [-0.3333333, 3.0, 8.0],
        rim_color: [0.47, 0.59, 0.83],
        exposure: 1.0,
        time_sec: 1.0,
        receive_dynamic_shadows,
        sky_time_of_day_override: None,
        sky_brightness_override: None,
        cloud_brightness_override: None,
        cloud_cap_opacity_override: None,
        sun_spot_brightness_override: None,
        enable_aurora_override: None,
        sky_horizon_color_multiplier_override: None,
    }
}

/// Builds a synthetic `CompiledSm3Shader` mirroring BL2's cooked
/// `TLightPixelShaderFDirectionalLightPolicyFSignedDistanceFieldShadowTexturePolicy`
/// (`r5 = la * la; r1 = lerp(r5.w, static_sdf, fade_t); r4 = r5 * r1; oC0 = r4 * LightColor`).
fn synthetic_sdf_additive_sun_ps(with_dist_fade: bool) -> CompiledSm3Shader {
    let wgsl = if with_dist_fade {
        r#"struct Sm3Constants {
    c: array<vec4<f32>, 6>,
    b: array<vec4<u32>, 4>,
}
@group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;
@group(1) @binding(2) var t_s1: texture_2d<f32>;
@group(1) @binding(3) var smp_s1: sampler;
@group(1) @binding(6) var t_s3: texture_2d<f32>;
@group(1) @binding(7) var smp_s3: sampler;
struct FsIn {
    @location(0) v0: vec4<f32>,
    @location(1) v1: vec4<f32>,
    @location(2) v2: vec4<f32>,
    @location(3) v3: vec4<f32>,
}
struct FsOut {
    @location(0) oC0: vec4<f32>,
}
@fragment
fn fs_main(inp: FsIn) -> FsOut {
    let sh_raw = textureSample(t_s3, smp_s3, inp.v0.zw).x;
    var r4 = vec4<f32>(sh_raw, sh_raw, sh_raw, 1.0);
    if ((sm3_c.b[0u][0u] != 0u)) {
        let r1_s = textureSample(t_s1, smp_s1, vec2<f32>(0.5, 0.5));
        let r5 = r1_s * r1_s;
        var r1_f = vec4<f32>(r4.z);
        if ((sm3_c.b[0u][1u] != 0u)) {
            let fade_t = clamp((inp.v3.w - sm3_c.c[4u].x) * sm3_c.c[4u].y, 0.0, 1.0);
            r1_f = vec4<f32>(fade_t * (r4.z - r5.w) + r5.w);
        }
        r4 = r5 * r1_f;
    }
    let oC0 = vec4<f32>((r4 * sm3_c.c[2u]).xyz, 0.0);
    var res: FsOut;
    res.oC0 = oC0;
    return res;
}
"#
        .to_string()
    } else {
        r#"struct Sm3Constants {
    c: array<vec4<f32>, 4>,
    b: array<vec4<u32>, 4>,
}
@group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;
@group(1) @binding(2) var t_s1: texture_2d<f32>;
@group(1) @binding(3) var smp_s1: sampler;
struct FsIn {
    @location(0) v0: vec4<f32>,
}
struct FsOut {
    @location(0) oC0: vec4<f32>,
}
@fragment
fn fs_main(inp: FsIn) -> FsOut {
    var r4 = vec4<f32>(1.0);
    if ((sm3_c.b[0u][0u] != 0u)) {
        let r1_s = textureSampleLevel(t_s1, smp_s1, vec2<f32>(0.5, 0.5), 0.0);
        r4 = r1_s * r1_s;
    }
    let oC0 = vec4<f32>((r4 * sm3_c.c[2u]).xyz, 0.0);
    var res: FsOut;
    res.oC0 = oC0;
    return res;
}
"#
        .to_string()
    };

    let mut param_map = vec![
        Sm3ParamBinding {
            name: "LightAttenuationTexture".into(),
            reg_set: Sm3ParamRegSet::Sampler,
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
            name: "bReceiveDynamicShadows".into(),
            reg_set: Sm3ParamRegSet::Bool,
            base_index: 0,
            num_registers: 1,
        },
    ];
    let mut samplers_used = vec![Sm3SamplerDecl {
        slot: 1,
        dim: Sm3SamplerDim::Tex2D,
        texture_binding: 2,
        sampler_binding: 3,
    }];
    let mut inputs = vec![Sm3InputSemantic {
        semantic: Sm3Semantic::TexCoord,
        usage_index: 2,
        reg: 0,
        write_mask: 0xF,
        wgsl_location: Some(0),
    }];
    if with_dist_fade {
        param_map.push(Sm3ParamBinding {
            name: "ShadowTexture".into(),
            reg_set: Sm3ParamRegSet::Sampler,
            base_index: 3,
            num_registers: 1,
        });
        param_map.push(Sm3ParamBinding {
            name: "DistanceFadeParameters".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 4,
            num_registers: 1,
        });
        param_map.push(Sm3ParamBinding {
            name: "bEnableDistanceShadowFading".into(),
            reg_set: Sm3ParamRegSet::Bool,
            base_index: 1,
            num_registers: 1,
        });
        samplers_used.push(Sm3SamplerDecl {
            slot: 3,
            dim: Sm3SamplerDim::Tex2D,
            texture_binding: 6,
            sampler_binding: 7,
        });
        inputs.extend([
            Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 4,
                reg: 1,
                write_mask: 0x7,
                wgsl_location: Some(1),
            },
            Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 6,
                reg: 2,
                write_mask: 0x7,
                wgsl_location: Some(2),
            },
            Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: 7,
                reg: 3,
                write_mask: 0xF,
                wgsl_location: Some(3),
            },
        ]);
    }

    CompiledSm3Shader {
        stage: Sm3Stage::Fragment,
        wgsl,
        inline_defs: Vec::new(),
        inputs,
        outputs: vec![Sm3OutputSemantic {
            semantic: Sm3Semantic::Color,
            usage_index: 0,
            reg: 0,
            wgsl_location: Some(0),
            is_builtin_position: false,
            is_builtin_depth: false,
        }],
        samplers_used,
        const_slots_used: if with_dist_fade {
            vec![0, 1, 2, 3, 4, 5]
        } else {
            vec![0, 1, 2, 3]
        },
        const_buffer_len: if with_dist_fade { 6 } else { 4 },
        uses_relative_const: false,
        int_regs_used: Vec::new(),
        bool_regs_used: if with_dist_fade { vec![0, 1] } else { vec![0] },
        param_map,
        instruction_count: 16,
    }
}

#[test]
fn terrain_draw_directional_shadow_attenuation_is_linear_at_half_visibility() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    // Vertical white snow quad at X = 200 facing -X (normal = [-1, 0, 0]).
    let wall_mesh = synthetic_quad_terrain(
        [
            [200.0, -150.0, -150.0],
            [200.0, 150.0, -150.0],
            [200.0, 150.0, 150.0],
            [200.0, -150.0, 150.0],
        ],
        [-1.0, 0.0, 0.0],
        "Wave8bWhiteSnow_Dif",
    );
    let mut white_tex = |path: &str| -> Result<TextureAsset, String> {
        match path {
            "Wave8bWhiteSnow_Dif" => Ok(solid_tex(path, [255, 255, 255, 255])),
            other => Err(format!("absent {other}")),
        }
    };
    let mut renderer = TerrainRenderer::from_meshes(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        std::slice::from_ref(&wall_mesh),
        &mut white_tex,
    )
    .unwrap();

    // Build a 2x2 Depth32Float shadow map with left column = 0.1 (occluded against cmp_z = 0.5)
    // and right column = 0.9 (lit against cmp_z = 0.5). At uv = (0.5, 0.5) with FilterMode::Linear
    // and shadow_params.z = 0.0 (zero PCF texel offset), hardware comparison filtering yields
    // exact rt_shadow = 0.5.
    let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wave8b half-lit depth shadow"),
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
    // Clear left half (x = 0) to depth 0.1 and right half (x = 1) to depth 0.9 using scissor +
    // fullscreen depth clear? wgpu clears whole attachment, so use a tiny depth-only render pass
    // writing 0.1 on x < 0 (left column) and 0.9 on x >= 0 (right column).
    let depth_fill_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave8b split depth fill"),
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
        label: Some("wave8b empty pl"),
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
    let pipe_left = make_depth_pipe("vs_left");
    let pipe_right = make_depth_pipe("vs_right");
    {
        let mut enc = device.create_command_encoder(&Default::default());
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("wave8b fill split shadow"),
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
        label: Some("wave8b linear cmp sampler"),
        compare: Some(wgpu::CompareFunction::LessEqual),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    renderer.set_directional_shadow_map(&device, &shadow_view, &shadow_sampler);

    // Map every world point directly to shadow clip (0.0, 0.0, 0.5, 1.0) -> uv = (0.5, 0.5),
    // sc.z = 0.5, so every PCF tap lands on the exact bilinear midpoint between 0.1 and 0.9.
    let constant_mid_shadow_vp = Mat4 {
        cols: [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ],
    };
    // shadow_strength = 1.0, depth_bias = 0.0, texel = 0.0, active = 1.0.
    renderer.update_directional_shadow(&queue, &constant_mid_shadow_vp, [1.0, 0.0, 0.0, 1.0]);

    let cam = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
    let vp = cam.view_projection(32, 32).unwrap();
    let cam_u = TerrainCameraUniform {
        view_proj: vp,
        camera_pos: [0.0, 0.0, 0.0],
    };
    // Pure directional sun normal to the quad (N.L = 1.0), zero sky light.
    let mut sun_only = dark_terrain_lighting();
    sun_only.sun_direction = [-1.0, 0.0, 0.0];
    sun_only.sun_color = [1.0, 1.0, 1.0];

    let rgba_half = renderer
        .capture(&device, &queue, (32, 32), &cam_u, &sun_only)
        .unwrap();
    let px = &rgba_half[(16 * 32 + 16) * 4..][..4];
    // Linear 0.5 + tiny grazing Fresnel specular (~0.01) encodes to sRGB ~188 (180..=200).
    // The old squared bug `rt_shadow * rt_shadow = 0.25` encoded to sRGB ~137 (< 150)!
    assert!(
        (178..=202).contains(&px[0])
            && (178..=202).contains(&px[1])
            && (178..=202).contains(&px[2]),
        "terrain rt_shadow=0.5 must attenuate linearly (~188 sRGB), NOT squared 0.25 (~137 sRGB); got {px:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}

#[test]
fn sm3_light_attenuation_rewrite_distance_fade_constants_and_naga_validation() {
    let ps_with_fade = synthetic_sdf_additive_sun_ps(true);
    let ps_no_fade = synthetic_sdf_additive_sun_ps(false);

    assert!(ps_supports_distance_shadow_fading(&ps_with_fade));
    assert!(!ps_supports_distance_shadow_fading(&ps_no_fade));

    // 1. Distance-fade shader encodes UE3 LightAttenuationTexture as vec4(1, 1, 1, sqrt(vis)).
    let rewritten_fade = rewrite_light_attenuation_samples(&ps_with_fade.wgsl, &ps_with_fade);
    assert!(rewritten_fade.contains("fn _ow_decode_light_atten("));
    assert!(rewritten_fade.contains("vec4<f32>(1.0, 1.0, 1.0, sqrt(clamp(raw.w, 0.0, 1.0)))"));
    assert!(rewritten_fade.contains("_ow_decode_light_atten(textureSample(t_s1, smp_s1,"));
    // ShadowTexture (t_s3) must NOT be rewritten.
    assert!(!rewritten_fade.contains("_ow_decode_light_atten(textureSample(t_s3, smp_s3,"));

    // 2. Non-fade shader encodes sqrt(clamp(raw, 0, 1)) so Square(la) == linear vis.
    let rewritten_no_fade = rewrite_light_attenuation_samples(&ps_no_fade.wgsl, &ps_no_fade);
    assert!(rewritten_no_fade.contains("sqrt(clamp(raw, vec4<f32>(0.0), vec4<f32>(1.0)))"));
    assert!(rewritten_no_fade.contains("_ow_decode_light_atten(textureSampleLevel(t_s1, smp_s1,"));

    // 3. Static and terrain wrappers preserve the LightAttenuationTexture decode helper and emit
    //    paired vertex adapters that validate cleanly under wgpu/Naga.
    let (static_wrapped, _extras) =
        wrap_static_sm3_ps_wgsl(&ps_with_fade, Sm3AdapterMode::AdditiveSunLight);
    assert!(static_wrapped.contains("fn _ow_decode_light_atten("));

    let (terrain_wrapped, weight_loc) =
        wrap_terrain_layer_ps_wgsl(&ps_with_fade).expect("terrain wrap must succeed");
    assert!(terrain_wrapped.contains("fn _ow_decode_light_atten("));
    assert!(terrain_wrapped.contains("_ow_layer_w"));
    let terrain_vs = generate_terrain_adapter_vs_wgsl_with_semantics(
        &ps_with_fade,
        Sm3AdapterMode::AdditiveSunLight,
        Some(weight_loc),
        Sm3AdapterSemantics::default(),
    );
    assert!(terrain_vs.contains("out.o_layer_w = layer_w;"));

    // 4. pack_sm3_constants enables bEnableDistanceShadowFading and fills default CSM
    //    DistanceFadeParameters when receive_dynamic_shadows is active, preserves explicit
    //    cooked DistanceFadeParameters, and disables both bools when dynamic shadows are off.
    let (_, _, has_b, total_bytes) = sm3_constants_layout(&ps_with_fade).unwrap();
    assert!(has_b);
    let exprs = Sm3UniformExpressionSet::default();
    let mat_default = Sm3MaterialData::default();
    let frame_on = synthetic_frame(true);
    let mut buf = vec![0u8; total_bytes];
    pack_sm3_constants(
        &ps_with_fade,
        &exprs,
        &mat_default,
        &frame_on,
        &Sm3BatchUniforms::default(),
        &mut buf,
    );
    let read_f32 = |b: &[u8], off: usize| f32::from_le_bytes(b[off..off + 4].try_into().unwrap());
    let read_u32 = |b: &[u8], off: usize| u32::from_le_bytes(b[off..off + 4].try_into().unwrap());

    // c[2] = LightColorAndFalloffExponent = sun_color * exposure.
    assert!((read_f32(&buf, 2 * 16) - 3.0).abs() < 1e-5);
    assert!((read_f32(&buf, 2 * 16 + 4) - 2.92).abs() < 1e-5);
    assert!((read_f32(&buf, 2 * 16 + 8) - 2.88).abs() < 1e-5);
    // c[4] = DistanceFadeParameters = [fade_start, 1/fade_range, 0, 0].
    assert!((read_f32(&buf, 4 * 16) - DEFAULT_CSM_SHADOW_FADE_START_UU).abs() < 1e-4);
    assert!(
        (read_f32(&buf, 4 * 16 + 4) - (1.0 / DEFAULT_CSM_SHADOW_FADE_RANGE_UU)).abs() < 1e-6
    );
    // b[0][0] = bReceiveDynamicShadows = 1, b[0][1] = bEnableDistanceShadowFading = 1.
    let b_off = 6 * 16;
    assert_eq!(read_u32(&buf, b_off), 1);
    assert_eq!(read_u32(&buf, b_off + 4), 1);

    // Explicit cooked DistanceFadeParameters must be preserved verbatim.
    let mut mat_cooked = Sm3MaterialData::default();
    mat_cooked
        .vectors
        .push(("DistanceFadeParameters".into(), [4500.0, 0.002, 0.0, 0.0]));
    pack_sm3_constants(
        &ps_with_fade,
        &exprs,
        &mat_cooked,
        &frame_on,
        &Sm3BatchUniforms::default(),
        &mut buf,
    );
    assert!((read_f32(&buf, 4 * 16) - 4500.0).abs() < 1e-4);
    assert!((read_f32(&buf, 4 * 16 + 4) - 0.002).abs() < 1e-6);

    // When receive_dynamic_shadows == false, both bools are 0 and fallback fade is zeroed.
    let frame_off = synthetic_frame(false);
    pack_sm3_constants(
        &ps_with_fade,
        &exprs,
        &mat_default,
        &frame_off,
        &Sm3BatchUniforms::default(),
        &mut buf,
    );
    assert_eq!(read_u32(&buf, b_off), 0);
    assert_eq!(read_u32(&buf, b_off + 4), 0);
    assert_eq!(read_f32(&buf, 4 * 16), 0.0);
    assert_eq!(read_f32(&buf, 4 * 16 + 4), 0.0);

    // 5. Real wgpu/Naga validation of all rewritten WGSL modules (zero validation errors).
    if let Some((device, _queue, errors)) = headless_gpu() {
        for (label, src) in [
            ("rewritten_fade_ps", rewritten_fade.as_str()),
            ("rewritten_no_fade_ps", rewritten_no_fade.as_str()),
            ("static_wrapped_ps", static_wrapped.as_str()),
            ("terrain_wrapped_ps", terrain_wrapped.as_str()),
            ("terrain_adapter_vs", terrain_vs.as_str()),
        ] {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
            let err = block_on(scope.pop());
            assert!(err.is_none(), "{label} failed wgpu/Naga validation: {err:?}");
        }
        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "uncaptured wgpu errors: {:?}", *errs);
    }
}

#[test]
fn sm3_additive_sun_csm_distance_fade_replaces_stale_static_sdf_inside_radius_gpu() {
    let Some((device, queue, errors)) = headless_gpu() else {
        return;
    };

    // Execute the rewritten BL2 AdditiveSunLight SDF shader on GPU and verify:
    //  - Near pixel (view_depth = 200 uu < 3200 uu) with static_sdf = 0.0 and CSM vis = 0.5
    //    outputs linear 0.5 (NOT 0.0 from stale static SDF, NOT 0.25 vis^2, NOT 0.0625 vis^4).
    //  - Far pixel (view_depth = 5000 uu > 4200 uu) with static_sdf = 0.25 and CSM vis = 1.0
    //    fades cleanly to static_sdf = 0.25.
    let ps = synthetic_sdf_additive_sun_ps(true);
    let rewritten_ps = rewrite_light_attenuation_samples(&ps.wgsl, &ps);

    let vs_src = r#"
struct DepthU { view_depth: f32, _p0: f32, _p1: f32, _p2: f32 }
@group(2) @binding(0) var<uniform> depth_u: DepthU;
struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) v0: vec4<f32>,
    @location(1) v1: vec4<f32>,
    @location(2) v2: vec4<f32>,
    @location(3) v3: vec4<f32>,
}
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> Out {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var o: Out;
    o.clip = vec4<f32>(x, y, 0.5, 1.0);
    o.v0 = vec4<f32>(0.5, 0.5, 0.5, 0.5);
    o.v1 = vec4<f32>(0.0, 0.0, 1.0, 1.0);
    o.v2 = vec4<f32>(0.0, 0.0, 1.0, 0.0);
    o.v3 = vec4<f32>(0.0, 0.0, 0.0, depth_u.view_depth);
    return o;
}
"#;

    let vs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave8b csm fade vs"),
        source: wgpu::ShaderSource::Wgsl(vs_src.into()),
    });
    let fs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wave8b csm fade ps"),
        source: wgpu::ShaderSource::Wgsl(rewritten_ps.into()),
    });

    let (_, _, _, total_bytes) = sm3_constants_layout(&ps).unwrap();
    let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave8b bgl0"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(total_bytes as u64),
            },
            count: None,
        }],
    });
    let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave8b bgl1"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let bgl2 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("wave8b bgl2"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: std::num::NonZeroU64::new(16),
            },
            count: None,
        }],
    });

    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("wave8b pl"),
        bind_group_layouts: &[Some(&bgl0), Some(&bgl1), Some(&bgl2)],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wave8b pipe"),
        layout: Some(&pl),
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
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });

    let make_1x1 = |rgba: [u8; 4]| {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave8b 1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        tex.create_view(&Default::default())
    };
    let smp = device.create_sampler(&wgpu::SamplerDescriptor::default());

    let mut frame = synthetic_frame(true);
    frame.sun_color = [1.0, 1.0, 1.0];
    let mut c_buf_bytes = vec![0u8; total_bytes];
    pack_sm3_constants(
        &ps,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &frame,
        &Sm3BatchUniforms::default(),
        &mut c_buf_bytes,
    );
    let c_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("wave8b c_buf"),
        size: total_bytes as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&c_buf, 0, &c_buf_bytes);
    let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wave8b bg0"),
        layout: &bgl0,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: c_buf.as_entire_binding(),
        }],
    });

    let run_case = |view_depth: f32, csm_byte: u8, static_sdf_byte: u8| -> [u8; 4] {
        let la_view = make_1x1([csm_byte, csm_byte, csm_byte, csm_byte]);
        let sh_view = make_1x1([static_sdf_byte, static_sdf_byte, static_sdf_byte, 255]);
        let bg1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave8b bg1"),
            layout: &bgl1,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&la_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&smp),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&sh_view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(&smp),
                },
            ],
        });
        let d_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wave8b d_buf"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut db = [0u8; 16];
        db[0..4].copy_from_slice(&view_depth.to_le_bytes());
        queue.write_buffer(&d_buf, 0, &db);
        let bg2 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wave8b bg2"),
            layout: &bgl2,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: d_buf.as_entire_binding(),
            }],
        });

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wave8b target"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let tview = target.create_view(&Default::default());
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wave8b readback"),
            size: 256 * 4,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wave8b pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &tview,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bg0, &[]);
            pass.set_bind_group(1, &bg1, &[]);
            pass.set_bind_group(2, &bg2, &[]);
            pass.draw(0..3, 0..1);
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
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let done = Arc::new(Mutex::new(false));
        let done2 = Arc::clone(&done);
        slice.map_async(wgpu::MapMode::Read, move |_| {
            if let Ok(mut g) = done2.lock() {
                *g = true;
            }
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().unwrap();
        let px = [data[0], data[1], data[2], data[3]];
        drop(data);
        readback.unmap();
        px
    };

    // Case 1: Inside CSM radius (200 uu), stale static SDF = 0, live CSM = 0.5 (128/255).
    // Must output linear ~128 (NOT 0 from stale SDF, NOT 64 from vis^2, NOT 16 from vis^4).
    let near_px = run_case(200.0, 128, 0);
    assert!(
        (124..=132).contains(&near_px[0])
            && (124..=132).contains(&near_px[1])
            && (124..=132).contains(&near_px[2]),
        "inside CSM radius (200 uu), linear CSM 0.5 must replace stale static SDF 0.0 (~128), got {near_px:?}"
    );

    // Case 2: Beyond CSM fade range (5000 uu), CSM = 1.0 (255), baked static SDF = 0.25 (64/255).
    // Must smoothly transition to baked static SDF (~64).
    let far_px = run_case(5000.0, 255, 64);
    assert!(
        (60..=68).contains(&far_px[0])
            && (60..=68).contains(&far_px[1])
            && (60..=68).contains(&far_px[2]),
        "beyond CSM fade range (5000 uu), baked static SDF 0.25 (~64) must govern, got {far_px:?}"
    );

    // Case 3: Mid-transition (3700 uu, fade_t = 0.5), CSM = 1.0 (255), static SDF = 0.0 (0).
    // Must blend linearly to 0.5 (~128).
    let mid_px = run_case(3700.0, 255, 0);
    assert!(
        (124..=132).contains(&mid_px[0])
            && (124..=132).contains(&mid_px[1])
            && (124..=132).contains(&mid_px[2]),
        "mid CSM fade transition (3700 uu) must blend linearly to ~128, got {mid_px:?}"
    );

    let errs = errors.lock().unwrap();
    assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
}
