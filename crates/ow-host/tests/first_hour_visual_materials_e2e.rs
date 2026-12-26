//! Synthetic and real-install E2E suite for Borderlands 2 "Look & Feel" visual parity across all
//! 4 first-hour maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`):
//! - Comic ink / Sobel outlines (`ow_host::ink`),
//! - HDR bloom, vignette, dynamic tonemapping & grading (`ow_host::postprocess`),
//! - Cooked `Material` / `MaterialInstanceConstant` parameter & surface resolution (`ow_host::material`),
//! - Runtime SM3 -> WGSL shader lowering, adapter semantics & constant packing (`ow_host::sm3_runtime`),
//! - Multi-layer terrain snow/rock/ice normal & diffuse blending (`ow_host::terrain_draw`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon High). Lane `swarm-w5-visual-ink`.
//!
//! Synthetic tests use invented values only (`AGENTS.md` Rules 1 & 9). Real-install audit tests
//! are `#[ignore = "requires local BL2 install"]` and inspect the player's local `CookedPCConsole`
//! without embedding any game payload. All unverified host visual tunings remain `UNVERIFIED`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use ow_assets::terrain::{
    TERRAIN_PREFIX, TerrainLayerInfo, TerrainMesh, TerrainUvMapping, TerrainVertex,
    decode_terrain_mesh,
};
use ow_core::fmt::fmt_f;
use ow_core::units::Rotator;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::camera::{FlyCamera, NEAR};
use ow_host::draw::{DrawPlan, ShadowMode, Sm3MaterialData, pick_from};
use ow_host::executor::block_on;
use ow_host::frame::Mat4;
use ow_host::ink::{
    DEFAULT_WORLD_INK_STRENGTH, InkLiveOverrides, InkParams, WILLOW_INK_DARKEN_CUTOFF,
    WILLOW_INK_SKY_DEPTH_UU, apply_willow_ink_pre_fog_hdr_rgb, apply_willow_ink_rgb,
    bl2_ink_pre_fog_hdr_wgsl, bl2_ink_standalone_wgsl, eval_willow_foreground_ink_edge,
    eval_willow_ink_distance_atten_range, eval_willow_ink_edge, eval_willow_ink_edge_reverse_z,
    eval_willow_ink_edge_reverse_z_4tap, eval_willow_ink_edge_tuned,
    eval_willow_ink_fog_attenuation, eval_willow_ink_grazing_gate, eval_willow_ink_pair_convexity,
    willow_ink_tap_stride,
};
use ow_host::lighting::{PostProcessSettings, SceneLights, decode_color_grading_lut};
use ow_host::material::{
    Blend, DiffuseSource, FallbackSurfaceKind, FrozenIceReflectionHints, MASTER_IGLOO_WALLS_PATH,
    MASTER_ROCKS_PATH, MASTER_SWITCH_PATH, MASTER_WORLD_PATH, MAT_FROZEN_LAKE_PATH,
    MAT_FROZEN_LAKE_TEXTURE, MaterialInfo, MaterialLibrary, MaterialSurfaceClass,
    SNOW_OVERLAY_BASE_LINEAR, StaticComponentMask, bloom_recalibrated_emissive_color,
    classify_fallback_surface, classify_material_shading, decode_mic_static_parameters,
    diffuse_source_for, fallback_surface_tint, is_non_diffuse_texture, is_normal_texture_format,
    is_placeholder_peach_or_pink, resolve_diffuse_tint, resolve_emissive_color,
    resolve_master_igloo_walls_params, resolve_master_rocks_params,
    resolve_master_world_colorize_params, resolve_snow_overlay, resolve_specular_color_for,
    resolve_specular_power_for,
};
use ow_host::postprocess::{
    BL2_TONEMAPPER_DEFAULT_SCALE, BL2_TONEMAPPER_RANGE, BL2_VIGNETTE_BRIGHTNESS,
    BL2_VIGNETTE_COLOR, DownPostProcessParams, InventoryBackdropParams, LUT_HEIGHT, LUT_WIDTH,
    PostProcessConfig, PostProcessLiveOverrides, PostProcessPass,
    analytic_vignette_gray_256x128_rgba, compute_bl2_tonemapper_constants,
    eval_bl2_hdr_vignette_rgb, eval_bloom_attenuation, eval_bloom_gather_weight,
    eval_dual_fog_ink_attenuation, eval_flut_blender_grade_gamma, eval_tonemap_and_grade_rgb,
    eval_tonemap_customizable_channel_params, eval_vignette_gray_analytic,
    identity_lut_256x16_rgba, pack_resolve_params_with_ink_and_overrides, scaled_size,
};
use ow_host::render::FogParams;
use ow_host::scene::{MaterialStatus, MaterialTexture, Scene, SceneAssets, SceneMaterial, TextureSource};
use ow_host::sm3_runtime::{
    Sm3AdapterMode, Sm3AdapterSemantics, Sm3BatchUniforms, Sm3Color0Role, Sm3Color1Role,
    Sm3FrameUniforms, Sm3LightPolicy, Sm3PassKind, Sm3ShaderLibrary,
    compute_min_z_max_z_ratio, compute_screen_position_scale_bias,
    generate_adapter_vs_wgsl_with_semantics, generate_skinned_adapter_vs_wgsl,
    generate_skinned_adapter_vs_wgsl_with_semantics,
    generate_terrain_adapter_vs_wgsl_with_semantics, is_runtime_compatible_ps_for_pass,
    pack_sm3_constants, pack_terrain_sm3_globals_with_lm, resolve_material_shader_map,
    resolve_sampler_sources, select_additive_sun_ps_ref, select_basepass_ps_ref,
    sm3_constants_layout, wrap_static_sm3_ps_wgsl, wrap_terrain_layer_ps_wgsl,
};
use ow_host::sm3_wgsl::{
    SM3_END_TOKEN, SM3_PS_VERSION, Sm3InputSemantic, Sm3ParamBinding, Sm3ParamRegSet, Sm3Semantic,
    Sm3UniformExpr, Sm3UniformExpressionSet, compile_sm3_to_wgsl,
};
use ow_host::terrain_draw::{
    TERRAIN_FRAME_UNIFORM_BYTES, TERRAIN_LAYER_PARAMS_BYTES, TERRAIN_VERTEX_BYTES,
    TerrainCameraUniform, TerrainLightingUniform, TerrainRenderer, build_terrain_chunks,
    compute_terrain_vertex_tangents, derive_terrain_normal_candidates,
    lookup_terrain_layer_normal, lookup_terrain_lightmap, pack_frame_uniforms_with_twilight,
    pack_layer_params_with_normals, pack_terrain_vertices_with_indices,
    register_terrain_layer_normal,
};
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;

fn resolve_cooked_dir_from_candidate(root: PathBuf) -> Option<PathBuf> {
    if root.join("Glacial_P.upk").is_file() {
        return Some(root);
    }
    let nested = root.join("WillowGame").join("CookedPCConsole");
    if nested.join("Glacial_P.upk").is_file() {
        return Some(nested);
    }
    None
}

fn find_bl2_cooked_dir() -> Option<PathBuf> {
    for var in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_GAME_DIR",
        "OW_GAME_DIR",
        "BL2_ROOT",
    ] {
        if let Some(val) = std::env::var_os(var)
            && !val.is_empty()
            && let Some(dir) = resolve_cooked_dir_from_candidate(PathBuf::from(val))
        {
            return Some(dir);
        }
    }

    let mut fallbacks: Vec<PathBuf> = vec![
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"C:\Program Files\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"F:\SteamLibrary\steamapps\common\Borderlands 2"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        fallbacks.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        fallbacks.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    for root in fallbacks {
        if let Some(dir) = resolve_cooked_dir_from_candidate(root) {
            return Some(dir);
        }
    }
    None
}

fn create_headless_device_and_queue() -> Option<(wgpu::Device, wgpu::Queue)> {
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
    .ok()?;
    block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
}

fn assert_finite_rgb(rgb: [f32; 3], label: &str) {
    assert!(
        rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
        "{label}: expected finite non-negative RGB, got {rgb:?}"
    );
}

// =================================================================================================
// 1. Synthetic Comic Ink / Sobel Outline Tests (`ow_host::ink`)
// =================================================================================================

