//! Wave 38 pure-CPU E2E & invariant tests for atmospheric HeightFog attenuation,
//! persistent surface decal sun/sky hemisphere lighting & shadow darkening, optional
//! soft-particle depth feathering, and WGSL shader/uniform layout invariants across
//! `QUAD_SHADER`, `WEATHER_SUBUV_SHADER`, and `PHASELOCK_SHADER`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use ow_host::ambient_vfx::{
    AmbientWeatherMode, DEFAULT_WEATHER_NEAR_FADE_START_UU, DEFAULT_WEATHER_SOFT_PARTICLE_RANGE_UU,
    recommended_weather_soft_particle_params,
};
use ow_host::frame::Mat4;
use ow_host::vfx::{
    ImpactDecalKind, ImpactSurfaceKind, PhaselockOrb, VFX_HEIGHT_FOG_INV_LN2,
    VFX_PHASELOCK_UNIFORM_BYTES, VFX_QUAD_GLOBALS_BYTES, VfxAtmosphereFog, VfxDecalLighting,
    VfxState, apply_decal_lighting, apply_vfx_atmosphere_fog, encode_phaselock_uniform_full_bytes,
    encode_quad_globals_full_bytes, evaluate_decal_lighting, evaluate_phaselock_anim,
    evaluate_soft_particle_fade, evaluate_vfx_height_fog_transmittance, is_persistent_decal_shape,
    phaselock_shader_wgsl, quad_shader_wgsl, surface_decal_base_rgb, weather_subuv_shader_wgsl,
};

fn read_f32_le(bytes: &[u8], offset: usize) -> f32 {
    let mut arr = [0u8; 4];
    arr.copy_from_slice(&bytes[offset..offset + 4]);
    f32::from_le_bytes(arr)
}

#[test]
fn uniform_sizes_and_16_byte_alignment_and_identity_encoding() {
    assert_eq!(VFX_QUAD_GLOBALS_BYTES, 192);
    assert_eq!(VFX_QUAD_GLOBALS_BYTES % 16, 0);
    assert_eq!(VFX_PHASELOCK_UNIFORM_BYTES, 176);
    assert_eq!(VFX_PHASELOCK_UNIFORM_BYTES % 16, 0);

    let vp = Mat4::IDENTITY;
    let default_fog = VfxAtmosphereFog::default();
    let default_decal = VfxDecalLighting::default();
    assert!(!default_fog.is_active());
    assert!(!default_decal.enabled);

    let quad_bytes = encode_quad_globals_full_bytes(
        &vp,
        [100.0, -200.0, 300.0],
        &default_fog,
        &default_decal,
        0.0,
        0.0,
    );
    assert_eq!(quad_bytes.len(), VFX_QUAD_GLOBALS_BYTES as usize);
    // Camera eye at offset 64, fog_start at 76
    assert_eq!(read_f32_le(&quad_bytes, 64), 100.0);
    assert_eq!(read_f32_le(&quad_bytes, 68), -200.0);
    assert_eq!(read_f32_le(&quad_bytes, 72), 300.0);
    assert_eq!(read_f32_le(&quad_bytes, 76), 0.0);
    // fog_max_opacity (offset 92) and fog_density (offset 96) must be 0.0 by default
    assert_eq!(read_f32_le(&quad_bytes, 92), 0.0);
    assert_eq!(read_f32_le(&quad_bytes, 96), 0.0);
    // decal_lighting_enabled (offset 116) must be 0.0 by default
    assert_eq!(read_f32_le(&quad_bytes, 116), 0.0);
    // soft_particle_range_uu (offset 140) and near_fade_start (offset 156) must be 0.0 by default
    assert_eq!(read_f32_le(&quad_bytes, 140), 0.0);
    assert_eq!(read_f32_le(&quad_bytes, 156), 0.0);

    // Non-finite inputs must sanitize cleanly to finite uniform bytes
    let dirty_fog = VfxAtmosphereFog {
        color_rgb: [f32::NAN, f32::INFINITY, -5.0],
        max_opacity: f32::NAN,
        density: f32::INFINITY,
        height_z: f32::NEG_INFINITY,
        height_falloff: f32::NAN,
        start_distance: -10.0,
        extinction_distance: f32::NAN,
        is_slab: false,
    };
    let dirty_decal = VfxDecalLighting {
        sun_dir: [f32::NAN, 0.0, 0.0],
        sun_color_rgb: [f32::INFINITY, -1.0, f32::NAN],
        sky_color_rgb: [f32::NAN, 100.0, 0.5],
        ground_color_rgb: [-2.0, f32::NEG_INFINITY, 0.25],
        shadow_visibility: f32::NAN,
        min_ambient_floor: f32::INFINITY,
        enabled: true,
    };
    let clean_bytes = encode_quad_globals_full_bytes(
        &vp,
        [f32::NAN, f32::INFINITY, 0.0],
        &dirty_fog,
        &dirty_decal,
        f32::NAN,
        f32::NEG_INFINITY,
    );
    for chunk_idx in 0..(clean_bytes.len() / 4) {
        let val = read_f32_le(&clean_bytes, chunk_idx * 4);
        assert!(val.is_finite(), "uniform word at byte offset {} must be finite", chunk_idx * 4);
    }

    // Phaselock uniform encoding at exact 176 bytes
    if let Some(orb) = PhaselockOrb::new([10.0, 20.0, 30.0], 45.0, 5.0) {
        let anim = evaluate_phaselock_anim(&orb, 1.0);
        let active_fog = VfxAtmosphereFog {
            color_rgb: [0.4, 0.55, 0.7],
            max_opacity: 0.85,
            density: 0.0005,
            height_z: 1000.0,
            height_falloff: 0.0002,
            start_distance: 250.0,
            extinction_distance: 0.0,
            is_slab: false,
        };
        let pl_bytes = encode_phaselock_uniform_full_bytes(
            &vp,
            [0.0, 0.0, 100.0],
            &orb,
            &anim,
            &active_fog,
            48.0,
        );
        assert_eq!(pl_bytes.len(), VFX_PHASELOCK_UNIFORM_BYTES as usize);
        assert_eq!(read_f32_le(&pl_bytes, 128), 0.4);
        assert_eq!(read_f32_le(&pl_bytes, 140), 0.85);
        assert_eq!(read_f32_le(&pl_bytes, 144), 0.0005);
        assert_eq!(read_f32_le(&pl_bytes, 160), 250.0);
        assert_eq!(read_f32_le(&pl_bytes, 168), 48.0);
    } else {
        assert!(false, "valid PhaselockOrb::new must succeed");
    }
}

