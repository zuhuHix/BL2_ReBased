//! Wave 38 pure-CPU synthetic CI E2E suite for `terrain_draw.rs` exact BL2 `z_view` classic slab,
//! `raw_ue3_units` `exp2`, sun-directional phase scattering, `skip_inline_fog`, BasePass 4.0 vs
//! additive 16.0 HDR headroom, NaN/Inf resilience, and WGSL layout invariants.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Zero `wgpu` dependency, zero raw trig/transcendentals
//! outside `ow_core::num`, zero N6 float formatters, synthetic fixtures only.

use ow_core::num::{exp_f64, ln_f64, pow_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_host::frame::{Mat4, perspective_reverse_z_infinite, view_matrix};
use ow_host::render::{FogLayerParams, FogParams};
use ow_host::terrain_draw::{
    TERRAIN_BASEPASS_HDR_CEILING, TERRAIN_FOG_INV_LN2, TERRAIN_FOG_SLAB_BOTTOM_Z,
    TERRAIN_FRAME_UNIFORM_BYTES, TERRAIN_HDR_SAFETY_CEILING, TERRAIN_LAYER_PARAMS_BYTES,
    TERRAIN_SHADOW_UNIFORM_BYTES, TerrainCameraUniform, TerrainCombinedFog, TerrainDrawError,
    TerrainFrameFogOptions, TerrainLightingUniform, apply_terrain_fog_sun_inscatter,
    eval_terrain_classic_slab_transmittance, eval_terrain_combined_height_fog,
    eval_terrain_exp_fog_transmittance, eval_terrain_hdr_composite,
    extract_terrain_camera_forward, pack_frame_uniforms, pack_frame_uniforms_with_options,
    pack_frame_uniforms_with_twilight_and_occlusion, terrain_shadow_wgsl_source,
    terrain_wgsl_source,
};

fn read_f32_le(bytes: &[u8], offset: usize) -> f32 {
    let mut arr = [0u8; 4];
    arr.copy_from_slice(&bytes[offset..offset + 4]);
    f32::from_le_bytes(arr)
}

fn wide_fov_camera_looking_plus_x(eye: [f32; 3]) -> TerrainCameraUniform {
    let view = view_matrix(eye, Rotator::default()).expect("finite view_matrix");
    let proj = perspective_reverse_z_infinite(110.0, 16.0 / 9.0, 10.0).expect("finite proj");
    TerrainCameraUniform {
        view_proj: proj.mul(&view),
        camera_pos: eye,
    }
}

fn base_fog_lighting() -> TerrainLightingUniform {
    TerrainLightingUniform {
        sun_direction: [1.0, 0.0, 0.2],
        sun_color: [1.0, 0.95, 0.85],
        sky_upper: [0.3, 0.4, 0.6],
        sky_lower: [0.2, 0.2, 0.25],
        exposure: 1.0,
        fog_color: [0.35, 0.50, 0.72],
        fog_start: 200.0,
        fog_end: 4_000.0,
        fog_max_opacity: 0.92,
        fog_height: 1_500.0,
        fog_height_falloff: 0.000_25,
        fog_density: 0.000_8,
        fog_inscatter_strength: 0.0,
        fog_is_slab: true,
        fog_extinction_distance: 50_000.0,
        fog_secondary: None,
        rim_color: None,
    }
}

#[test]
fn z_view_classic_slab_matches_wide_fov_depth_plane_without_euclidean_seam() {
    let cam = wide_fov_camera_looking_plus_x([0.0, 0.0, 100.0]);
    let fwd = extract_terrain_camera_forward(&cam.view_proj)
        .expect("perspective view_proj must yield unit camera forward");
    assert!((fwd[0] - 1.0).abs() < 1e-5, "expected +X forward, got {fwd:?}");
    assert!(fwd[1].abs() < 1e-5, "expected zero Y forward, got {fwd:?}");
    assert!(fwd[2].abs() < 1e-5, "expected zero Z forward, got {fwd:?}");

    let mut lighting = base_fog_lighting();
    lighting.fog_is_slab = true;
    lighting.fog_start = 200.0;
    lighting.fog_height = 1_200.0;
    lighting.fog_density = 0.000_75;
    lighting.fog_inscatter_strength = 0.0;

    let opts = TerrainFrameFogOptions::default();

    // Two fragments at identical camera-forward depth z_view = 2000 uu:
    // center has euclid = 2000 uu, wide-FOV edge has euclid = sqrt(2000^2 + 2400^2) ~= 3124 uu.
    let center_pos = [2_000.0, 0.0, 100.0];
    let edge_pos = [2_000.0, 2_400.0, 100.0];
    let fog_center = eval_terrain_combined_height_fog(&cam, &lighting, center_pos, opts);
    let fog_edge = eval_terrain_combined_height_fog(&cam, &lighting, edge_pos, opts);

    assert!(
        (fog_center.transmittance - fog_edge.transmittance).abs() < 1e-6,
        "classic slab fog must depend on camera-forward z_view, not Euclidean dist: center={} edge={}",
        fog_center.transmittance,
        fog_edge.transmittance
    );
    for k in 0..3 {
        assert!(
            (fog_center.inscatter[k] - fog_edge.inscatter[k]).abs() < 1e-6,
            "classic slab inscatter channel {k} must match across wide FOV: center={} edge={}",
            fog_center.inscatter[k],
            fog_edge.inscatter[k]
        );
    }

    // Prove Euclidean distance WOULD have diverged significantly at the wide-FOV edge.
    let euclid_edge = sqrt_f64(2_000.0 * 2_000.0 + 2_400.0 * 2_400.0) as f32;
    let t_euclid = eval_terrain_classic_slab_transmittance(
        100.0,
        0.0,
        euclid_edge,
        TERRAIN_FOG_SLAB_BOTTOM_Z,
        lighting.fog_height,
        lighting.fog_start,
        lighting.fog_density,
        lighting.fog_extinction_distance,
    );
    assert!(
        (fog_edge.transmittance - t_euclid).abs() > 0.10,
        "z_view transmittance ({}) must meaningfully differ from Euclidean ({}) at wide FOV",
        fog_edge.transmittance,
        t_euclid
    );

    // Exact 1/ln(2) inscattering scale on single classic slab:
    for k in 0..3 {
        let expected_insc =
            TERRAIN_FOG_INV_LN2 * (1.0 - fog_center.transmittance) * lighting.fog_color[k];
        assert!(
            (fog_center.inscatter[k] - expected_insc).abs() < 1e-5,
            "classic slab inscatter must use INV_LN2 on channel {k}: got={} expected={}",
            fog_center.inscatter[k],
            expected_insc
        );
    }

    // ExtinctionDistance forces T = 0.0 when path >= extinction_distance.
    let t_ext = eval_terrain_classic_slab_transmittance(
        100.0,
        0.0,
        5_000.0,
        TERRAIN_FOG_SLAB_BOTTOM_Z,
        1_200.0,
        200.0,
        0.000_2,
        4_000.0,
    );
    assert_eq!(t_ext, 0.0, "ExtinctionDistance must force T = 0.0");

    // Legacy linear distance fog (density == 0) also uses camera-forward z_view.
    let mut lin = lighting;
    lin.fog_density = 0.0;
    lin.fog_is_slab = false;
    lin.fog_start = 500.0;
    lin.fog_end = 3_500.0;
    lin.fog_max_opacity = 0.8;
    let lin_center = eval_terrain_combined_height_fog(&cam, &lin, center_pos, opts);
    let lin_edge = eval_terrain_combined_height_fog(&cam, &lin, edge_pos, opts);
    assert!(
        (lin_center.transmittance - lin_edge.transmittance).abs() < 1e-6,
        "linear fallback fog must use z_view: center={} edge={}",
        lin_center.transmittance,
        lin_edge.transmittance
    );
}

#[test]
fn dual_disjoint_classic_slabs_match_inv_ln2_front_to_back_ordering() {
    let cam_high = wide_fov_camera_looking_plus_x([0.0, 0.0, 800.0]);
    let cam_low = wide_fov_camera_looking_plus_x([0.0, 0.0, 200.0]);

    let mut lighting = base_fog_lighting();
    lighting.fog_is_slab = true;
    lighting.fog_color = [0.20, 0.40, 0.80]; // upper slab [500, 1200]
    lighting.fog_height = 1_200.0;
    lighting.fog_start = 100.0;
    lighting.fog_density = 0.000_6;
    lighting.fog_extinction_distance = 40_000.0;
    lighting.fog_secondary = Some(FogLayerParams {
        color: [0.80, 0.35, 0.15], // lower slab [-262144, 500]
        start: 100.0,
        max_opacity: 1.0,
        height: 500.0,
        height_falloff: 0.0,
        density: 0.001_0,
        is_slab: true,
        extinction_distance: 40_000.0,
    });

    let opts = TerrainFrameFogOptions::default();
    let target_low = [1_600.0, 0.0, 100.0];
    let res_from_high = eval_terrain_combined_height_fog(&cam_high, &lighting, target_low, opts);

    let t_top = eval_terrain_classic_slab_transmittance(
        800.0,
        100.0 - 800.0,
        1_600.0,
        500.0,
        1_200.0,
        100.0,
        0.000_6,
        40_000.0,
    );
    let t_bot = eval_terrain_classic_slab_transmittance(
        800.0,
        100.0 - 800.0,
        1_600.0,
        TERRAIN_FOG_SLAB_BOTTOM_Z,
        500.0,
        100.0,
        0.001_0,
        40_000.0,
    );
    assert!((res_from_high.transmittance - t_top * t_bot).abs() < 1e-6);
    for k in 0..3 {
        let expected = TERRAIN_FOG_INV_LN2
            * ((1.0 - t_top) * lighting.fog_color[k]
                + t_top * (1.0 - t_bot) * [0.80, 0.35, 0.15][k]);
        assert!(
            (res_from_high.inscatter[k] - expected).abs() < 1e-5,
            "dual slab eye_z >= h_bot channel {k}: got={} expected={}",
            res_from_high.inscatter[k],
            expected
        );
    }

    // Reverse ray (eye below h_bot looking up into upper slab): bottom slab is nearer.
    let target_high = [1_600.0, 0.0, 900.0];
    let res_from_low = eval_terrain_combined_height_fog(&cam_low, &lighting, target_high, opts);
    assert!(
        res_from_low.inscatter[0] > res_from_low.inscatter[2],
        "camera inside warm lower slab looking up should weight lower slab in front: {:?}",
        res_from_low.inscatter
    );
}

#[test]
fn raw_ue3_units_exp2_exponential_height_fog_matches_render_shaders_formula() {
    let eye_z = 500.0_f32;
    let frag_z = 900.0_f32;
    let dz = frag_z - eye_z;
    let euclid_dist = 3_200.0_f32;
    let start_dist = 200.0_f32;
    let density = 0.08_f32; // raw UE3 FogDensity (~0.02..0.2)
    let height = 300.0_f32;
    let height_falloff = 0.20_f32; // raw UE3 FogHeightFalloff (~0.2)
    let max_opacity = 0.85_f32;

    let t_raw = eval_terrain_exp_fog_transmittance(
        eye_z,
        dz,
        euclid_dist,
        start_dist,
        density,
        height,
        height_falloff,
        max_opacity,
        true,
    );

    // Independent reference calculation matching render/shaders.rs::eval_exp_fog_transmittance (raw_ue3_units = true).
    let ln2 = std::f64::consts::LN_2;
    let d0 = f64::from(density) * 0.001;
    let hf = f64::from(height_falloff) * 0.001;
    let d_cam = d0 * exp_f64(-(hf * (f64::from(eye_z) - f64::from(height))) * ln2);
    let x = f64::from(dz) * hf;
    let i_line = (1.0 - exp_f64(-x * ln2)) / x;
    let tau = (f64::from(euclid_dist) - f64::from(start_dist)) * d_cam * i_line;
    let expected_raw = (exp_f64(-tau * ln2).max(1.0 - f64::from(max_opacity))) as f32;

    assert!(
        (t_raw - expected_raw).abs() < 1e-6,
        "raw_ue3_units exp2 transmittance mismatch: got={} expected={}",
        t_raw,
        expected_raw
    );
    assert!(
        t_raw > 0.15 && t_raw < 0.99,
        "raw_ue3_units test point should be in non-trivial mid-transmittance range: {t_raw}"
    );

    // Calibrated 1/uu mode (`raw_ue3_units = false`) does NOT scale `height_falloff` by 0.001,
    // so 200 uu above `height` with `height_falloff = 0.20` decays density to ~0 (`T ~= 1.0`),
    // whereas at `eye_z == height` (`dz = 0`) unscaled `density = 0.08` saturates to the
    // `1.0 - max_opacity = 0.15` floor while `raw_ue3_units = true` stays in mid-range.
    let t_cal_above = eval_terrain_exp_fog_transmittance(
        eye_z,
        dz,
        euclid_dist,
        start_dist,
        density,
        height,
        height_falloff,
        max_opacity,
        false,
    );
    assert!(
        t_cal_above > 0.999,
        "calibrated 1/uu mode 200 uu above height at falloff=0.20 should decay to ~1.0, got {t_cal_above}"
    );
    assert!(
        (t_cal_above - t_raw).abs() > 0.08,
        "raw_ue3_units=true ({t_raw}) and false ({t_cal_above}) must clearly diverge"
    );

    let t_cal_at_plane = eval_terrain_exp_fog_transmittance(
        height,
        0.0,
        2_200.0,
        200.0,
        density,
        height,
        height_falloff,
        max_opacity,
        false,
    );
    assert!(
        (t_cal_at_plane - (1.0 - max_opacity)).abs() < 1e-6,
        "calibrated 1/uu mode at plane with density=0.08 should hit max_opacity floor 0.15, got {t_cal_at_plane}"
    );

    // Horizontal ray limit (dz = 0 -> x -> 0 -> i_line = ln(2)) must stay smooth and finite.
    let t_horiz = eval_terrain_exp_fog_transmittance(
        height,
        0.0,
        2_200.0,
        200.0,
        density,
        height,
        height_falloff,
        max_opacity,
        true,
    );
    let expected_horiz = exp_f64(-(2_000.0 * d0 * ln2) * ln2) as f32;
    assert!(
        (t_horiz - expected_horiz).abs() < 1e-4,
        "raw_ue3_units horizontal limit mismatch: got={} expected={}",
        t_horiz,
        expected_horiz
    );

    // Combined fog threads raw_ue3_units cleanly through primary exp fog.
    let cam = wide_fov_camera_looking_plus_x([0.0, 0.0, eye_z]);
    let mut lighting = base_fog_lighting();
    lighting.fog_is_slab = false;
    lighting.fog_start = start_dist;
    lighting.fog_density = density;
    lighting.fog_height = height;
    lighting.fog_height_falloff = height_falloff;
    lighting.fog_max_opacity = max_opacity;

    let dist_xy = sqrt_f64(f64::from(euclid_dist) * f64::from(euclid_dist) - f64::from(dz) * f64::from(dz)) as f32;
    let combined_raw = eval_terrain_combined_height_fog(
        &cam,
        &lighting,
        [dist_xy, 0.0, frag_z],
        TerrainFrameFogOptions {
            raw_ue3_units: true,
            ..TerrainFrameFogOptions::default()
        },
    );
    assert!(
        (combined_raw.transmittance - t_raw).abs() < 1e-5,
        "combined fog with raw_ue3_units=true must match direct exp2 eval: got={} expected={}",
        combined_raw.transmittance,
        t_raw
    );
}

#[test]
fn sun_directional_phase_scattering_boosts_sunward_rays_and_leaves_anti_sun_untouched() {
    let base_insc = [0.18, 0.26, 0.42];
    let t_total = 0.45_f32;
    let sun_dir = [1.0, 0.0, 0.0];
    let strength = 0.75_f32;

    let sunward = apply_terrain_fog_sun_inscatter(base_insc, t_total, [1.0, 0.0, 0.0], sun_dir, strength);
    let anti_sun = apply_terrain_fog_sun_inscatter(base_insc, t_total, [-1.0, 0.0, 0.0], sun_dir, strength);
    let perp = apply_terrain_fog_sun_inscatter(base_insc, t_total, [0.0, 1.0, 0.0], sun_dir, strength);
    let disabled = apply_terrain_fog_sun_inscatter(base_insc, t_total, [1.0, 0.0, 0.0], sun_dir, 0.0);
    let zero_sun = apply_terrain_fog_sun_inscatter(base_insc, t_total, [1.0, 0.0, 0.0], [0.0; 3], strength);

    // Anti-sun, perpendicular, strength=0, and zero sun_dir are exact zero-ops.
    assert_eq!(anti_sun, base_insc);
    assert_eq!(perp, base_insc);
    assert_eq!(disabled, base_insc);
    assert_eq!(zero_sun, base_insc);

    // Sunward ray receives warm Mie/horizon boost (R boost > G boost > B boost).
    let dr = sunward[0] - base_insc[0];
    let dg = sunward[1] - base_insc[1];
    let db = sunward[2] - base_insc[2];
    assert!(dr > 0.15 && dg > 0.10 && db > 0.08, "expected strong sunward boost: {sunward:?}");
    assert!(dr > dg && dg > db, "warm tint must boost R > G > B: dr={dr} dg={dg} db={db}");

    // Independent phase check matching render/shaders.rs::apply_fog_sun_inscatter at cos_theta = 0.8:
    let view_diag = [0.8_f32, 0.6_f32, 0.0_f32]; // unit, horizon (z = 0)
    let diag = apply_terrain_fog_sun_inscatter(base_insc, t_total, view_diag, sun_dir, strength);
    let phase = (pow_f64(0.8, 2.5) * 0.65 + pow_f64(0.8, 10.0) * 0.85).clamp(0.0, 1.5);
    let base_luma: f64 = 0.2126 * 0.18 + 0.7152 * 0.26 + 0.0722 * 0.42;
    let amp = base_luma.max((1.0 - 0.45) * 0.12) * f64::from(strength) * phase * 1.0;
    let expected_r = (0.18 + 1.18 * amp) as f32;
    assert!(
        (diag[0] - expected_r).abs() < 1e-5,
        "sun scatter phase formula mismatch: got={} expected={}",
        diag[0],
        expected_r
    );

    // Horizon ray (z=0) has stronger scatter than high-elevation ray at the same sun angle.
    let elevated_sun = [0.6, 0.0, 0.8];
    let horiz_ray = apply_terrain_fog_sun_inscatter(base_insc, t_total, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], strength);
    let steep_ray = apply_terrain_fog_sun_inscatter(base_insc, t_total, elevated_sun, elevated_sun, strength);
    assert!(
        horiz_ray[0] > steep_ray[0],
        "horizon_bias must weight horizon rays above steep zenith rays: horiz={} steep={}",
        horiz_ray[0],
        steep_ray[0]
    );

    // End-to-end via eval_terrain_combined_height_fog: looking toward sun vs opposite sun.
    let cam = wide_fov_camera_looking_plus_x([0.0, 0.0, 100.0]);
    let mut toward_sun_light = base_fog_lighting();
    toward_sun_light.sun_direction = [1.0, 0.0, 0.0];
    toward_sun_light.fog_inscatter_strength = 0.65;
    let mut away_sun_light = toward_sun_light;
    away_sun_light.sun_direction = [-1.0, 0.0, 0.0];

    let f_toward = eval_terrain_combined_height_fog(
        &cam,
        &toward_sun_light,
        [2_000.0, 0.0, 100.0],
        TerrainFrameFogOptions::default(),
    );
    let f_away = eval_terrain_combined_height_fog(
        &cam,
        &away_sun_light,
        [2_000.0, 0.0, 100.0],
        TerrainFrameFogOptions::default(),
    );
    assert_eq!(f_toward.transmittance, f_away.transmittance);
    assert!(
        f_toward.inscatter[0] > f_away.inscatter[0] + 0.10,
        "combined terrain fog must boost sunward inscatter: toward={:?} away={:?}",
        f_toward.inscatter,
        f_away.inscatter
    );
}