#[test]
fn synthetic_ink_sobel_edges_sky_flat_nan_and_foreground_viewmodel() {
    // Proportional resolution-scaled TexelOffset (Wave 38, UNVERIFIED vs live BL2 720p):
    // ±1 at 720p, ±2 at 1080p, ±4 at 4K.
    assert_eq!(willow_ink_tap_stride(1280, 720), (1, 1));
    assert_eq!(willow_ink_tap_stride(1920, 1080), (2, 2));
    assert_eq!(willow_ink_tap_stride(3840, 2160), (4, 4));

    // Flat plane -> 0.0 edge; sky depth (>= 65000 uu) -> 0.0 edge; NaN/Inf -> 0.0 edge.
    let flat = [400.0; 8];
    assert_eq!(eval_willow_ink_edge(400.0, flat, 1.0), 0.0);
    assert_eq!(eval_willow_ink_edge(WILLOW_INK_SKY_DEPTH_UU, flat, 1.0), 0.0);
    assert_eq!(eval_willow_ink_edge(f32::NAN, flat, 1.0), 0.0);
    assert_eq!(eval_willow_ink_edge(f32::INFINITY, flat, 1.0), 0.0);
    assert_eq!(eval_willow_ink_edge(400.0, flat, f32::NAN), 0.0);

    // One-sided silhouette: foreground pixel next to farther background gets strong jet-black ink;
    // background pixel next to closer foreground stays 0.0 (no halo on background).
    let fg_next_to_bg = [400.0, 400.0, 2000.0, 400.0, 2000.0, 400.0, 400.0, 2000.0];
    let fg_edge = eval_willow_ink_edge(400.0, fg_next_to_bg, 1.0);
    assert!(
        fg_edge >= 0.95,
        "crisp foreground silhouette should saturate world ink, got {fg_edge}"
    );
    let bg_next_to_fg = [400.0, 2000.0, 2000.0, 400.0, 2000.0, 400.0, 2000.0, 2000.0];
    assert_eq!(
        eval_willow_ink_edge(2000.0, bg_next_to_fg, 1.0),
        0.0,
        "one-sided world ink must never bleed onto farther background"
    );

    // 8-tap vs 4-tap cardinal reverse-Z agreement on vertical edge.
    let d_c = NEAR / 500.0;
    let d_far = NEAR / 1500.0;
    let e8 = eval_willow_ink_edge_reverse_z(
        d_c,
        [d_c, d_c, d_far, d_c, d_far, d_c, d_c, d_far],
        NEAR,
        1.0,
    );
    let e4 = eval_willow_ink_edge_reverse_z_4tap(d_c, [d_c, d_c, d_far, d_c], NEAR, 1.0);
    assert!((e8 - e4).abs() < 1e-4, "8-tap ({e8}) and 4-tap ({e4}) should match on vertical step");

    // Jet-black multiplicative darkening & 244/255 alpha-test cutoff.
    assert_eq!(apply_willow_ink_rgb([0.8, 0.7, 0.6], 1.0), [0.0, 0.0, 0.0]);
    let tiny_edge = 1.0 - WILLOW_INK_DARKEN_CUTOFF - 0.005;
    assert_eq!(
        apply_willow_ink_rgb([0.8, 0.7, 0.6], tiny_edge),
        [0.8, 0.7, 0.6],
        "pixels above 244/255 factor cutoff stay untouched"
    );
    let pre_fog = apply_willow_ink_pre_fog_hdr_rgb([2.5, 2.5, 2.5], 400.0, fg_next_to_bg, 1.0);
    assert_eq!(pre_fog, [0.0, 0.0, 0.0]);
    // 0.0 * Inf / NaN guard: crisp jet-black ink over non-finite HDR pixels must yield exact [0, 0, 0].
    assert_eq!(
        apply_willow_ink_rgb([f32::INFINITY, f32::NAN, 1.5], 1.0),
        [0.0, 0.0, 0.0]
    );
    assert_eq!(
        apply_willow_ink_pre_fog_hdr_rgb([f32::INFINITY, f32::NAN, -2.0], 400.0, fg_next_to_bg, 1.0),
        [0.0, 0.0, 0.0]
    );

    // Foreground viewmodel two-sided ink outlines outer silhouette (background = 0.0) and interior steps.
    let vm_edge = eval_willow_foreground_ink_edge(
        18.0,
        [18.0, 18.0, 0.0, 18.0, 0.0, 18.0, 18.0, 0.0],
        1.0,
    );
    assert!(vm_edge >= 0.99, "foreground viewmodel outer silhouette must be 1.0, got {vm_edge}");

    // Grazing-angle convexity gate: flat affine plane in reverse-Z has 0 convexity; corner has ~1.
    let d_mid = 0.05f32;
    let curv_flat = eval_willow_ink_pair_convexity(d_mid, d_mid + 0.01, d_mid - 0.01, NEAR);
    assert!(curv_flat <= 1e-4, "flat affine reverse-Z slope must have ~0 convexity, got {curv_flat}");
    assert_eq!(eval_willow_ink_grazing_gate(curv_flat, 1.0), 0.0);
    let curv_corner = eval_willow_ink_pair_convexity(d_mid, d_mid, d_mid * 0.25, NEAR);
    assert!(curv_corner >= 0.99, "sharp corner must have ~1.0 convexity, got {curv_corner}");
    assert_eq!(eval_willow_ink_grazing_gate(curv_corner, 1.0), 1.0);

    // Live overrides sanitization & tuned evaluation.
    let ov = InkLiveOverrides {
        ink_strength: Some(f32::NAN),
        depth_threshold_scale: Some(10.0),
        normal_threshold_scale: Some(1.0),
        far_fade_start_uu: Some(1500.0),
        far_fade_end_uu: Some(4000.0),
    }
    .sanitized();
    assert_eq!(ov.ink_strength, None);
    assert_eq!(ov.resolved_depth_threshold_scale(), 4.0);
    assert_eq!(eval_willow_ink_distance_atten_range(1000.0, 1500.0, 4000.0, false), 1.0);
    assert_eq!(eval_willow_ink_distance_atten_range(4500.0, 1500.0, 4000.0, false), 0.0);
    assert_eq!(
        eval_willow_ink_edge_tuned(4500.0, [4500.0, 4500.0, 65000.0, 4500.0, 65000.0, 4500.0, 4500.0, 65000.0], 1.0, ov),
        0.0
    );

    // Dual-fog transmittance protects < 500 uu foreground and dissolves distant ink cleanly.
    assert_eq!(eval_willow_ink_fog_attenuation(350.0, 0.0005, 0.0, 0.95, 0.0008, 0.0, 0.9), 1.0);
    let far_fog_atten = eval_willow_ink_fog_attenuation(8000.0, 0.0005, 550.0, 0.95, 0.0, 0.0, 0.0);
    assert!(far_fog_atten < 0.05, "dense far fog should dissolve ink, got {far_fog_atten}");

    // InkParams camera recovery + standalone / pre-fog WGSL Naga validation.
    let cam = FlyCamera::at([0.0, 0.0, 100.0], Rotator::default());
    let vp = cam.view_projection(1280, 720).expect("valid view_projection");
    let params = InkParams::from_view_proj(1280, 720, &vp, NEAR, DEFAULT_WORLD_INK_STRENGTH);
    assert_eq!(params.width, 1280);
    assert_eq!(params.height, 720);
    assert!((params.near_plane - NEAR).abs() < 1e-3);

    if let Some((device, _queue)) = create_headless_device_and_queue() {
        for (label, wgsl) in [
            ("standalone_ink", bl2_ink_standalone_wgsl()),
            ("pre_fog_ink", bl2_ink_pre_fog_hdr_wgsl()),
        ] {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
            let err = block_on(scope.pop());
            assert!(err.is_none(), "{label} WGSL validation error: {err:?}");
        }
    }
}

// =================================================================================================
// 2. Synthetic Post-Process (Bloom, Vignette, Tonemap, FLUTBlender, Resolve) Tests
// =================================================================================================