#[test]
fn height_fog_transmittance_exponential_and_slab_monotonic_and_nan_resilient() {
    let cam = [0.0_f32, 0.0, 100.0];

    // Disabled fog is exact 1.0 identity at any distance
    let disabled = VfxAtmosphereFog::default();
    assert_eq!(
        evaluate_vfx_height_fog_transmittance(cam, [10_000.0, 0.0, 100.0], &disabled),
        1.0
    );

    // Exponential height fog: T=1 at 0 distance and within start_distance, monotonically decays beyond
    let exp_fog = VfxAtmosphereFog {
        color_rgb: [0.55, 0.68, 0.85],
        max_opacity: 0.90,
        density: 0.0006,
        height_z: 1000.0,
        height_falloff: 0.0002,
        start_distance: 200.0,
        extinction_distance: 0.0,
        is_slab: false,
    };
    assert_eq!(evaluate_vfx_height_fog_transmittance(cam, cam, &exp_fog), 1.0);
    assert_eq!(
        evaluate_vfx_height_fog_transmittance(cam, [150.0, 0.0, 100.0], &exp_fog),
        1.0
    );

    let t_500 = evaluate_vfx_height_fog_transmittance(cam, [500.0, 0.0, 100.0], &exp_fog);
    let t_2000 = evaluate_vfx_height_fog_transmittance(cam, [2000.0, 0.0, 100.0], &exp_fog);
    let t_8000 = evaluate_vfx_height_fog_transmittance(cam, [8000.0, 0.0, 100.0], &exp_fog);
    let t_far = evaluate_vfx_height_fog_transmittance(cam, [200_000.0, 0.0, 100.0], &exp_fog);

    assert!(t_500 < 1.0 && t_500 > t_2000);
    assert!(t_2000 > t_8000);
    assert!(t_8000 >= t_far);
    // Clamped to min transmittance floor (1.0 - max_opacity = 0.10)
    assert!((t_far - 0.10).abs() < 1e-5);

    // Elevation falloff: high altitude has higher transmittance (thinner fog) than low altitude
    let t_low = evaluate_vfx_height_fog_transmittance([0.0, 0.0, 0.0], [2000.0, 0.0, 0.0], &exp_fog);
    let t_high =
        evaluate_vfx_height_fog_transmittance([0.0, 0.0, 5000.0], [2000.0, 0.0, 5000.0], &exp_fog);
    assert!(t_high > t_low, "higher altitude must experience thinner exponential height fog");

    // Classic slab fog: attenuates below height_z, stays 1.0 above height_z, obeys extinction_distance
    let slab_fog = VfxAtmosphereFog {
        color_rgb: [0.42, 0.56, 0.74],
        max_opacity: 0.80,
        density: 0.0008,
        height_z: 1500.0,
        height_falloff: 0.0,
        start_distance: 100.0,
        extinction_distance: 10_000.0,
        is_slab: true,
    };
    let s_near = evaluate_vfx_height_fog_transmittance([0.0, 0.0, 200.0], [1000.0, 0.0, 200.0], &slab_fog);
    let s_mid = evaluate_vfx_height_fog_transmittance([0.0, 0.0, 200.0], [4000.0, 0.0, 200.0], &slab_fog);
    let s_ext = evaluate_vfx_height_fog_transmittance([0.0, 0.0, 200.0], [20_000.0, 0.0, 200.0], &slab_fog);
    let s_above =
        evaluate_vfx_height_fog_transmittance([0.0, 0.0, 4000.0], [4000.0, 0.0, 4000.0], &slab_fog);

    assert!(s_near < 1.0 && s_near > s_mid);
    assert!((s_ext - 0.20).abs() < 1e-5);
    assert_eq!(s_above, 1.0);

    // NaN / Inf resilience
    assert_eq!(
        evaluate_vfx_height_fog_transmittance([f32::NAN, 0.0, 0.0], [1000.0, 0.0, 0.0], &exp_fog),
        1.0
    );
    assert_eq!(
        evaluate_vfx_height_fog_transmittance(cam, [f32::INFINITY, 0.0, 0.0], &exp_fog),
        1.0
    );
    let t_nan_fog = evaluate_vfx_height_fog_transmittance(
        cam,
        [2000.0, 0.0, 100.0],
        &VfxAtmosphereFog {
            density: f32::NAN,
            max_opacity: f32::INFINITY,
            ..exp_fog
        },
    );
    assert!(t_nan_fog.is_finite() && (0.0..=1.0).contains(&t_nan_fog));
    assert!((VFX_HEIGHT_FOG_INV_LN2 - 1.442_695_04).abs() < 1e-6);
}