#[test]
fn skip_inline_fog_suppresses_fog_and_packs_uniform_flags_cleanly() {
    let cam = wide_fov_camera_looking_plus_x([0.0, 0.0, 100.0]);
    let mut lighting = base_fog_lighting();
    lighting.fog_inscatter_strength = 0.8;

    let active = eval_terrain_combined_height_fog(
        &cam,
        &lighting,
        [2_500.0, 0.0, 100.0],
        TerrainFrameFogOptions {
            skip_inline_fog: false,
            ..TerrainFrameFogOptions::default()
        },
    );
    assert!(active.transmittance < 0.5, "active fog should attenuate strongly: {}", active.transmittance);

    let skipped = eval_terrain_combined_height_fog(
        &cam,
        &lighting,
        [2_500.0, 0.0, 100.0],
        TerrainFrameFogOptions {
            skip_inline_fog: true,
            ..TerrainFrameFogOptions::default()
        },
    );
    assert_eq!(skipped.transmittance, 1.0);
    assert_eq!(skipped.inscatter, [0.0; 3]);

    // Uniform packing byte offsets: backward-compatible offsets 232 (twilight) & 236 (sun_occluded),
    // plus additive offsets 240..252 (cam_fwd), 252 (raw_ue3_units), 256 (skip_inline_fog).
    let packed = pack_frame_uniforms_with_options(
        &cam,
        &lighting,
        TerrainFrameFogOptions {
            twilight_weight: 0.625,
            sun_occluded: true,
            raw_ue3_units: true,
            skip_inline_fog: true,
            camera_forward_override: None,
        },
    )
    .expect("valid uniform packing");
    assert_eq!(packed.len(), TERRAIN_FRAME_UNIFORM_BYTES);
    assert!((read_f32_le(&packed, 232) - 0.625).abs() < 1e-6);
    assert_eq!(read_f32_le(&packed, 236), 1.0);
    assert!((read_f32_le(&packed, 240) - 1.0).abs() < 1e-5);
    assert!(read_f32_le(&packed, 244).abs() < 1e-5);
    assert!(read_f32_le(&packed, 248).abs() < 1e-5);
    assert_eq!(read_f32_le(&packed, 252), 1.0);
    assert_eq!(read_f32_le(&packed, 256), 1.0);

    // Legacy pack helpers keep raw_ue3_units = 0.0 and skip_inline_fog = 0.0.
    let legacy = pack_frame_uniforms(&cam, &lighting).expect("legacy pack_frame_uniforms");
    assert_eq!(read_f32_le(&legacy, 252), 0.0);
    assert_eq!(read_f32_le(&legacy, 256), 0.0);

    let legacy_occ =
        pack_frame_uniforms_with_twilight_and_occlusion(&cam, &lighting, 0.25, true)
            .expect("legacy pack with occlusion");
    assert!((read_f32_le(&legacy_occ, 232) - 0.25).abs() < 1e-6);
    assert_eq!(read_f32_le(&legacy_occ, 236), 1.0);
    assert_eq!(read_f32_le(&legacy_occ, 252), 0.0);
    assert_eq!(read_f32_le(&legacy_occ, 256), 0.0);

    // FogParams::disabled() yields raw_ue3_units = false and skip_inline_fog = false.
    let from_disabled = TerrainFrameFogOptions::from_fog_params(&FogParams::disabled());
    assert!(!from_disabled.raw_ue3_units);
    assert!(!from_disabled.skip_inline_fog);
    assert_eq!(from_disabled.twilight_weight, 0.0);
}

