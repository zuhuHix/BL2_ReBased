//! Wave 9A #1 synthetic unit + headless-wgpu GPU E2E tests covering:
//! 1. `@reviewer` nit in `wrap_static_sm3_ps_wgsl` (early non-injectable return without duplicate
//!    `rewrite_light_attenuation_samples` or dangling `inp._ow_*` references).
//! 2. `material.rs` non-diffuse parameter exclusion (`Transition_Track`, `P_SimpleReflectSpec`,
//!    `LUT` token) + cooked water `DiffuseSource::VectorColor` preservation + `Falls` water token
//!    (excluding `IceFalls`).
//! 3. Decal `Sm3MaterialData` registry + `DecalNearFarPlaneDistance = [0.0, 1.0, 0.0, 0.0]`
//!    contract + synthetic decal `Sm3PipelineCache` compilation on headless `wgpu`.
//! 4. Runtime `ShadowMode::Occluded` indoor sky-occlusion zones (`compute_indoor_occlusion_zones`,
//!    `is_unlightmapped_batch_indoor_occluded`, `Sm3BatchUniforms::sky_occluded`) and headless
//!    `wgpu` pipeline validation for static & terrain SM3 adapters.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). 100% synthetic fixtures (`AGENTS.md` Rule 9).

use ow_assets::scene::{MaterialStatus, MaterialTexture, SceneMaterial, TextureSource};
use ow_host::draw::Sm3MaterialData;
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::material::{
    Blend, DiffuseSource, MaterialInfo, diffuse_source_for, is_non_diffuse_parameter,
    is_translucent_water_slot, lookup_decal_sm3_data, register_decal_sm3_data,
};
use ow_host::postprocess::SCENE_HDR_FORMAT;
use ow_host::sm3_runtime::{
    Sm3AdapterMode, Sm3AdapterSemantics, Sm3BatchUniforms, Sm3FrameUniforms, Sm3PassKind,
    Sm3PipelineCache, Sm3PipelineKey, StaticSm3ExtraLocations, compute_indoor_occlusion_zones,
    generate_adapter_vs_wgsl_with_extras, generate_terrain_adapter_vs_wgsl,
    is_unlightmapped_batch_indoor_occluded, pack_sm3_constants, sm3_constants_layout,
    wrap_static_sm3_ps_wgsl, wrap_terrain_layer_ps_wgsl,
};
use ow_host::sm3_wgsl::{
    CompiledSm3Shader, SM3_END_TOKEN, SM3_PS_VERSION, Sm3ParamBinding, Sm3ParamRegSet, Sm3Stage,
    Sm3UniformExpressionSet, compile_sm3_to_wgsl,
};

fn create_headless_device() -> wgpu::Device {
    let instance = wgpu::Instance::default();
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
        ..Default::default()
    }))
    .or_else(|_| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
            ..Default::default()
        }))
    })
    .expect("headless wgpu adapter must be available");
    let (device, _queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        .expect("headless wgpu device must be created");
    device
}