#[test]
fn additive_vs_alpha_blended_fog_compositing() {
    let fog = VfxAtmosphereFog {
        color_rgb: [0.50, 0.65, 0.85],
        max_opacity: 1.0,
        density: 0.001,
        ..VfxAtmosphereFog::default()
    };
    let src = [2.4, 1.2, 0.4];

    // At T = 1.0, both additive and alpha-blended preserve exact source RGB
    assert_eq!(apply_vfx_atmosphere_fog(src, 1.0, &fog, true), src);
    assert_eq!(apply_vfx_atmosphere_fog(src, 1.0, &fog, false), src);

    // At T = 0.25, additive scales strictly by T (zero inscatter), alpha blends toward fog_color
    let add_out = apply_vfx_atmosphere_fog(src, 0.25, &fog, true);
    let alpha_out = apply_vfx_atmosphere_fog(src, 0.25, &fog, false);
    assert!((add_out[0] - 0.60).abs() < 1e-5);
    assert!((add_out[1] - 0.30).abs() < 1e-5);
    assert!((add_out[2] - 0.10).abs() < 1e-5);

    assert!((alpha_out[0] - (2.4 * 0.25 + 0.50 * 0.75)).abs() < 1e-5);
    assert!((alpha_out[1] - (1.2 * 0.25 + 0.65 * 0.75)).abs() < 1e-5);
    assert!((alpha_out[2] - (0.4 * 0.25 + 0.85 * 0.75)).abs() < 1e-5);

    // At T = 0.0, additive fades to black (0.0) while alpha-blended matches fog inscatter
    assert_eq!(apply_vfx_atmosphere_fog(src, 0.0, &fog, true), [0.0, 0.0, 0.0]);
    assert_eq!(apply_vfx_atmosphere_fog(src, 0.0, &fog, false), fog.color_rgb);

    // NaN transmittance falls back cleanly to T = 1.0, negative/NaN RGB clamped to 0.0
    let clean = apply_vfx_atmosphere_fog([f32::NAN, -1.0, 1.5], f32::NAN, &fog, false);
    assert_eq!(clean, [0.0, 0.0, 1.5]);
}