#[test]
fn basepass_4_0_vs_additive_16_0_hdr_headroom_is_preserved() {
    let white = [1.0, 1.0, 1.0];
    let no_fog = TerrainCombinedFog::default();

    // BasePass alone clamps strictly at 4.0 even when SkyLight + static fill exceeds 4.0.
    let bp_only = eval_terrain_hdr_composite(white, [12.0, 6.0, 2.5], [0.0; 3], no_fog);
    assert_eq!(bp_only, [TERRAIN_BASEPASS_HDR_CEILING, TERRAIN_BASEPASS_HDR_CEILING, 2.5]);

    // Additive DominantDirectionalLight + DynamicLights rises cleanly above 4.0 up to 16.0.
    let sunlit = eval_terrain_hdr_composite(white, [5.0, 5.0, 5.0], [7.5, 4.0, 1.0], no_fog);
    assert_eq!(sunlit, [11.5, 8.0, 5.0]);

    // Extreme additive + fog inscatter clamps cleanly at finite 16.0 safety ceiling.
    let extreme_fog = TerrainCombinedFog {
        transmittance: 0.8,
        inscatter: [10.0, 25.0, 1.0],
    };
    let extreme = eval_terrain_hdr_composite(white, [10.0, 10.0, 10.0], [30.0, 10.0, 2.0], extreme_fog);
    assert_eq!(extreme[0], TERRAIN_HDR_SAFETY_CEILING);
    assert_eq!(extreme[1], TERRAIN_HDR_SAFETY_CEILING);
    assert!(
        extreme[2] > 4.0 && extreme[2] <= TERRAIN_HDR_SAFETY_CEILING,
        "channel B must preserve HDR headroom without crushing to 4.0: {}",
        extreme[2]
    );
}