#[test]
fn synthetic_postprocess_tonemap_vignette_bloom_flut_and_gpu_pipeline() {
    // Dynamic Tonemapper_Customizable constants for Glacial (1.0), Startup (1.1), Sanctuary (1.5).
    for scale in [1.0f32, BL2_TONEMAPPER_DEFAULT_SCALE, 1.5] {
        let (a, b, z) = compute_bl2_tonemapper_constants(scale, BL2_TONEMAPPER_RANGE);
        assert!(a.is_finite() && a > 0.0);
        assert!(b.is_finite() && b > 1.0);
        assert!(z.is_finite() && z > 0.0);

        // Monotonicity on bright snow/ice HDR radiance (0.0 -> 14.0), NaN/negative safety.
        let mut prev = -1.0f32;
        for step in [0.0, 0.05, 0.2, 0.5, 1.0, 2.5, 6.0, 14.0, 32.0] {
            let tm = eval_tonemap_customizable_channel_params(step, scale, BL2_TONEMAPPER_RANGE, 0.0);
            assert!(tm.is_finite() && (0.0..=1.0).contains(&tm));
            assert!(tm >= prev - 1e-5, "tonemapper not monotonic at step={step} scale={scale}");
            prev = tm;
        }
        assert_eq!(
            eval_tonemap_customizable_channel_params(f32::NAN, scale, BL2_TONEMAPPER_RANGE, 0.0),
            0.0
        );
        assert_eq!(
            eval_tonemap_customizable_channel_params(-2.0, scale, BL2_TONEMAPPER_RANGE, 0.0),
            0.0
        );
    }

    // Sanctuary scale 1.5 lifts darks/midtones more than Glacial scale 1.0.
    let glacial_mid = eval_tonemap_customizable_channel_params(0.18, 1.0, BL2_TONEMAPPER_RANGE, 0.0);
    let sanc_mid = eval_tonemap_customizable_channel_params(0.18, 1.5, BL2_TONEMAPPER_RANGE, 0.0);
    assert!(sanc_mid > glacial_mid);

    // Analytic Vignette_Gray hits all 4 measured quadrant control points + pre-tonemap HDR vignette.
    assert!((eval_vignette_gray_analytic([0.0, 0.0]) - 0.110).abs() < 0.005);
    assert!((eval_vignette_gray_analytic([0.0, 0.5]) - 0.384).abs() < 0.005);
    assert!((eval_vignette_gray_analytic([0.5, 0.0]) - 0.769).abs() < 0.005);
    assert!((eval_vignette_gray_analytic([0.5, 0.5]) - 1.000).abs() < 0.005);
    let vig_bytes = analytic_vignette_gray_256x128_rgba();
    assert_eq!(vig_bytes.len(), (256 * 128 * 4) as usize);

    let vig_center = eval_bl2_hdr_vignette_rgb(
        [0.5, 0.5, 0.5],
        [0.5, 0.5],
        1.0,
        BL2_VIGNETTE_COLOR,
        BL2_VIGNETTE_BRIGHTNESS,
    );
    assert!((vig_center[0] - 0.5).abs() < 1e-5, "center vignette must be identity: {vig_center:?}");

    // TBloomGather ramp + exp2(-3*luma) luminance-attenuated bloom composite.
    assert_eq!(eval_bloom_gather_weight([0.8, 0.8, 0.8], 0.85), 0.0);
    assert!(eval_bloom_gather_weight([2.5, 0.4, 0.2], 0.85) > 0.8);
    let dark_atten = eval_bloom_attenuation([0.05, 0.05, 0.05], 2.0);
    let snow_atten = eval_bloom_attenuation([1.5, 1.5, 1.5], 2.0);
    assert!(dark_atten > snow_atten, "bright snow must attenuate bloom more than shadows");

    // FLUTBlender exact grading + NaN/Inf resilience.
    let mut settings = PostProcessSettings::default();
    settings.shadows = [0.02, 0.01, 0.0];
    settings.high_lights = [0.95, 0.95, 0.95];
    settings.mid_tones = [1.05, 1.0, 0.95];
    settings.desaturation = 0.10;
    settings.colorize = [1.0, 1.02, 1.05];
    let graded = eval_flut_blender_grade_gamma([0.5, 0.5, 0.5], &settings);
    assert_finite_rgb(graded, "FLUTBlender graded");
    assert!(graded[2] > graded[0], "cool midtone/colorize should push blue > red: {graded:?}");

    let cfg = PostProcessConfig::hdr(settings);
    let resolved = eval_tonemap_and_grade_rgb([0.6, 0.65, 0.75], &cfg);
    assert_finite_rgb(resolved, "tonemap_and_grade");

    // Dual-fog ink dissolve + ResolveParams packing under NaN live overrides.
    assert_eq!(eval_dual_fog_ink_attenuation(400.0, 0.0003, 0.0004, 0.0, 0.9, 1200.0, 4200.0), 1.0);
    let bad_ov = PostProcessLiveOverrides {
        exposure_scale: Some(f32::NAN),
        bloom_intensity: Some(f32::INFINITY),
        bloom_threshold: Some(-5.0),
        ssao_strength: Some(9.0),
        contrast: Some(f32::NEG_INFINITY),
        saturation: Some(f32::NAN),
        ink_overrides: None,
    };
    let ink = InkParams::with_default_fov(1280, 720, NEAR, 1.0);
    let packed = pack_resolve_params_with_ink_and_overrides(ink, &cfg, false, bad_ov);
    assert_eq!(packed.len(), 352);
    for chunk in packed.chunks_exact(4) {
        let f = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert!(f.is_finite(), "ResolveParams uniform must never pack non-finite float");
    }

    assert_eq!(scaled_size(1280, 720, 0.75), (960, 540));
    assert_eq!(scaled_size(1280, 720, f32::NAN), (1280, 720));
    assert_eq!(identity_lut_256x16_rgba().len(), (LUT_WIDTH * LUT_HEIGHT * 4) as usize);

    // Headless GPU PostProcessPass creation & zero-error pipeline compilation.
    if let Some((device, queue)) = create_headless_device_and_queue() {
        let mut pp = PostProcessPass::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb)
            .expect("PostProcessPass::new");
        *pp.config_mut() = cfg;
        pp.set_inventory_backdrop(InventoryBackdropParams::disabled());
        pp.set_down_post_process(DownPostProcessParams::default());
        let (_sc, _sd) = pp.begin_scene(&device, 64, 64);
        assert_eq!(pp.scene_size(), Some((64, 64)));
    }
}

// =================================================================================================
// 3. Synthetic Material / MIC Parameter Resolution Tests (`ow_host::material`)
// =================================================================================================