#[test]
fn surface_decal_sun_sky_lighting_and_shadow_darkening() {
    // Persistent decal shape classification
    for decal_shape in [22.0_f32, 23.0, 24.0, 25.0, 30.0] {
        assert!(is_persistent_decal_shape(decal_shape));
    }
    for non_decal in [0.0_f32, 1.0, 5.0, 15.0, 16.0, 21.0, 26.0, 29.0, 31.0, f32::NAN] {
        assert!(!is_persistent_decal_shape(non_decal));
    }

    // Disabled decal lighting is exact unit identity
    let off = VfxDecalLighting::default();
    assert_eq!(evaluate_decal_lighting(&off, [0.0, 0.0, 1.0]), [1.0, 1.0, 1.0]);

    // Sunlit snow vs cliff/indoor shadow
    let sun_dir = [0.3, 0.2, 0.93];
    let sunlit = VfxDecalLighting::sunlit_snow_preset(sun_dir, 1.0);
    let shadowed = VfxDecalLighting::sunlit_snow_preset(sun_dir, 0.0);

    let footprint_rgb = surface_decal_base_rgb(ImpactDecalKind::SnowFootprint);
    let bullet_rgb = surface_decal_base_rgb(ImpactDecalKind::BulletHole);

    let fp_sun = apply_decal_lighting(footprint_rgb, [0.0, 0.0, 1.0], &sunlit);
    let fp_shad = apply_decal_lighting(footprint_rgb, [0.0, 0.0, 1.0], &shadowed);
    let bh_sun = apply_decal_lighting(bullet_rgb, [0.0, 0.0, 1.0], &sunlit);
    let bh_shad = apply_decal_lighting(bullet_rgb, [0.0, 0.0, 1.0], &shadowed);

    for ch in 0..3 {
        assert!(
            fp_shad[ch] < fp_sun[ch],
            "shadowed snow footprint channel {ch} must be darker than sunlit"
        );
        assert!(
            bh_shad[ch] < bh_sun[ch],
            "shadowed bullet hole channel {ch} must be darker than sunlit"
        );
        assert!(fp_shad[ch] > 0.0, "ambient floor keeps shadowed footprint non-zero");
    }

    // Hemisphere normal sensitivity: upward normal receives sky color, downward receives ground bounce
    let hemi_up = evaluate_decal_lighting(&shadowed, [0.0, 0.0, 1.0]);
    let hemi_down = evaluate_decal_lighting(&shadowed, [0.0, 0.0, -1.0]);
    assert!(hemi_up[2] > hemi_down[2], "upward decal must receive brighter blue sky hemisphere");

    // Surface impact helper spawns decals for solid surfaces and skips energy shields
    let mut state = VfxState::new();
    assert!(state.spawn_surface_bullet_impact_with_decal(
        [10.0, 20.0, 30.0],
        [0.0, 0.0, 1.0],
        ImpactSurfaceKind::Snow,
        12.0,
    ));
    assert_eq!(state.impact_decal_count(), 1);
    assert!(state.spawn_surface_bullet_impact_with_decal(
        [20.0, 20.0, 30.0],
        [0.0, 0.0, 1.0],
        ImpactSurfaceKind::Shield,
        12.0,
    ));
    assert_eq!(state.impact_decal_count(), 1, "energy shield impact must not leave a persistent decal");
}