#[test]
fn nan_and_inf_inputs_degrade_safely_without_panics_or_non_finite_output() {
    // Non-finite Mat4 fails extract_terrain_camera_forward cleanly.
    let mut bad_vp = Mat4::IDENTITY;
    bad_vp.cols[0][3] = f32::NAN;
    assert_eq!(extract_terrain_camera_forward(&bad_vp), None);
    assert_eq!(extract_terrain_camera_forward(&Mat4::IDENTITY), None);

    // Classic slab & exp fog return finite [0, 1] transmittance on NaN/Inf.
    let t_slab_nan = eval_terrain_classic_slab_transmittance(
        f32::NAN,
        f32::INFINITY,
        f32::NAN,
        TERRAIN_FOG_SLAB_BOTTOM_Z,
        1_000.0,
        0.0,
        0.01,
        10_000.0,
    );
    assert!(t_slab_nan.is_finite() && (0.0..=1.0).contains(&t_slab_nan));

    for raw in [false, true] {
        let t_exp_nan = eval_terrain_exp_fog_transmittance(
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            0.0,
            f32::NAN,
            0.0,
            f32::INFINITY,
            1.0,
            raw,
        );
        assert!(t_exp_nan.is_finite() && (0.0..=1.0).contains(&t_exp_nan));
    }

    // Sun inscatter sanitizes NaN/Inf/negative inputs cleanly.
    let insc_nan = apply_terrain_fog_sun_inscatter(
        [f32::NAN, f32::INFINITY, -5.0],
        f32::NAN,
        [f32::NAN, 0.0, 0.0],
        [f32::INFINITY, 0.0, 0.0],
        f32::NAN,
    );
    assert_eq!(insc_nan, [0.0, 0.0, 0.0]);

    // Combined fog and HDR composite sanitize NaN/Inf cleanly.
    let bad_cam = TerrainCameraUniform {
        view_proj: bad_vp,
        camera_pos: [f32::NAN, 0.0, 0.0],
    };
    let mut bad_light = base_fog_lighting();
    bad_light.fog_density = f32::NAN;
    bad_light.fog_color = [f32::INFINITY, -1.0, f32::NAN];
    let bad_fog = eval_terrain_combined_height_fog(
        &bad_cam,
        &bad_light,
        [f32::INFINITY, 0.0, 0.0],
        TerrainFrameFogOptions::default(),
    );
    assert!(bad_fog.transmittance.is_finite());
    assert!(bad_fog.inscatter.iter().all(|c| c.is_finite() && *c >= 0.0));

    let bad_hdr = eval_terrain_hdr_composite(
        [f32::NAN, 1.0, f32::INFINITY],
        [f32::INFINITY, -2.0, 1.0],
        [1.0, f32::NAN, f32::INFINITY],
        TerrainCombinedFog {
            transmittance: f32::NAN,
            inscatter: [f32::INFINITY, f32::NAN, -3.0],
        },
    );
    assert!(bad_hdr.iter().all(|c| c.is_finite() && *c >= 0.0 && *c <= TERRAIN_HDR_SAFETY_CEILING));

    // Uniform packer refuses non-finite twilight_weight and camera_forward_override.
    let ok_cam = wide_fov_camera_looking_plus_x([0.0, 0.0, 0.0]);
    let ok_light = base_fog_lighting();
    assert!(matches!(
        pack_frame_uniforms_with_options(
            &ok_cam,
            &ok_light,
            TerrainFrameFogOptions {
                twilight_weight: f32::NAN,
                ..TerrainFrameFogOptions::default()
            },
        ),
        Err(TerrainDrawError::NonFiniteData(_))
    ));
    assert!(matches!(
        pack_frame_uniforms_with_options(
            &ok_cam,
            &ok_light,
            TerrainFrameFogOptions {
                camera_forward_override: Some([1.0, f32::INFINITY, 0.0]),
                ..TerrainFrameFogOptions::default()
            },
        ),
        Err(TerrainDrawError::NonFiniteData(_))
    ));

    // Also verify ln_f64 reference sanity (ensures ow_core::num import is exercised cleanly).
    let inv_ln2_ref = (1.0 / ln_f64(2.0)) as f32;
    assert!((TERRAIN_FOG_INV_LN2 - inv_ln2_ref).abs() < 1e-6);
}