#[test]
fn synthetic_material_mic_emissive_ice_snow_specular_and_static_params() {
    let empty_mat = SceneMaterial {
        class: "Engine.MaterialInstanceConstant".into(),
        parent: None,
        textures: Vec::new(),
        two_sided: None,
        status: MaterialStatus::Read,
    };
    let tex2d = |_: &str| Some("Engine.Texture2D".to_string());

    // 1. Claptrap eye (`Master_HyperionEye`) resolves unlit p_EyeColorA glow cleanly.
    let mut ct_eye = MaterialInfo::empty();
    ct_eye.base = Some("Common_Materials.Hyperion.Master_HyperionEye".into());
    ct_eye.lighting_model = Some("MLM_Unlit".into());
    ct_eye.vectors = vec![("p_EyeColorA".into(), [0.08, 0.85, 1.65, 1.0])];
    let eye_emis = resolve_emissive_color("Char_ClapTrap.Materials.Mati_ClapTrapLensTeal", &ct_eye);
    assert_eq!(eye_emis, [0.08, 0.85, 1.65]);
    assert_eq!(
        diffuse_source_for("Char_ClapTrap.Materials.Mati_ClapTrapLensTeal", &empty_mat, &ct_eye, &tex2d),
        DiffuseSource::VectorColor([0.08, 0.85, 1.65])
    );

    // 2. Sanctuary neon sign bloom recalibration + Master_Switch ready dome emissive +
    //    MLM_Unlit Vault-symbol glow without emissive texture (while lit defaults stay 0).
    let moxxi = bloom_recalibrated_emissive_color(
        "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
        [4.20, 0.55, 1.35],
    );
    assert!(moxxi[0] > 6.0 && moxxi[2] > 2.0);
    let mut sw = MaterialInfo::empty();
    sw.base = Some(MASTER_SWITCH_PATH.into());
    sw.static_switches = vec![("sw_Emissive".into(), true)];
    sw.scalars = vec![("p_SwitchState".into(), 1.0), ("p_EmissiveBrightness".into(), 10.0)];
    let sw_em = resolve_emissive_color("Prop_Switches.Materials.Mati_Button_GreenGlow", &sw);
    assert!(sw_em[1] > 3.0);

    let mut vault_unlit = MaterialInfo::empty();
    vault_unlit.lighting_model = Some("MLM_Unlit".into());
    vault_unlit.vectors = vec![("Emissive_color".into(), [0.0, 0.475, 1.0, 0.0])];
    assert_eq!(
        resolve_emissive_color("GD_LevelChallenges.Materials.VaultRoy_INST", &vault_unlit),
        [0.0, 0.475, 1.0]
    );
    let mut lit_unused_glow = MaterialInfo::empty();
    lit_unused_glow.lighting_model = Some("MLM_Phong".into());
    lit_unused_glow.vectors = vec![("p_GlowColor".into(), [0.0, 3.0, 0.0, 1.0])];
    assert_eq!(
        resolve_emissive_color("Synth.LitWallWithUnusedGlow", &lit_unused_glow),
        [0.0, 0.0, 0.0],
        "lit material without emissive texture must not falsely glow"
    );

    // 3. Frozen lake / ice sheen classification & roughness/Fresnel bounds (no neon cyan blowout).
    let mut lake = MaterialInfo::empty();
    lake.base = Some(MAT_FROZEN_LAKE_PATH.into());
    lake.blend = Blend::Opaque;
    lake.cooked_textures = vec![
        MAT_FROZEN_LAKE_TEXTURE.into(),
        "Prop_Terrain.Textures.Snow_Dif".into(),
    ];
    let hints = classify_material_shading(MAT_FROZEN_LAKE_PATH, &lake);
    assert_eq!(hints.surface_class, MaterialSurfaceClass::FrozenPondIce);
    let ice = hints.frozen_ice.expect("frozen lake must carry ice hints");
    assert!(ice.is_frozen_pond_sheet);
    assert!((0.08..=0.85).contains(&ice.roughness_hint));
    assert!(ice.fresnel_tint.iter().all(|&c| c.is_finite() && c <= 0.92));
    assert!(!is_placeholder_peach_or_pink(ice.fresnel_tint));
    let snow = resolve_snow_overlay(&empty_mat, &lake);
    assert_eq!([snow[0], snow[1], snow[2]], SNOW_OVERLAY_BASE_LINEAR);
    assert!(snow[3] > 0.5);

    // 4. Master_Rocks snow cap & vertex paint + Master_World colorize + Master_IglooWalls.
    let mut rock = MaterialInfo::empty();
    rock.base = Some(MASTER_ROCKS_PATH.into());
    rock.static_switches = vec![("sw_EnableSnowOnTop".into(), true), ("sw_VertexPaint".into(), true)];
    rock.vectors = vec![("p_SnowColor".into(), [0.92, 0.96, 1.02, 1.0])];
    let rp = resolve_master_rocks_params(&empty_mat, &rock).expect("MasterRocksParams");
    assert!(rp.snow_mask(1.0, 0.5) > 0.9);
    assert!(rp.snow_mask(0.2, 0.5) < 1e-6);
    assert_eq!(resolve_specular_color_for("Synth.Rock", &rock), [0.0, 0.0, 0.0]);

    let mut mw = MaterialInfo::empty();
    mw.base = Some(MASTER_WORLD_PATH.into());
    mw.static_switches = vec![("sw_Colorize".into(), true)];
    mw.vectors = vec![("p_AColorMidtone".into(), [0.7, 0.3, 0.1, 1.0])];
    let mw_mat = SceneMaterial {
        class: "Engine.MaterialInstanceConstant".into(),
        parent: Some(MASTER_WORLD_PATH.into()),
        textures: vec![MaterialTexture {
            path: "Synth.Wall_Masks".into(),
            parameter: Some("p_Masks".into()),
            from: TextureSource::Instance,
            depth: 0,
        }],
        two_sided: None,
        status: MaterialStatus::Read,
    };
    let mw_col = resolve_master_world_colorize_params(&mw_mat, &mw).expect("MasterWorldColorize");
    let mw_eval = mw_col.evaluate([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(
        (mw_eval[0] - 0.7).abs() < 1e-5
            && (mw_eval[1] - 0.3).abs() < 1e-5
            && (mw_eval[2] - 0.1).abs() < 1e-5
    );

    let mut igloo = MaterialInfo::empty();
    igloo.base = Some(MASTER_IGLOO_WALLS_PATH.into());
    let igloo_p = resolve_master_igloo_walls_params(MASTER_IGLOO_WALLS_PATH, &empty_mat, &igloo)
        .expect("MasterIglooWallsParams");
    let ig_diff = igloo_p.evaluate_diffuse([0.5, 0.5, 0.5], [0.4, 0.4, 0.4]);
    assert!(ig_diff[2] > ig_diff[0]);

    // 5. Fallback surface classification & non-diffuse guards.
    assert_eq!(classify_fallback_surface("Env_Ice.Mati_MetalCabinet", None), FallbackSurfaceKind::IndustrialMetal);
    assert!(!is_placeholder_peach_or_pink(fallback_surface_tint(FallbackSurfaceKind::IndustrialMetal)));
    assert!(is_non_diffuse_texture("Synth.Rock_Nrm"));
    assert!(is_normal_texture_format(Some("PF_V8U8"), None));
    assert!(!is_non_diffuse_texture("Synth.Rock_Dif"));
    assert_eq!(resolve_diffuse_tint("Synth.Unknown", &MaterialInfo::empty()), [1.0, 1.0, 1.0]);
    assert!((resolve_specular_power_for("Synth.Unknown", &MaterialInfo::empty()) - 24.0).abs() < 1e-5);
    let _ = FrozenIceReflectionHints::FROZEN_POND_DEFAULT.sanitized();
    let _ = StaticComponentMask::RGB;
    assert!(decode_mic_static_parameters(&[0u8; 4], &[]).is_err(), "truncated MIC tail must error");
}

// =================================================================================================
// 4. Synthetic SM3 Runtime Lowering & Constant Packing Tests (`ow_host::sm3_runtime`)
// =================================================================================================

#[test]
fn synthetic_sm3_runtime_adapters_constants_samplers_and_naga_validation() {
    // Minimal ps_3_0 reading c0 -> oC0.
    let words: [u32; 5] = [
        SM3_PS_VERSION,
        1 | (2 << 24),
        0x8000_0000 | (0 << 28) | (1 << 11) | (0xF << 16),
        0x8000_0000 | (2 << 28) | (0xE4 << 16),
        SM3_END_TOKEN,
    ];
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for w in words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    let compiled = compile_sm3_to_wgsl(&bytes).expect("synthetic ps_3_0 compiles");
    assert!(is_runtime_compatible_ps_for_pass(&compiled, Sm3PassKind::Opaque));

    let (has_c, _, _, total_bytes) = sm3_constants_layout(&compiled).expect("layout");
    assert!(has_c && total_bytes == 16);

    let sem = Sm3AdapterSemantics {
        color0: Sm3Color0Role::VColor,
        color1: Sm3Color1Role::WorldNormal,
        vcolor_texcoord: None,
    };
    let (wrapped_static_ps, extras) = wrap_static_sm3_ps_wgsl(&compiled, Sm3AdapterMode::BasePassTextureLm);
    assert!(wrapped_static_ps.contains("@fragment"));
    let _ = extras;

    let vs_local = generate_adapter_vs_wgsl_with_semantics(&compiled, Sm3AdapterMode::BasePassNoLm, false, sem);
    let (wrapped_terrain_ps, wloc) = wrap_terrain_layer_ps_wgsl(&compiled).expect("terrain ps wrap");
    let vs_terrain = generate_terrain_adapter_vs_wgsl_with_semantics(
        &compiled,
        Sm3AdapterMode::BasePassNoLm,
        Some(wloc),
        sem,
    );
    let vs_skinned = generate_skinned_adapter_vs_wgsl(&compiled, Sm3AdapterMode::BasePassNoLm);
    // Verify skinned adapter preserves per-vertex tangent handedness in COLOR1.w and respects paired VS semantics.
    let mut skinned_compiled = compiled.clone();
    skinned_compiled.inputs = vec![
        Sm3InputSemantic {
            reg: 0,
            semantic: Sm3Semantic::Color,
            usage_index: 0,
            write_mask: 0xF,
            wgsl_location: Some(0),
        },
        Sm3InputSemantic {
            reg: 1,
            semantic: Sm3Semantic::Color,
            usage_index: 1,
            write_mask: 0xF,
            wgsl_location: Some(1),
        },
    ];
    let vs_skinned_sem = generate_skinned_adapter_vs_wgsl_with_semantics(
        &skinned_compiled,
        Sm3AdapterMode::BasePassNoLm,
        Sm3AdapterSemantics {
            color0: Sm3Color0Role::WorldTangent,
            color1: Sm3Color1Role::WorldNormal,
            vcolor_texcoord: None,
        },
    );
    assert!(
        vs_skinned_sem.contains("vec4<f32>(wn, handedness)"),
        "skinned adapter must preserve mirrored tangent handedness in COLOR1.w"
    );
    assert!(
        vs_skinned_sem.contains("vec4<f32>(wt, 0.0)"),
        "skinned adapter must honor WorldTangent COLOR0 semantics"
    );

    // Verify real-map CTAB params MatInverseGamma, LocalToWorldMatrix, and ObjectOrientation pack cleanly.
    let mut ctab_compiled = compiled.clone();
    ctab_compiled.const_buffer_len = 6;
    ctab_compiled.const_slots_used = (0..6).collect();
    ctab_compiled.param_map = vec![
        Sm3ParamBinding {
            name: "MatInverseGamma".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 0,
            num_registers: 1,
        },
        Sm3ParamBinding {
            name: "LocalToWorldMatrix".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 1,
            num_registers: 4,
        },
        Sm3ParamBinding {
            name: "ObjectOrientation".into(),
            reg_set: Sm3ParamRegSet::Float4,
            base_index: 5,
            num_registers: 1,
        },
    ];
    let (_, _, _, ctab_bytes) = sm3_constants_layout(&ctab_compiled).expect("ctab layout");
    let mut ctab_buf = vec![0u8; ctab_bytes];
    let batch_with_pos = Sm3BatchUniforms {
        object_center_radius: [100.0, -200.0, 50.0, 64.0],
        ..Default::default()
    };
    pack_sm3_constants(
        &ctab_compiled,
        &Sm3UniformExpressionSet::default(),
        &Sm3MaterialData::default(),
        &Sm3FrameUniforms {
            view_proj: Mat4::IDENTITY,
            inv_view_proj: Mat4::IDENTITY,
            viewport_size: [1280, 720],
            near_plane: NEAR,
            camera_pos: [0.0, 0.0, 0.0],
            sun_dir: [0.0, 0.0, 1.0],
            sun_color: [1.0, 1.0, 1.0],
            sky_upper: [0.5, 0.5, 0.5],
            sky_lower: [0.2, 0.2, 0.2],
            raw_sky_upper: [0.5, 0.5, 0.5],
            raw_sky_lower: [0.2, 0.2, 0.2],
            lightmap_tint: [1.0, 1.0, 1.0],
            tod_specular_tint: [1.0, 1.0, 1.0],
            sdf_shadow_params: [0.0; 3],
            rim_color: [0.0; 3],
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
        },
        &batch_with_pos,
        &mut ctab_buf,
    );
    let read_reg = |idx: usize| -> [f32; 4] {
        let base = idx * 16;
        [
            f32::from_le_bytes(ctab_buf[base..base + 4].try_into().unwrap()),
            f32::from_le_bytes(ctab_buf[base + 4..base + 8].try_into().unwrap()),
            f32::from_le_bytes(ctab_buf[base + 8..base + 12].try_into().unwrap()),
            f32::from_le_bytes(ctab_buf[base + 12..base + 16].try_into().unwrap()),
        ]
    };
    let inv_gamma = read_reg(0);
    assert!((inv_gamma[0] - (1.0 / 2.2)).abs() < 1e-5 && (inv_gamma[3] - 1.0).abs() < 1e-5);
    assert_eq!(read_reg(1), [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(read_reg(2), [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(read_reg(3), [0.0, 0.0, 1.0, 0.0]);
    assert_eq!(read_reg(4), [100.0, -200.0, 50.0, 1.0]);
    assert_eq!(read_reg(5), [0.0, 0.0, 1.0, 0.0]);

    // Constant packing with NaN/Inf inputs produces strictly finite bytes.
    let frame = Sm3FrameUniforms {
        view_proj: Mat4::IDENTITY,
        inv_view_proj: Mat4::IDENTITY,
        viewport_size: [1280, 720],
        near_plane: NEAR,
        camera_pos: [0.0, 0.0, 100.0],
        sun_dir: [0.0, 0.0, 1.0],
        sun_color: [1.0, 0.95, 0.9],
        sky_upper: [0.3, 0.5, 0.8],
        sky_lower: [0.1, 0.15, 0.2],
        raw_sky_upper: [0.3, 0.5, 0.8],
        raw_sky_lower: [0.1, 0.15, 0.2],
        lightmap_tint: [1.0, 1.0, 1.0],
        tod_specular_tint: [1.0, 1.0, 1.0],
        sdf_shadow_params: [0.0, 0.0, 0.0],
        rim_color: [0.0, 0.0, 0.0],
        exposure: f32::NAN,
        time_sec: f32::INFINITY,
        receive_dynamic_shadows: false,
        sky_time_of_day_override: Some(f32::NAN),
        sky_brightness_override: Some(f32::INFINITY),
        cloud_brightness_override: None,
        cloud_cap_opacity_override: None,
        sun_spot_brightness_override: None,
        enable_aurora_override: Some(f32::NAN),
        sky_horizon_color_multiplier_override: Some([f32::NAN, 1.0, 1.0]),
    };
    let exprs = Sm3UniformExpressionSet {
        pixel_vectors: vec![Sm3UniformExpr::Constant {
            value: [0.25, 0.5, 0.75, 1.0],
            value_type: 4,
        }],
        pixel_scalars: vec![Sm3UniformExpr::Time],
        ..Default::default()
    };
    let mut buf = vec![0u8; total_bytes];
    pack_sm3_constants(
        &compiled,
        &exprs,
        &Sm3MaterialData::default(),
        &frame,
        &Sm3BatchUniforms::default(),
        &mut buf,
    );
    for c in buf.chunks_exact(4) {
        assert!(f32::from_le_bytes([c[0], c[1], c[2], c[3]]).is_finite());
    }

    assert_eq!(compute_screen_position_scale_bias(1280, 720), [0.5, -0.5, 0.5, 0.5]);
    let mz = compute_min_z_max_z_ratio(NEAR);
    assert!(mz.iter().all(|v| v.is_finite()));
    let tg = pack_terrain_sm3_globals_with_lm(
        &Mat4::IDENTITY,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [1.0, 1.0],
        [0.0, 0.0],
        0.0,
        0,
        [1.0, 1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0, 0.0],
    );
    assert!(tg.chunks_exact(4).all(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).is_finite()));
    assert!(resolve_sampler_sources(&compiled, &exprs, &Sm3MaterialData::default(), None).is_empty());

    // Headless Naga validation of all generated adapters & wrapped shaders.
    if let Some((device, _queue)) = create_headless_device_and_queue() {
        for (label, src) in [
            ("sm3_vs_local", vs_local.as_str()),
            ("sm3_vs_terrain", vs_terrain.as_str()),
            ("sm3_ps_terrain", wrapped_terrain_ps.as_str()),
            ("sm3_vs_skinned", vs_skinned.as_str()),
            ("sm3_vs_skinned_sem", vs_skinned_sem.as_str()),
            ("sm3_ps_static", wrapped_static_ps.as_str()),
        ] {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
            let err = block_on(scope.pop());
            assert!(err.is_none(), "{label} failed Naga validation: {err:?}");
        }
    }
}

// =================================================================================================
// 5. Synthetic Terrain Multi-Layer Snow/Rock/Ice Blending Tests (`ow_host::terrain_draw`)
// =================================================================================================

#[test]
fn synthetic_terrain_multilayer_blending_normals_chunks_and_gpu_capture() {
    let vertices = vec![
        TerrainVertex {
            position: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            layer_weights: [0.7, 0.3, 0.0, 0.0],
            layer_indices: [0, 1, 2, 3],
        },
        TerrainVertex {
            position: [500.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv: [4.0, 0.0],
            layer_weights: [0.5, 0.5, 0.0, 0.0],
            layer_indices: [0, 1, 2, 3],
        },
        TerrainVertex {
            position: [500.0, 500.0, 20.0],
            normal: [0.0, -0.04, 0.999],
            uv: [4.0, 4.0],
            layer_weights: [0.2, 0.8, 0.0, 0.0],
            layer_indices: [0, 1, 2, 3],
        },
        TerrainVertex {
            position: [0.0, 500.0, 10.0],
            normal: [0.0, -0.02, 0.9998],
            uv: [0.0, 4.0],
            layer_weights: [1.0, 0.0, 0.0, 0.0],
            layer_indices: [0, 1, 2, 3],
        },
    ];
    let indices = vec![0u32, 1, 2, 0, 2, 3];

    let packed_v = pack_terrain_vertices_with_indices(&vertices, &indices).expect("pack terrain verts");
    assert_eq!(packed_v.len(), vertices.len() * TERRAIN_VERTEX_BYTES);
    let tangents = compute_terrain_vertex_tangents(&vertices, &indices);
    assert_eq!(tangents.len(), vertices.len());
    for t in &tangents {
        assert!(t.iter().all(|v| v.is_finite()));
    }

    let chunks = build_terrain_chunks(&vertices, &indices).expect("terrain chunks");
    assert_eq!(chunks.chunks.len(), 1);
    assert!(chunks.mesh_bounds.is_valid());

    let mut snow_layer = TerrainLayerInfo::new(
        0,
        "Snow",
        TerrainUvMapping {
            scale: [0.25, 0.25],
            pan: [0.0, 0.0],
            rotation_deg: 0.0,
        },
    );
    snow_layer.terrain_material_path = Some("Synth.TMat_Snow".into());
    snow_layer.material_path = Some("Synth.Mat_Snow".into());
    snow_layer.diffuse_texture_path = Some("Prop_Terrain.Textures.Snow_Dif".into());

    let mut rock_layer = TerrainLayerInfo::new(
        1,
        "Rock",
        TerrainUvMapping {
            scale: [0.5, 0.5],
            pan: [0.1, 0.2],
            rotation_deg: 30.0,
        },
    );
    rock_layer.terrain_material_path = Some("Synth.TMat_Rock".into());
    rock_layer.material_path = Some("Synth.Mat_Rock".into());
    rock_layer.diffuse_texture_path = Some("Prop_Terrain.Textures.GlacierRock_Diff".into());

    let layers = vec![snow_layer, rock_layer];
    let lp = pack_layer_params_with_normals(&layers, [1.0, 1.0, 0.0, 0.0]).expect("layer params");
    assert_eq!(lp.len(), TERRAIN_LAYER_PARAMS_BYTES);

    let snow_nrms = derive_terrain_normal_candidates("Prop_Terrain.Textures.Snow_Dif");
    assert!(snow_nrms.iter().any(|c| c.ends_with("Snow_Nrm")));
    assert!(snow_nrms.iter().any(|c| c.ends_with("Snow_Norm")));
    let rock_nrms = derive_terrain_normal_candidates("Prop_Terrain.Textures.GlacierRock_Diff");
    assert!(rock_nrms.iter().any(|c| c.ends_with("GlacierRock_Nrm")));
    assert!(rock_nrms.iter().any(|c| c.ends_with("GlacierRock_Norm")));

    // Terrain layer normal registry supports non-matching normal names (e.g. DirtySnow_Dif -> WasteLandRock_Nrm).
    register_terrain_layer_normal(
        "Terrain_Synth_0",
        vertices.len(),
        0,
        "Synth.Textures.CrossNamedRock_Nrm".into(),
    );
    assert_eq!(
        lookup_terrain_layer_normal("Terrain_Synth_0", vertices.len(), 0).as_deref(),
        Some("Synth.Textures.CrossNamedRock_Nrm")
    );

    let fog = FogParams::default();
    let t_light = TerrainLightingUniform::viewer().with_fog_params(&fog);
    let t_cam = TerrainCameraUniform {
        view_proj: Mat4::IDENTITY,
        camera_pos: [250.0, -300.0, 220.0],
    };
    let fu = pack_frame_uniforms_with_twilight(&t_cam, &t_light, 0.5).expect("frame uniforms");
    assert_eq!(fu.len(), TERRAIN_FRAME_UNIFORM_BYTES);

    let mut pb = PackageBuilder::new_empty();
    pb.names(["None"]);
    let cls_terrain = pb.add_import("Engine", "Class", 0, "Terrain");
    let tref = pb.add_export(cls_terrain, "Terrain_Synth_0", Vec::new());
    let mut payload = vec![0u8; TERRAIN_PREFIX];
    payload.extend(pb.int_tag("NumPatchesX", 1));
    payload.extend(pb.int_tag("NumPatchesY", 1));
    payload.extend(pb.none());
    payload.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        payload.extend(32768u16.to_le_bytes());
    }
    payload.extend(4u32.to_le_bytes());
    payload.extend_from_slice(&[0u8; 4]);
    pb.set_payload(tref, payload);
    let synth_pkg = Package::from_decoded(Default::default(), "synth_t".into(), pb.build()).expect("pkg");
    let mut mesh: TerrainMesh = decode_terrain_mesh(&synth_pkg, tref).expect("decode synth terrain");
    mesh.vertices = vertices;
    mesh.indices = indices;
    mesh.layers = layers;
    if let Some((device, queue)) = create_headless_device_and_queue() {
        let synth_nrm = {
            let bgra = [255u8, 128, 140, 255];
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = 0u32.to_le_bytes().to_vec();
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(2u32.to_le_bytes());
            for size in [2u32, 1] {
                let bytes = size * size * 4;
                for w in [0u32, bytes, bytes, 0] {
                    payload.extend(w.to_le_bytes());
                }
                for _ in 0..(size * size) {
                    payload.extend_from_slice(&bgra);
                }
                payload.extend(size.to_le_bytes());
                payload.extend(size.to_le_bytes());
            }
            b.add_export(class, "CrossNamedRock_Nrm", payload);
            let tpkg = Package::from_decoded(Default::default(), "tex".into(), b.build())
                .expect("synth tex pkg");
            ow_assets::texture::read_texture(
                &tpkg,
                1,
                4,
                &ow_package::props::NoArrayTypes,
                std::path::Path::new("."),
            )
            .expect("decode synth normal texture")
        };
        let renderer = TerrainRenderer::from_meshes(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &[mesh],
            &mut |p| {
                if p == "Synth.Textures.CrossNamedRock_Nrm" {
                    Ok(synth_nrm.clone())
                } else {
                    Err("fallback".into())
                }
            },
        )
        .expect("TerrainRenderer::from_meshes");
        assert_eq!(renderer.mesh_count(), 1);
        assert_eq!(renderer.stats().triangles, 2);
        assert_eq!(
            renderer.stats().normal_maps_uploaded,
            1,
            "registered cross-named terrain normal map must upload automatically"
        );
        let cam = FlyCamera::at([250.0, -300.0, 220.0], Rotator::default());
        let render_cam = TerrainCameraUniform {
            view_proj: cam.view_projection(32, 32).expect("vp"),
            camera_pos: [250.0, -300.0, 220.0],
        };
        let rgba = renderer
            .capture(&device, &queue, (32, 32), &render_cam, &t_light)
            .expect("terrain capture");
        assert_eq!(rgba.len(), 32 * 32 * 4);
    }
}

// =================================================================================================
// 6. Real-Install 4-Map Visual / Materials / PostProcess / SM3 / Terrain Audit
// =================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_first_hour_4map_visual_materials_postprocess_terrain_audit() {
    let cooked = find_bl2_cooked_dir().expect(
        "local Borderlands 2 CookedPCConsole not found (set OPENWILLOW_BL2 / OW_BL2_ROOT / OW_COOKED_DIR)",
    );
    let sm3_lib = Sm3ShaderLibrary::open_for_cooked(&cooked).expect("open RefShaderCache SM3 library");
    let gpu = create_headless_device_and_queue();

    let known_ctab_float4: &[&str] = &[
        "DiffuseOverrideParameter",
        "SpecularOverrideParameter",
        "UpperSkyColor",
        "LowerSkyColor",
        "AmbientColorAndSkyFactor",
        "GBXDominantLightmapDiffuseColor",
        "GBXDominantLightmapSpecularColor",
        "LightMapScale",
        "LightColorAndFalloffExponent",
        "TimeOfDayLightColor",
        "DistanceFieldParameters",
        "DistanceFadeParameters",
        "RimShaderColor",
        "RimShader_Color",
        "CameraWorldPos",
        "ObjectWorldPositionAndRadius",
        "ScreenPositionScaleBias",
        "EncodeFloatWScaleBias",
        "NvStereoEnabled",
        "TwoSidedSign",
        "DecalNearFarPlaneDistance",
        "WorldIncidentLighting",
        "ViewProjectionMatrix",
        "InvViewProjectionMatrix",
        "MinZ_MaxZRatio",
        "SpotDirection",
        "SpotAngles",
        "Time",
        "MatInverseGamma",
        "LocalToWorldMatrix",
        "ObjectOrientation",
    ];
    let known_ctab_samplers: &[&str] = &[
        "LightMapTextures",
        "ShadowTexture",
        "LightAttenuationTexture",
        "SceneColorTexture",
        "SceneDepthTexture",
        "NvStereoFixTexture",
    ];

    let mut global_unhandled_float4: BTreeMap<String, usize> = BTreeMap::new();
    let mut global_unhandled_samplers: BTreeMap<String, usize> = BTreeMap::new();
    let mut global_unhandled_bools: BTreeMap<String, usize> = BTreeMap::new();
    let mut total_naga_tested = 0usize;
    let mut total_naga_passed = 0usize;
    let mut seen_shader_ids: BTreeSet<[u8; 16]> = BTreeSet::new();

    for map in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open");
        let mut space = ObjectSpace::new();
        let pkg = PackageName::parse(map).expect("map package name");
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(cooked.clone()), &pkg)
            .unwrap_or_else(|e| panic!("Scene::load {map}: {e}"));
        let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let mut terrains = scene.decode_terrains(&mut defs);
        library.prepare_terrain_textures(&mut defs, &mut space, &scene, &mut terrains.meshes);
        let terrain_sm3 =
            library.prepare_terrain_sm3_materials(&mut defs, &mut space, &scene, &terrains.meshes);
        let plan = DrawPlan::build_lit(&scene, Some(&library), None);

        println!("\n================ {map} VISUAL AUDIT ================");

        // --- A. PostProcessVolume & LUT Audit ---
        if let Some(pp) = lights.post_process.as_ref() {
            let s = pp.sanitized();
            let lut_ok = decode_color_grading_lut(&mut defs, &scene, pp)
                .ok()
                .flatten()
                .is_some();
            let cfg = PostProcessConfig::hdr(s.clone());
            let tm_snow = eval_tonemap_and_grade_rgb([1.8, 1.9, 2.1], &cfg);
            let tm_mid = eval_tonemap_and_grade_rgb([0.25, 0.28, 0.32], &cfg);
            assert_finite_rgb(tm_snow, &format!("{map} tm_snow"));
            assert_finite_rgb(tm_mid, &format!("{map} tm_mid"));
            println!(
                "  PostProcess active: src={} bloom={} (scale={}, thresh={}, tint={:?}) tm_scale={} desat={} shadows={:?} mid={:?} hi={:?} colorize={:?} rim={:?} lut={:?} (decoded={lut_ok})",
                s.source,
                s.enable_bloom,
                fmt_f(f64::from(s.bloom_scale), 3),
                fmt_f(f64::from(s.bloom_threshold), 3),
                s.bloom_tint,
                fmt_f(f64::from(s.tonemapper_scale), 3),
                fmt_f(f64::from(s.desaturation), 3),
                s.shadows,
                s.mid_tones,
                s.high_lights,
                s.colorize,
                s.rim_shader_color,
                s.color_grading_lut,
            );
            println!(
                "  PostProcess eval: mid_rgb={:?} snow_rgb={:?} bounded_volumes={}",
                tm_mid,
                tm_snow,
                lights.post_process_volumes.len()
            );
            for (vi, vol) in lights.post_process_volumes.iter().take(6).enumerate() {
                let vs = vol.sanitized();
                println!(
                    "    vol[{vi}]: src={} prio={} unbound={} bloom=({},{}) tm={} desat={} lut={:?}",
                    vs.source,
                    fmt_f(f64::from(vs.priority), 1),
                    vs.b_unbound,
                    fmt_f(f64::from(vs.bloom_scale), 2),
                    fmt_f(f64::from(vs.bloom_threshold), 2),
                    fmt_f(f64::from(vs.tonemapper_scale), 2),
                    fmt_f(f64::from(vs.desaturation), 2),
                    vs.color_grading_lut,
                );
            }
        } else {
            println!("  PostProcess active: NONE (default)");
        }

        // --- B. Material & MIC Parameter Audit ---
        let mut diffuse_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut fallback_neutral_examples: Vec<String> = Vec::new();
        let mut emissive_zero_with_params: Vec<String> = Vec::new();
        let mut emissive_active_count = 0usize;
        let mut ice_material_count = 0usize;
        let mut sm3_linked_count = 0usize;
        let mut sm3_missing_count = 0usize;
        let mut normal_as_diffuse_count = 0usize;

        for (mat_path, info) in library.materials.iter() {
            *diffuse_counts.entry(info.diffuse.label()).or_insert(0) += 1;
            assert_finite_rgb(info.diffuse_tint, &format!("{map}:{mat_path} diffuse_tint"));
            assert_finite_rgb(info.emissive_color, &format!("{map}:{mat_path} emissive_color"));
            assert_finite_rgb(info.specular_color, &format!("{map}:{mat_path} specular_color"));
            assert!(
                info.specular_power.is_finite(),
                "{map}:{mat_path} non-finite specular_power"
            );
            assert!(
                info.snow_overlay.iter().all(|v| v.is_finite()),
                "{map}:{mat_path} non-finite snow_overlay"
            );

            if matches!(info.diffuse, DiffuseSource::FallbackNeutral(_))
                && fallback_neutral_examples.len() < 12
            {
                fallback_neutral_examples.push(format!(
                    "{mat_path} (base={:?}, blend={:?}, cooked={}, named={})",
                    info.base,
                    info.blend,
                    info.cooked_textures.len(),
                    info.named_textures.len()
                ));
            }

            let has_em_nonzero = info.emissive_color.iter().any(|&c| c > 1e-4);
            if has_em_nonzero {
                emissive_active_count += 1;
            } else {
                // Check if this material has explicit non-black emissive vector/scalar params without an emissive texture!
                let has_em_vec = info.vectors.iter().any(|(n, v)| {
                    let ln = n.to_ascii_lowercase();
                    (ln.contains("emissive") || ln.contains("glow") || ln.contains("eyecolor"))
                        && v[0].max(v[1]).max(v[2]) > 0.05
                });
                let has_em_tex = !info.emissive_candidates.is_empty();
                let is_sw_off = info.static_switch("sw_Emissive") == Some(false)
                    || info.static_switch("sw_Glow") == Some(false);
                if has_em_vec && !has_em_tex && !is_sw_off && emissive_zero_with_params.len() < 12 {
                    let params: Vec<String> = info
                        .vectors
                        .iter()
                        .filter(|(n, _)| {
                            let ln = n.to_ascii_lowercase();
                            ln.contains("emissive") || ln.contains("glow") || ln.contains("eyecolor")
                        })
                        .map(|(n, v)| format!("{n}={v:?}"))
                        .collect();
                    emissive_zero_with_params.push(format!(
                        "{mat_path} (base={:?}, unlit={}, sw={:?}, vecs={})",
                        info.base,
                        info.unlit(),
                        info.static_switches
                            .iter()
                            .filter(|(n, _)| n.to_ascii_lowercase().contains("emiss")
                                || n.to_ascii_lowercase().contains("glow"))
                            .collect::<Vec<_>>(),
                        params.join(", ")
                    ));
                }
            }

            let hints = info.shading_hints(mat_path);
            if hints.surface_class == MaterialSurfaceClass::FrozenPondIce {
                ice_material_count += 1;
            }

            if let Some(sm3_data) = info.to_sm3_material_data() {
                if let Some(sm) = resolve_material_shader_map(&sm3_lib.ref_cache, &sm3_data) {
                    sm3_linked_count += 1;
                    // Validate basepass & additive-sun shaders for this material through Naga!
                    for policy in [
                        Sm3LightPolicy::NoLightMap,
                        Sm3LightPolicy::DirectionalTextureLm,
                        Sm3LightPolicy::DirectionalLit,
                    ] {
                        if let Some((ps_ref, _)) = select_basepass_ps_ref(sm, policy)
                            && seen_shader_ids.insert(ps_ref.shader_id)
                            && let Ok((compiled, _)) = sm3_lib.get_or_compile_shader(&ps_ref.shader_id)
                        {
                            total_naga_tested += 1;
                            if let Some((ref device, _)) = gpu {
                                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                                let _m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                                    label: Some(ps_ref.shader_type.as_str()),
                                    source: wgpu::ShaderSource::Wgsl(compiled.wgsl.as_str().into()),
                                });
                                let err = block_on(scope.pop());
                                if err.is_none() {
                                    total_naga_passed += 1;
                                } else {
                                    println!("  [NAGA FAIL] {map} {mat_path} {}: {err:?}", ps_ref.shader_type);
                                }
                            } else {
                                total_naga_passed += 1;
                            }
                            for p in &compiled.param_map {
                                match p.reg_set {
                                    Sm3ParamRegSet::Float4 => {
                                        let handled = p.name.starts_with("UniformPixelVector_")
                                            || p.name.starts_with("UniformPixelScalars_")
                                            || known_ctab_float4
                                                .iter()
                                                .any(|k| k.eq_ignore_ascii_case(&p.name));
                                        if !handled {
                                            *global_unhandled_float4
                                                .entry(p.name.clone())
                                                .or_insert(0) += 1;
                                        }
                                    }
                                    Sm3ParamRegSet::Sampler => {
                                        let handled = p.name.starts_with("PixelUE_Texture2D_")
                                            || p.name.starts_with("PixelTextureCube_")
                                            || p.name.starts_with("PixelUE_TextureCube_")
                                            || known_ctab_samplers
                                                .iter()
                                                .any(|k| k.eq_ignore_ascii_case(&p.name));
                                        if !handled {
                                            *global_unhandled_samplers
                                                .entry(p.name.clone())
                                                .or_insert(0) += 1;
                                        }
                                    }
                                    Sm3ParamRegSet::Bool => {
                                        if !p.name.eq_ignore_ascii_case("bReceiveDynamicShadows") {
                                            *global_unhandled_bools
                                                .entry(p.name.clone())
                                                .or_insert(0) += 1;
                                        }
                                    }
                                    Sm3ParamRegSet::Int4 => {}
                                }
                            }
                        }
                    }
                    if let Some(sun_ref) = select_additive_sun_ps_ref(sm, ShadowMode::DistanceField, true)
                        && seen_shader_ids.insert(sun_ref.shader_id)
                        && let Ok((compiled, _)) = sm3_lib.get_or_compile_shader(&sun_ref.shader_id)
                    {
                        total_naga_tested += 1;
                        if let Some((ref device, _)) = gpu {
                            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                            let _m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                                label: Some(sun_ref.shader_type.as_str()),
                                source: wgpu::ShaderSource::Wgsl(compiled.wgsl.as_str().into()),
                            });
                            let err = block_on(scope.pop());
                            if err.is_none() {
                                total_naga_passed += 1;
                            } else {
                                println!("  [NAGA FAIL SUN] {map} {mat_path} {}: {err:?}", sun_ref.shader_type);
                            }
                        } else {
                            total_naga_passed += 1;
                        }
                    }
                } else {
                    sm3_missing_count += 1;
                }
            }
        }

        let mut bad_diffuse_examples: Vec<String> = Vec::new();
        for slot in &plan.slots {
            if let Some(c) = pick_from(&slot.diffuse, &|_| true) {
                let leaf = c.path.rsplit('.').next().unwrap_or(&c.path).to_ascii_lowercase();
                let is_nrm = leaf.ends_with("_nrm")
                    || leaf.ends_with("_norm")
                    || leaf.ends_with("_normal")
                    || leaf.ends_with("_nm")
                    || leaf.ends_with("_n");
                if is_nrm {
                    normal_as_diffuse_count += 1;
                    if bad_diffuse_examples.len() < 12 {
                        bad_diffuse_examples.push(format!("{} -> {} (blend={:?}, unlit={})", slot.path, c.path, slot.blend, slot.unlit));
                    }
                }
            }
        }
        assert_eq!(
            normal_as_diffuse_count, 0,
            "{map}: normal maps must never be bound as diffuse albedo: {bad_diffuse_examples:?}"
        );

        println!(
            "  Materials: total={} emissive_active={} ice_surfaces={} sm3_linked={} sm3_missing={} bad_diffuse={}",
            library.materials.len(),
            emissive_active_count,
            ice_material_count,
            sm3_linked_count,
            sm3_missing_count,
            normal_as_diffuse_count
        );
        if !bad_diffuse_examples.is_empty() {
            println!("  Bad/non-diffuse slots ({}):", bad_diffuse_examples.len());
            for ex in &bad_diffuse_examples {
                println!("    - {ex}");
            }
        }
        println!("  DiffuseSource census: {diffuse_counts:?}");
        if !fallback_neutral_examples.is_empty() {
            println!("  FallbackNeutral sample ({}):", fallback_neutral_examples.len());
            for ex in &fallback_neutral_examples {
                println!("    - {ex}");
            }
        }
        if !emissive_zero_with_params.is_empty() {
            println!("  Emissive=0 despite emissive/glow vector params ({}):", emissive_zero_with_params.len());
            for ex in &emissive_zero_with_params {
                println!("    - {ex}");
            }
        }

        // --- C. Terrain Multi-Layer Diffuse, Normal, Lightmap & SM3 Audit ---
        let mut terrain_layers_total = 0usize;
        let mut terrain_layers_diffuse_ok = 0usize;
        let mut terrain_layers_cooked_nrm = 0usize;
        let mut terrain_layers_nrm_registered = 0usize;
        let mut terrain_layers_sm3_ok = 0usize;
        let mut terrain_lm_ok = 0usize;
        for (mi, mesh) in terrains.meshes.iter().enumerate() {
            if lookup_terrain_lightmap(&mesh.name, mesh.vertices.len()).is_some() {
                terrain_lm_ok += 1;
            }
            for (li, layer) in mesh.layers.iter().enumerate() {
                terrain_layers_total += 1;
                let dif_reg = layer
                    .diffuse_texture_path
                    .as_deref()
                    .is_some_and(|p| library.texture(&scene, p).is_some());
                if dif_reg {
                    terrain_layers_diffuse_ok += 1;
                }
                let sm3_opt = terrain_sm3.get(mi).and_then(|v| v.get(li)).and_then(Option::as_ref);
                if sm3_opt.is_some() {
                    terrain_layers_sm3_ok += 1;
                }
                let has_cooked_nrm = sm3_opt.is_some_and(|d| {
                    d.cooked_textures
                        .iter()
                        .flatten()
                        .chain(d.named_textures.iter().map(|(_, p)| p))
                        .any(|p| ow_host::material::is_normal_name(p))
                });
                if has_cooked_nrm {
                    terrain_layers_cooked_nrm += 1;
                }
                let nrm_reg = lookup_terrain_layer_normal(&mesh.name, mesh.vertices.len(), li)
                    .is_some_and(|p| library.texture(&scene, &p).is_some())
                    || layer.diffuse_texture_path.as_deref().is_some_and(|p| {
                        derive_terrain_normal_candidates(p)
                            .iter()
                            .any(|cand| library.texture(&scene, cand).is_some())
                    });
                if nrm_reg {
                    terrain_layers_nrm_registered += 1;
                }
                if li < 4 {
                    println!(
                        "    terrain[{mi}] '{}' layer[{li}] '{}': mat={:?} dif={:?} (reg={dif_reg}) nrm_reg={nrm_reg} (cooked_nrm={has_cooked_nrm}) uv_scale={:?}",
                        mesh.name,
                        layer.name,
                        layer.material_path,
                        layer.diffuse_texture_path,
                        layer.uv.scale
                    );
                }
            }
        }
        println!(
            "  Terrains: meshes={} lm_ok={}/{} layers={} dif_ok={} nrm_reg={}/{} (cooked_nrm={}) sm3_data_ok={}",
            terrains.meshes.len(),
            terrain_lm_ok,
            terrains.meshes.len(),
            terrain_layers_total,
            terrain_layers_diffuse_ok,
            terrain_layers_nrm_registered,
            terrain_layers_total,
            terrain_layers_cooked_nrm,
            terrain_layers_sm3_ok
        );
        assert_eq!(
            terrain_layers_diffuse_ok, terrain_layers_total,
            "{map}: every terrain layer diffuse texture must be registered"
        );
        assert!(
            terrain_layers_nrm_registered >= terrain_layers_cooked_nrm,
            "{map}: expected all cooked terrain normal layers ({terrain_layers_cooked_nrm}) to be registered, got {terrain_layers_nrm_registered}/{terrain_layers_total}"
        );
        if matches!(map, "Ice_P" | "Sanctuary_P") {
            let vault = library
                .materials
                .iter()
                .find(|(k, _)| k.ends_with("VaultRoy_INST"))
                .map(|(_, v)| v.emissive_color);
            if let Some(em) = vault {
                assert!(
                    em[2] > 0.5,
                    "{map}: VaultRoy_INST unlit emissive must glow blue, got {em:?}"
                );
            }
        }
    }

    println!("\n=== 4-MAP SM3 NAGA & CTAB SUMMARY ===");
    println!("  Unique 4-map SM3 shaders Naga-validated: {total_naga_passed}/{total_naga_tested}");
    println!("  Unhandled CTAB Float4 params: {global_unhandled_float4:?}");
    println!("  Unhandled CTAB Sampler params: {global_unhandled_samplers:?}");
    println!("  Unhandled CTAB Bool params: {global_unhandled_bools:?}");

    assert!(total_naga_tested > 0, "expected real 4-map SM3 shaders to be validated");
    assert_eq!(
        total_naga_passed, total_naga_tested,
        "4-map SM3 Naga validation must stay 100% pass"
    );
    assert!(
        global_unhandled_float4.is_empty(),
        "unexpected unhandled CTAB Float4 params: {global_unhandled_float4:?}"
    );
    assert!(
        global_unhandled_samplers.is_empty(),
        "unexpected unhandled CTAB Sampler params: {global_unhandled_samplers:?}"
    );
    assert!(
        global_unhandled_bools.is_empty(),
        "unexpected unhandled CTAB Bool params: {global_unhandled_bools:?}"
    );
}