#[test]
fn soft_particle_depth_feathering_and_weather_recommendations() {
    // Disabled / non-finite range returns exact 1.0 identity
    assert_eq!(evaluate_soft_particle_fade(100.0, 100.0, 0.0), 1.0);
    assert_eq!(evaluate_soft_particle_fade(100.0, 120.0, -10.0), 1.0);
    assert_eq!(evaluate_soft_particle_fade(100.0, 100.0, f32::NAN), 1.0);
    assert_eq!(evaluate_soft_particle_fade(f32::NAN, 50.0, 48.0), 1.0);

    // Occluded / coplanar returns 0.0, midpoint returns 0.5, beyond range returns 1.0
    let range = 48.0;
    assert_eq!(evaluate_soft_particle_fade(100.0, 120.0, range), 0.0);
    assert_eq!(evaluate_soft_particle_fade(100.0, 100.0, range), 0.0);
    assert!((evaluate_soft_particle_fade(124.0, 100.0, range) - 0.5).abs() < 1e-5);
    assert_eq!(evaluate_soft_particle_fade(148.0, 100.0, range), 1.0);
    assert_eq!(evaluate_soft_particle_fade(250.0, 100.0, range), 1.0);

    // Strictly monotonic ramp across the feathering window
    let f1 = evaluate_soft_particle_fade(110.0, 100.0, range);
    let f2 = evaluate_soft_particle_fade(124.0, 100.0, range);
    let f3 = evaluate_soft_particle_fade(140.0, 100.0, range);
    assert!(f1 > 0.0 && f1 < f2 && f2 < f3 && f3 < 1.0);

    // Ambient weather soft-particle helper
    assert_eq!(
        recommended_weather_soft_particle_params(AmbientWeatherMode::SnowBlizzard, 0.0),
        (0.0, 0.0)
    );
    assert_eq!(
        recommended_weather_soft_particle_params(AmbientWeatherMode::SnowBlizzard, f32::NAN),
        (0.0, 0.0)
    );
    assert_eq!(
        recommended_weather_soft_particle_params(AmbientWeatherMode::SnowBlizzard, 1.0),
        (
            DEFAULT_WEATHER_SOFT_PARTICLE_RANGE_UU,
            DEFAULT_WEATHER_NEAR_FADE_START_UU,
        )
    );
}

#[test]
fn wgsl_shader_sources_preserve_fog_decal_soft_particle_and_syntax_invariants() {
    let quad = quad_shader_wgsl();
    let weather = weather_subuv_shader_wgsl();
    let phaselock = phaselock_shader_wgsl();

    for (name, src) in [
        ("QUAD_SHADER", quad),
        ("WEATHER_SUBUV_SHADER", weather),
        ("PHASELOCK_SHADER", phaselock),
    ] {
        // Balanced braces and parentheses
        let mut braces = 0i32;
        let mut parens = 0i32;
        for ch in src.chars() {
            match ch {
                '{' => braces += 1,
                '}' => braces -= 1,
                '(' => parens += 1,
                ')' => parens -= 1,
                _ => {}
            }
            assert!(braces >= 0, "{name}: unbalanced closing brace");
            assert!(parens >= 0, "{name}: unbalanced closing paren");
        }
        assert_eq!(braces, 0, "{name}: unclosed brace");
        assert_eq!(parens, 0, "{name}: unclosed paren");

        // All three shaders implement BL2 INV_LN2 + exp2 height fog
        assert!(src.contains("INV_LN2"), "{name} must define INV_LN2");
        assert!(src.contains("exp2("), "{name} must use exp2 height fog");
        assert!(src.contains("SLAB_BOTTOM_Z"), "{name} must support classic slab fog");
    }

    assert!(quad.contains("fn eval_height_fog_transmittance"));
    assert!(quad.contains("fn eval_decal_lighting"));
    assert!(quad.contains("fn eval_soft_particle_fade"));
    assert!(quad.contains("fn fs_main("));
    assert!(quad.contains("fn fs_alpha("));
    assert!(weather.contains("fn eval_height_fog_transmittance"));
    assert!(weather.contains("fn eval_soft_particle_fade"));
    assert!(weather.contains("fn fs_weather("));
    assert!(weather.contains("fn fs_screen_splat("));
    assert!(phaselock.contains("fn eval_phaselock_fog_transmittance"));
    assert!(phaselock.contains("fn fs_phaselock("));
}