#[test]
fn wgsl_shader_syntax_and_16_byte_uniform_invariants() {
    assert_eq!(TERRAIN_FRAME_UNIFORM_BYTES, 272);
    assert_eq!(TERRAIN_FRAME_UNIFORM_BYTES % 16, 0);
    assert_eq!(TERRAIN_LAYER_PARAMS_BYTES % 16, 0);
    assert_eq!(TERRAIN_SHADOW_UNIFORM_BYTES % 16, 0);

    let wgsl = terrain_wgsl_source();
    for needle in [
        "cam_fwd_raw_ue3: vec4<f32>,",
        "fog_ctrl: vec4<f32>,",
        "const INV_LN2: f32 = 1.44269504;",
        "const TERRAIN_HDR_SAFETY_CEILING: f32 = 16.0;",
        "fn apply_terrain_fog_sun_inscatter(",
        "fn eval_classic_slab_transmittance(",
        "z_view: f32,",
        "fn eval_exp_fog_transmittance(",
        "raw_ue3_units: bool,",
        "let raw_ue3_exp = frame.cam_fwd_raw_ue3.w > 0.5;",
        "let skip_inline_fog = frame.fog_ctrl.x > 0.5;",
        "let base_pass = clamp(safe_albedo * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));",
        "var lit = clamp(base_pass + safe_albedo * additive_light, vec3<f32>(0.0), vec3<f32>(16.0));",
        "clamp(diffuse_add, vec3<f32>(0.0), vec3<f32>(16.0))",
    ] {
        assert!(wgsl.contains(needle), "terrain WGSL missing expected invariant: {needle}");
    }

    for (label, src) in [
        ("terrain_wgsl_source", wgsl),
        ("terrain_shadow_wgsl_source", terrain_shadow_wgsl_source()),
    ] {
        let mut brace_depth = 0i32;
        let mut paren_depth = 0i32;
        for ch in src.chars() {
            match ch {
                '{' => brace_depth += 1,
                '}' => {
                    brace_depth -= 1;
                    assert!(brace_depth >= 0, "{label} has unmatched closing brace");
                }
                '(' => paren_depth += 1,
                ')' => {
                    paren_depth -= 1;
                    assert!(paren_depth >= 0, "{label} has unmatched closing paren");
                }
                _ => {}
            }
        }
        assert_eq!(brace_depth, 0, "{label} has unbalanced braces");
        assert_eq!(paren_depth, 0, "{label} has unbalanced parens");
    }
}