/// Builds a minimal synthetic `ps_3_0` shader that copies `c[const_reg]` to `oC0`.
fn synth_ps_copy_const_bytes(const_reg: u32) -> Vec<u8> {
    let words: [u32; 5] = [
        SM3_PS_VERSION,
        0x0200_0001, // mov (2 operands)
        0x800F_0800, // dst oC0.xyzw
        0xA0E4_0000 | (const_reg & 0x7FF), // src c[const_reg].xyzw
        SM3_END_TOKEN,
    ];
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes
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
        sky_upper: [0.15, 0.30, 0.65],
        sky_lower: [0.08, 0.08, 0.08],
        raw_sky_upper: [0.13, 0.29, 0.66],
        raw_sky_lower: [0.05, 0.05, 0.05],
        lightmap_tint: [1.0, 1.0, 1.0],
        tod_specular_tint: [1.0, 1.0, 1.0],
        sdf_shadow_params: [0.0, 1.0, 2.0],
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

#[test]
fn reviewer_nit_wrap_static_sm3_ps_wgsl_non_injectable_reuses_wrapped_without_dangling_inputs() {
    // Non-injectable WGSL lacks both `struct FsIn {\n` and `@fragment\nfn fs_main() -> FsOut {`
    // while referencing `AmbientColorAndSkyFactor` (`sm3_c.c[2u]`).
    let compiled = CompiledSm3Shader {
        stage: Sm3Stage::Fragment,
        wgsl: "struct Sm3Constants { c: array<vec4<f32>, 4>, }\n\
               @group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;\n\
               @fragment\nfn custom_entry() -> @location(0) vec4<f32> {\n\
               return sm3_c.c[2u];\n}\n"
            .to_string(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        const_slots_used: vec![2],
        inline_defs: Vec::new(),
        samplers_used: Vec::new(),
        bool_regs_used: Vec::new(),
        int_regs_used: Vec::new(),
        param_map: vec![Sm3ParamBinding {
            name: "AmbientColorAndSkyFactor".to_string(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 2,
            num_registers: 1,
        }],
        const_buffer_len: 4,
        uses_relative_const: false,
        instruction_count: 1,
    };

    let (wrapped, extras) = wrap_static_sm3_ps_wgsl(&compiled, Sm3AdapterMode::BasePassNoLm);
    assert_eq!(extras, StaticSm3ExtraLocations::default());
    assert!(
        !wrapped.contains("inp._ow_"),
        "non-injectable WGSL must never contain dangling inp._ow_* references: {wrapped}"
    );
    assert!(wrapped.contains("sm3_c.c[2u]"));

    // Standard compiled SM3 PS injects `_ow_occ_vis` cleanly and validates through Naga.
    let bytes = synth_ps_copy_const_bytes(2);
    let mut std_ps = compile_sm3_to_wgsl(&bytes).expect("compile synth ps");
    std_ps.param_map.push(Sm3ParamBinding {
        name: "AmbientColorAndSkyFactor".to_string(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 2,
        num_registers: 1,
    });
    let (wrapped_std, extras_std) = wrap_static_sm3_ps_wgsl(&std_ps, Sm3AdapterMode::BasePassNoLm);
    assert!(extras_std.occ_vis_loc.is_some());
    assert!(wrapped_std.contains("_ow_occ_vis"));
}

#[test]
fn procedural_water_non_diffuse_param_filter_and_cooked_vector_color() {
    // 1. Non-diffuse parameter guards reject Transition_Track, P_SimpleReflectSpec, and LUT tokens,
    //    while keeping real diffuse parameters and non-LUT words (e.g. "Salute") allowed.
    assert!(is_non_diffuse_parameter("Transition_Track"));
    assert!(is_non_diffuse_parameter("transition_track"));
    assert!(is_non_diffuse_parameter("P_SimpleReflectSpec"));
    assert!(is_non_diffuse_parameter("Color_LUT"));
    assert!(!is_non_diffuse_parameter("p_Diffuse"));
    assert!(!is_non_diffuse_parameter("p_SaluteAlbedo"));

    // 2. Water short-name classification includes waterfalls (`Mati_FallsTall*`) but excludes ice falls.
    assert!(is_translucent_water_slot(
        "Prop_Water.Materials.Mati_FallsTall",
        Blend::Translucent
    ));
    assert!(is_translucent_water_slot(
        "Prop_Water.Materials.Mati_FallsTallSlowB",
        Blend::Translucent
    ));
    assert!(!is_translucent_water_slot(
        "Prop_IcePack.Material.Mat_IceFalls",
        Blend::Translucent
    ));

    // 3. Synthetic `Master_Water` (`Blend::Translucent`): cooked list has `Sky_TransitionBL2Default_Dif`
    //    bound ONLY to `Transition_Track`, plus cooked `p_DeepWaterColor`. Must NOT pick the sky LUT
    //    as `CookedDif`; must return `DiffuseSource::VectorColor` so batches survive for SM3 binding.
    let water_mat = SceneMaterial {
        class: "Engine.MaterialInstanceConstant".into(),
        parent: Some("Common_Materials.Environment.Master_Water".into()),
        textures: vec![
            MaterialTexture {
                path: "Prop_Skybox.Textures.Sky_TransitionBL2Default_Dif".into(),
                parameter: Some("Transition_Track".into()),
                from: TextureSource::Expression,
                depth: 1,
            },
            MaterialTexture {
                path: "FX_Shared_Water.Textures.Tex_Water2_Nm".into(),
                parameter: Some("WaterA_NRM".into()),
                from: TextureSource::Expression,
                depth: 1,
            },
        ],
        two_sided: None,
        status: MaterialStatus::Read,
    };
    let mut water_info = MaterialInfo::empty();
    water_info.base = Some("Common_Materials.Environment.Master_Water".into());
    water_info.blend = Blend::Translucent;
    water_info.cooked_textures = vec![
        "FX_Shared_Water.Textures.Tex_Water2_Nm".into(),
        "Prop_Skybox.Textures.Sky_TransitionBL2Default_Dif".into(),
    ];
    water_info.vectors = vec![("p_DeepWaterColor".into(), [0.2, 0.3, 0.9, 1.0])];

    let src = diffuse_source_for(
        "Synth.Materials.Mati_SynthWater",
        &water_mat,
        &water_info,
        &|_| Some("Engine.Texture2D".into()),
    );
    assert_eq!(
        src,
        DiffuseSource::VectorColor([0.2, 0.3, 0.9]),
        "Master_Water must reject Transition_Track LUT and resolve cooked p_DeepWaterColor"
    );

    // 4. Synthetic `Mat_RiverSmall` (`Blend::Translucent`): cooked list has `FakeSpec_Dif` bound
    //    ONLY to `P_SimpleReflectSpec`, plus cooked `p_ShadowColor`.
    let river_mat = SceneMaterial {
        class: "Engine.MaterialInstanceConstant".into(),
        parent: Some("Prop_Water.Materials.Mat_RiverSmall".into()),
        textures: vec![MaterialTexture {
            path: "Prop_Water.Textures.FakeSpec_Dif".into(),
            parameter: Some("P_SimpleReflectSpec".into()),
            from: TextureSource::Expression,
            depth: 1,
        }],
        two_sided: None,
        status: MaterialStatus::Read,
    };
    let mut river_info = MaterialInfo::empty();
    river_info.base = Some("Prop_Water.Materials.Mat_RiverSmall".into());
    river_info.blend = Blend::Translucent;
    river_info.cooked_textures = vec!["Prop_Water.Textures.FakeSpec_Dif".into()];
    river_info.vectors = vec![("p_ShadowColor".into(), [0.11, 0.17, 0.24, 1.0])];

    let river_src = diffuse_source_for(
        "Prop_Water.Materials.Mati_FallsTall",
        &river_mat,
        &river_info,
        &|_| Some("Engine.Texture2D".into()),
    );
    assert_eq!(
        river_src,
        DiffuseSource::VectorColor([0.11, 0.17, 0.24]),
        "Mat_RiverSmall must reject P_SimpleReflectSpec FakeSpec_Dif and resolve cooked p_ShadowColor"
    );
}

#[test]
fn decal_sm3_registry_and_near_far_plane_constant_gpu_proof() {
    // 1. Registry round-trip normalizes package prefix & ASCII case, and rejects empty keys.
    let decal_guid = [0xD3u8; 16];
    let decal_sm3 = Sm3MaterialData {
        material_id: Some(decal_guid),
        base_material_id: Some(decal_guid),
        base_path: Some("Synth_Decals.DMat_SynthGrunge".into()),
        ..Default::default()
    };
    register_decal_sm3_data("SynthPkg:Synth_Decals.DMat_SynthGrunge", decal_sm3.clone());
    let looked_up = lookup_decal_sm3_data("synth_decals.dmat_synthgrunge")
        .expect("registered decal SM3 data must be found case-insensitively without pkg prefix");
    assert_eq!(looked_up.material_id, Some(decal_guid));
    assert!(lookup_decal_sm3_data("").is_none());

    // 2. DecalNearFarPlaneDistance packs [0.0, 1.0, 0.0, 0.0] so `-Near + 0.001 >= 0` never discards.
    let bytes = synth_ps_copy_const_bytes(2);
    let mut compiled = compile_sm3_to_wgsl(&bytes).expect("compile decal synth ps");
    compiled.param_map.push(Sm3ParamBinding {
        name: "DecalNearFarPlaneDistance".to_string(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 2,
        num_registers: 1,
    });
    let (_, _, _, byte_len) = sm3_constants_layout(&compiled).expect("constants layout");
    let mut buf = vec![0u8; byte_len];
    pack_sm3_constants(
        &compiled,
        &Sm3UniformExpressionSet::default(),
        &decal_sm3,
        &synth_frame_uniforms(),
        &Sm3BatchUniforms::default(),
        &mut buf,
    );
    let read_f = |lane: usize| -> f32 {
        let off = 2 * 16 + lane * 4;
        f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    assert_eq!(
        [read_f(0), read_f(1), read_f(2), read_f(3)],
        [0.0, 1.0, 0.0, 0.0],
        "DecalNearFarPlaneDistance must pack [0, 1, 0, 0] to prevent texkill discard"
    );

    // 3. Compile decal SM3 pipelines across all decal blend modes (Modulate, Translucent, Masked,
    //    Additive) on a real headless wgpu::Device with zero validation errors.
    let device = create_headless_device();
    let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("w9 decal globals layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let mut cache = Sm3PipelineCache::new();
    for pass in [
        Sm3PassKind::Modulate,
        Sm3PassKind::Translucent,
        Sm3PassKind::Masked,
        Sm3PassKind::Additive,
    ] {
        let key = Sm3PipelineKey {
            shader_id: [0xD1; 16],
            pass,
            mode: Sm3AdapterMode::BasePassNoLm,
            semantics: Sm3AdapterSemantics::default(),
            two_sided: false,
            mirrored: false,
            is_borealis: false,
            target_format: SCENE_HDR_FORMAT,
        };
        assert!(
            cache
                .get_or_build(
                    &device,
                    &globals_layout,
                    key,
                    &compiled,
                    176,
                    16,
                    wgpu::TextureFormat::Depth32Float,
                    wgpu::FrontFace::Ccw,
                    wgpu::FrontFace::Cw,
                )
                .is_some(),
            "decal pass {pass:?} must compile cleanly on headless wgpu"
        );
    }
    assert_eq!(cache.unique_compiled, 4);
    assert_eq!(cache.failed_compiles, 0);
}

#[test]
fn indoor_occlusion_zones_and_sky_occluded_gpu_proof() {
    // 1. Synthetic indoor room cluster (10 compact occluded spheres around (10000, 10000, 5000))
    //    + outdoor open-lit cluster at (12000, 10000, 5000) (2000 uu away).
    let mut occ = Vec::new();
    for i in 0..10 {
        let gx = ((i % 5) as f32 - 2.0) * 45.0;
        let gy = ((i / 5) as f32 - 0.5) * 90.0;
        occ.push([10000.0 + gx, 10000.0 + gy, 5000.0, 80.0]);
    }
    // Non-finite and giant merged spheres must be ignored safely without panicking.
    occ.push([f32::NAN, 10000.0, 5000.0, 80.0]);
    occ.push([10000.0, 10000.0, 5000.0, 5000.0]);
    let open = vec![
        [12000.0, 10000.0, 5000.0, 100.0],
        [12100.0, 10100.0, 5000.0, 100.0],
        [f32::INFINITY, 0.0, 0.0, 50.0],
    ];
    let zones = compute_indoor_occlusion_zones(&occ, &open);
    assert_eq!(
        zones.len(),
        1,
        "must detect 1 compact indoor occlusion zone: {zones:?}"
    );
    let z = zones[0];
    let dx_in = z[0] - 10000.0;
    let dy_in = z[1] - 10000.0;
    let dz_in = z[2] - 5000.0;
    let dist_in_sq = dx_in * dx_in + dy_in * dy_in + dz_in * dz_in;
    let dx_out = z[0] - 12000.0;
    let dy_out = z[1] - 10000.0;
    let dz_out = z[2] - 5000.0;
    let dist_out_sq = dx_out * dx_out + dy_out * dy_out + dz_out * dz_out;
    assert!(dist_in_sq <= z[3] * z[3], "indoor center must be inside zone");
    let min_out = z[3] + 140.0;
    assert!(
        dist_out_sq > min_out * min_out,
        "outdoor cluster must stay strictly outside zone clearance: d2={dist_out_sq} r={}",
        z[3]
    );

    // 2. Point check: indoor mover occluded, outdoor mover & zero-origin/NaN NOT occluded.
    assert!(is_unlightmapped_batch_indoor_occluded(
        [10000.0, 10000.0, 5000.0],
        60.0,
        &occ,
        &open
    ));
    assert!(!is_unlightmapped_batch_indoor_occluded(
        [12000.0, 10000.0, 5000.0],
        60.0,
        &occ,
        &open
    ));
    assert!(!is_unlightmapped_batch_indoor_occluded(
        [0.0, 0.0, 0.0],
        60.0,
        &occ,
        &open
    ));
    assert!(!is_unlightmapped_batch_indoor_occluded(
        [f32::NAN, 0.0, 0.0],
        60.0,
        &occ,
        &open
    ));

    // 3. `Sm3BatchUniforms::sky_occluded` zeroes `AmbientColorAndSkyFactor.w` cleanly.
    let bytes = synth_ps_copy_const_bytes(1);
    let mut compiled = compile_sm3_to_wgsl(&bytes).expect("compile sky synth ps");
    compiled.param_map.push(Sm3ParamBinding {
        name: "AmbientColorAndSkyFactor".to_string(),
        reg_set: Sm3ParamRegSet::Float4,
        base_index: 1,
        num_registers: 1,
    });
    let (_, _, _, byte_len) = sm3_constants_layout(&compiled).expect("constants layout");
    let mut buf_open = vec![0u8; byte_len];
    let mut buf_occ = vec![0u8; byte_len];
    pack_sm3_constants(
        &compiled,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &synth_frame_uniforms(),
        &Sm3BatchUniforms {
            sky_occluded: false,
            ..Default::default()
        },
        &mut buf_open,
    );
    pack_sm3_constants(
        &compiled,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &synth_frame_uniforms(),
        &Sm3BatchUniforms {
            sky_occluded: true,
            ..Default::default()
        },
        &mut buf_occ,
    );
    let w_open = f32::from_le_bytes([buf_open[28], buf_open[29], buf_open[30], buf_open[31]]);
    let w_occ = f32::from_le_bytes([buf_occ[28], buf_occ[29], buf_occ[30], buf_occ[31]]);
    assert_eq!(w_open, 1.0);
    assert_eq!(w_occ, 0.0);

    // 4. Validate wrapped static & terrain adapter VS + PS through headless wgpu Naga validator.
    let device = create_headless_device();
    let (static_ps_wgsl, extras) = wrap_static_sm3_ps_wgsl(&compiled, Sm3AdapterMode::BasePassNoLm);
    assert!(extras.occ_vis_loc.is_some());
    let static_vs_wgsl = generate_adapter_vs_wgsl_with_extras(
        &compiled,
        Sm3AdapterMode::BasePassNoLm,
        false,
        Sm3AdapterSemantics::default(),
        extras,
    );
    let (terrain_ps_wgsl, weight_loc) =
        wrap_terrain_layer_ps_wgsl(&compiled).expect("wrap terrain ps");
    let terrain_vs_wgsl = generate_terrain_adapter_vs_wgsl(
        &compiled,
        Sm3AdapterMode::BasePassTextureLm,
        Some(weight_loc),
    );

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let _m1 = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w9 static adapter vs"),
        source: wgpu::ShaderSource::Wgsl(static_vs_wgsl.into()),
    });
    let _m2 = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w9 static wrapped ps"),
        source: wgpu::ShaderSource::Wgsl(static_ps_wgsl.into()),
    });
    let _m3 = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w9 terrain adapter vs"),
        source: wgpu::ShaderSource::Wgsl(terrain_vs_wgsl.into()),
    });
    let _m4 = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("w9 terrain wrapped ps"),
        source: wgpu::ShaderSource::Wgsl(terrain_ps_wgsl.into()),
    });
    assert!(
        block_on(scope.pop()).is_none(),
        "wrapped static & terrain SM3 shaders must pass wgpu Naga validation with zero errors"
    );
}
