//! Wave 23B #2 end-to-end synthetic regression tests covering:
//! 1. `ink.rs`: `InkDistanceProfile` & `evaluate_ink_distance_weight` (monotonicity, C1 Hermite
//!    bounds, `NaN`/`Inf`/inverted-range safety, and `#1393` Sobel kernel bit-identity).
//! 2. `postprocess.rs`: `PostProcessVolumeTarget` & `PostProcessVolumeBlender` (0.35 s smooth
//!    exponential indoor/outdoor crossfade, framerate independence across 30/60/120/240 Hz &
//!    jittered dt, mid-fade re-targeting, instant snap, `NaN`/`Inf`/zero-dt guards, `ResolveParams`
//!    352-byte layout & `#1408` dual-octave bloom non-regression).
//! 3. `material.rs`: defensive finite UV/emissive guards (`sanitize_uv_scale`,
//!    `sanitize_emissive_rgb`, `SkyInputs`, `MasterWorldColorizeParams`, `MasterRocksParams`,
//!    `MasterIglooWallsParams`, `extract_master_gun_params_with_masks`) + exact `#1393`
//!    16/16 `TerrainComponent` lightmap UV border regression check.
//! 4. Compile-time `Send + Sync` thread-safety bounds across all new and hardened types.
//!
//! All fixtures are 100% synthetic (AGENTS.md rule 9); no game install or GPU is required.
//! AI-assisted (Antigravity / remote zuhuPC worker).

use ow_core::DetMap;
use ow_core::num::exp_f64;
use ow_host::ink::{
    DEFAULT_INK_FAR_FADE_END_UU, DEFAULT_INK_FAR_FLOOR, DEFAULT_INK_NEAR_FADE_START_UU,
    INK_PARAMS_BYTES, INK_PASS_PARAMS_BYTES, InkDistanceProfile, WILLOW_INK_SKY_DEPTH_UU,
    WILLOW_INK_SMOOTHSTEP_LO, WILLOW_INK_TEXEL_OFFSET, eval_willow_ink_edge,
    eval_willow_ink_factor_exact, evaluate_ink_distance_weight, willow_ink_tap_stride,
};
use ow_host::lighting::PostProcessSettings;
use ow_host::material::{
    MASTER_IGLOO_WALLS_PATH, MASTER_ROCKS_PATH, MAX_SAFE_UV_SCALE, MasterGunGpuParams,
    MasterIglooWallsParams, MasterRocksParams, MasterWorldColorizeParams, MaterialInfo,
    MaterialShadingHints, SkyInputs, StaticComponentMask, compute_terrain_lightmap_uv_scale_bias,
    extract_master_gun_params_with_masks, resolve_master_igloo_walls_params,
    resolve_master_rocks_params, sanitize_emissive_rgb, sanitize_uv_scale,
};
use ow_host::postprocess::{
    BL2_VIGNETTE_BRIGHTNESS, BLOOM_WIDE_BLUR_STEP_SCALE, DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT,
    DEFAULT_PP_VOLUME_BLEND_DURATION_SECS, PostProcessConfig, PostProcessVolumeBlender,
    PostProcessVolumeTarget, bloom_mip_sizes, bloom_wide_step_scale_for_kernel,
    dual_octave_bloom_weights, pack_resolve_params, postprocess_wgsl_sources,
};
use ow_host::scene::{MaterialStatus, SceneMaterial};

fn assert_send_sync<T: Send + Sync + 'static>() {}

fn empty_scene_material() -> SceneMaterial {
    SceneMaterial {
        class: String::from("Engine.MaterialInstanceConstant"),
        parent: None,
        textures: Vec::new(),
        two_sided: None,
        status: MaterialStatus::Read,
    }
}

// ---------------------------------------------------------------------------
// 1. Thread-safety (`Send + Sync`) compile-time assertions
// ---------------------------------------------------------------------------

#[test]
fn wave23_types_are_send_and_sync() {
    assert_send_sync::<InkDistanceProfile>();
    assert_send_sync::<PostProcessVolumeTarget>();
    assert_send_sync::<PostProcessVolumeBlender>();
    assert_send_sync::<MasterRocksParams>();
    assert_send_sync::<MasterIglooWallsParams>();
    assert_send_sync::<MasterWorldColorizeParams>();
    assert_send_sync::<MasterGunGpuParams>();
    assert_send_sync::<MaterialShadingHints>();
}

// ---------------------------------------------------------------------------
// 2. Comic Ink Distance Attenuation (`ink.rs`)
// ---------------------------------------------------------------------------

#[test]
fn ink_distance_profile_default_endpoints_and_monotonicity() {
    let profile = InkDistanceProfile::default();
    assert_eq!(profile.near_fade_start_uu, DEFAULT_INK_NEAR_FADE_START_UU);
    assert_eq!(profile.far_fade_end_uu, DEFAULT_INK_FAR_FADE_END_UU);
    assert_eq!(profile.far_floor, DEFAULT_INK_FAR_FLOOR);

    // Free function matches default profile bit-identically across key distances.
    for d in [0.0f32, 250.0, 2000.0, 3500.0, 5000.0, 8000.0, 25_000.0] {
        assert_eq!(
            evaluate_ink_distance_weight(d).to_bits(),
            profile.evaluate_ink_distance_weight(d).to_bits(),
            "free function must match InkDistanceProfile::default() at {d} uu"
        );
    }

    // Crisp 1.0 up to near_fade_start_uu.
    for d in [-100.0f32, 0.0, 1.0, 500.0, profile.near_fade_start_uu - 0.1, profile.near_fade_start_uu] {
        assert_eq!(profile.evaluate_ink_distance_weight(d), 1.0);
    }

    // Exact C1 Hermite midpoint = 0.5 * (1.0 + far_floor).
    let mid = 0.5 * (profile.near_fade_start_uu + profile.far_fade_end_uu);
    assert!((profile.evaluate_ink_distance_weight(mid) - 0.5).abs() < 1e-6);

    // Clean far_floor past far_fade_end_uu (distant snowy peaks / Sanctuary skyline).
    for d in [profile.far_fade_end_uu, profile.far_fade_end_uu + 1.0, 20_000.0, 65_000.0, 1_000_000.0] {
        assert_eq!(profile.evaluate_ink_distance_weight(d), 0.0);
    }

    // Dense monotonic non-increasing sweep across 0..=70_000 uu.
    let mut prev = 1.0f32;
    for step in 0..=700 {
        let d = step as f32 * 100.0;
        let w = profile.evaluate_ink_distance_weight(d);
        assert!(w.is_finite() && (0.0..=1.0).contains(&w), "out of bounds at {d}: {w}");
        assert!(
            w <= prev + 1e-7,
            "ink weight must be monotonically non-increasing: d={d}, w={w}, prev={prev}"
        );
        prev = w;
    }
}

#[test]
fn ink_distance_profile_custom_floor_and_nan_inf_safety() {
    let custom = InkDistanceProfile::new(1500.0, 6500.0, 0.18);
    assert_eq!(custom.evaluate_ink_distance_weight(0.0), 1.0);
    assert_eq!(custom.evaluate_ink_distance_weight(1500.0), 1.0);
    let mid = custom.evaluate_ink_distance_weight(4000.0);
    assert!((mid - 0.59).abs() < 1e-6, "midpoint should be 0.5*(1+0.18)=0.59, got {mid}");
    assert_eq!(custom.evaluate_ink_distance_weight(6500.0), 0.18);
    assert_eq!(custom.evaluate_ink_distance_weight(50_000.0), 0.18);

    // Non-finite distances stay finite and strictly within [far_floor, 1.0].
    assert_eq!(custom.evaluate_ink_distance_weight(f32::NAN), 0.18);
    assert_eq!(custom.evaluate_ink_distance_weight(f32::INFINITY), 0.18);
    assert_eq!(custom.evaluate_ink_distance_weight(f32::NEG_INFINITY), 1.0);

    // Degenerate / inverted / NaN profile parameters sanitize cleanly.
    let broken = InkDistanceProfile::new(f32::NAN, -500.0, f32::INFINITY);
    let clean = broken.sanitized();
    assert!(clean.near_fade_start_uu.is_finite());
    assert!(clean.far_fade_end_uu.is_finite());
    assert!(clean.near_fade_start_uu < clean.far_fade_end_uu);
    assert!(clean.far_fade_end_uu <= WILLOW_INK_SKY_DEPTH_UU);
    assert!((0.0..=1.0).contains(&clean.far_floor));

    let inverted = InkDistanceProfile::new(9000.0, 2000.0, 2.5);
    let inv_clean = inverted.sanitized();
    assert!(inv_clean.far_fade_end_uu > inv_clean.near_fade_start_uu);
    assert_eq!(inv_clean.far_floor, 1.0);
    assert_eq!(inverted.evaluate_ink_distance_weight(12_000.0), 1.0);

    // Edge attenuation helper guards non-finite edges cleanly.
    assert_eq!(custom.attenuate_edge(f32::NAN, 500.0), 0.0);
    assert_eq!(custom.attenuate_edge(f32::INFINITY, 500.0), 0.0);
    assert!((custom.attenuate_edge(0.8, 1000.0) - 0.8).abs() < 1e-6);
    assert!((custom.attenuate_edge(0.8, 10_000.0) - 0.8 * 0.18).abs() < 1e-6);
}

#[test]
fn ink_1393_sobel_kernel_and_layout_defaults_unchanged() {
    // Preserve #1393 1080p 2px tap stride, proportional scaling across 720p..4K (Wave 38,
    // UNVERIFIED vs live BL2 720p), smoothstep floor 0.10, and uniform buffer byte sizes.
    assert_eq!(WILLOW_INK_TEXEL_OFFSET, 2);
    assert_eq!(WILLOW_INK_SMOOTHSTEP_LO, 0.10);
    assert_eq!(INK_PARAMS_BYTES, 32);
    assert_eq!(INK_PASS_PARAMS_BYTES, 48);
    assert_eq!(willow_ink_tap_stride(1280, 720), (1, 1));
    assert_eq!(willow_ink_tap_stride(1920, 1080), (2, 2));
    assert_eq!(willow_ink_tap_stride(2560, 1440), (3, 3));
    assert_eq!(willow_ink_tap_stride(3840, 2160), (4, 4));

    // Flat plane produces exact 0.0 edge; sharp silhouette hits exact 1.0 edge & 0.0 factor.
    let flat = eval_willow_ink_edge(500.0, [500.0; 8], 1.0);
    assert_eq!(flat, 0.0);
    let silhouette = eval_willow_ink_edge(
        500.0,
        [500.0, 500.0, 2500.0, 500.0, 2500.0, 500.0, 500.0, 2500.0],
        1.0,
    );
    assert_eq!(silhouette, 1.0);
    let factor = eval_willow_ink_factor_exact(
        500.0,
        [500.0, 500.0, 2500.0, 500.0, 2500.0, 500.0, 500.0, 2500.0],
        1.0,
    );
    assert_eq!(factor, 0.0);
}

// ---------------------------------------------------------------------------
// 3. Indoor/Outdoor PostProcessVolume Smooth Crossfade Blender (`postprocess.rs`)
// ---------------------------------------------------------------------------

fn outdoor_pandora_target() -> PostProcessVolumeTarget {
    PostProcessVolumeTarget {
        scene_highlights: [1.05, 1.02, 0.98],
        scene_midtones: [1.00, 1.02, 1.08],
        scene_shadows: [-0.01, 0.00, 0.02],
        bloom_scale: 1.15,
        dof_focus_distance: 4200.0,
        vignette_intensity: 0.85,
        lut_weight: 1.0,
    }
}

fn indoor_shack_target() -> PostProcessVolumeTarget {
    PostProcessVolumeTarget {
        scene_highlights: [0.88, 0.84, 0.78],
        scene_midtones: [1.14, 1.06, 0.94],
        scene_shadows: [0.04, 0.02, -0.01],
        bloom_scale: 0.65,
        dof_focus_distance: 900.0,
        vignette_intensity: 0.45,
        lut_weight: 0.35,
    }
}

fn moxxis_bar_target() -> PostProcessVolumeTarget {
    PostProcessVolumeTarget {
        scene_highlights: [1.22, 0.86, 1.10],
        scene_midtones: [1.08, 0.92, 1.12],
        scene_shadows: [0.05, -0.02, 0.04],
        bloom_scale: 1.45,
        dof_focus_distance: 1400.0,
        vignette_intensity: 0.70,
        lut_weight: 0.80,
    }
}

#[test]
fn pp_volume_blender_exponential_convergence_snap_and_retarget() {
    let outdoor = outdoor_pandora_target();
    let indoor = indoor_shack_target();
    let moxxi = moxxis_bar_target();

    let mut blender = PostProcessVolumeBlender::new(outdoor);
    assert!((blender.blend_duration_secs() - DEFAULT_PP_VOLUME_BLEND_DURATION_SECS).abs() < 1e-6);
    assert_eq!(blender.blend_duration_secs(), 0.35);
    assert_eq!(blender.current(), outdoor);
    assert!(blender.is_settled(1e-6));

    // Transition outdoor -> Claptrap's Shack interior; verify 1-tau exact analytical progress.
    blender.set_target(indoor);
    assert!(!blender.is_settled(1e-3));
    let at_one_tau = blender.update(0.35);
    let expected_alpha = (1.0 - exp_f64(-1.0)) as f32;
    let expected = PostProcessVolumeTarget::lerp(outdoor, indoor, expected_alpha);
    assert!(
        at_one_tau.max_delta(&expected) < 1e-3,
        "at dt = 1 tau (0.35 s), expected {expected:?}, got {at_one_tau:?}"
    );

    // Mid-fade re-target to Moxxi's bar: no jump at dt=0, smooth convergence thereafter.
    let before_retarget = blender.current();
    blender.set_target(moxxi);
    assert_eq!(blender.update(0.0), before_retarget);
    let mut prev_dist = blender.current().max_delta(&moxxi);
    for _ in 0..240 {
        blender.update(1.0 / 60.0);
        let dist = blender.current().max_delta(&moxxi);
        assert!(dist <= prev_dist + 1e-4, "distance to target must monotonically decrease");
        prev_dist = dist;
    }
    assert!(
        blender.is_settled(0.05),
        "after 4.0 s (~11.4 tau), blender should be settled near target; delta={}",
        blender.current().max_delta(&moxxi)
    );

    // Instant snap (level load / fast travel).
    blender.snap_to(outdoor);
    assert_eq!(blender.current(), outdoor);
    assert_eq!(blender.target(), outdoor);
    assert!(blender.is_settled(0.0));
}

#[test]
fn pp_volume_blender_is_framerate_independent() {
    let outdoor = outdoor_pandora_target();
    let indoor = indoor_shack_target();
    let total_secs = 0.70f32; // exactly 2 * tau

    let run_fixed = |fps: u32| -> PostProcessVolumeTarget {
        let mut b = PostProcessVolumeBlender::new(outdoor);
        b.set_target(indoor);
        let steps = (total_secs * fps as f32).round() as u32;
        let dt = total_secs / steps as f32;
        for _ in 0..steps {
            b.update(dt);
        }
        b.current()
    };

    let r30 = run_fixed(30);
    let r60 = run_fixed(60);
    let r120 = run_fixed(120);
    let r240 = run_fixed(240);

    // Also run a jittered/variable frame-time sequence summing to exact 0.70 s.
    let mut b_var = PostProcessVolumeBlender::new(outdoor);
    b_var.set_target(indoor);
    let dts = [0.004f32, 0.033, 0.011, 0.050, 0.008, 0.094, 0.150, 0.025, 0.325];
    let sum: f32 = dts.iter().sum();
    assert!((sum - total_secs).abs() < 1e-6);
    for dt in dts {
        b_var.update(dt);
    }
    let r_var = b_var.current();

    // Every channel (including 4200 -> 900 uu DOF_FocusDistance) agrees across all frame rates.
    for (label, sample) in [("30Hz", r30), ("60Hz", r60), ("120Hz", r120), ("240Hz", r240)] {
        let delta = sample.max_delta(&r_var);
        assert!(
            delta < 2e-2,
            "framerate independence mismatch for {label} vs variable dt: delta={delta}, sample={sample:?}, var={r_var:?}"
        );
        // Tight relative check on normalized 0..1 fields.
        assert!((sample.bloom_scale - r_var.bloom_scale).abs() < 1e-4);
        assert!((sample.vignette_intensity - r_var.vignette_intensity).abs() < 1e-4);
        assert!((sample.lut_weight - r_var.lut_weight).abs() < 1e-4);
        for c in 0..3 {
            assert!((sample.scene_highlights[c] - r_var.scene_highlights[c]).abs() < 1e-4);
            assert!((sample.scene_midtones[c] - r_var.scene_midtones[c]).abs() < 1e-4);
            assert!((sample.scene_shadows[c] - r_var.scene_shadows[c]).abs() < 1e-4);
        }
    }
}

#[test]
fn pp_volume_blender_nan_inf_zero_dt_guards_and_1408_layout_preservation() {
    let poisoned = PostProcessVolumeTarget {
        scene_highlights: [f32::NAN, f32::INFINITY, -10.0],
        scene_midtones: [f32::NEG_INFINITY, 0.0, 99.0],
        scene_shadows: [f32::NAN, 5.0, -5.0],
        bloom_scale: f32::NAN,
        dof_focus_distance: f32::INFINITY,
        vignette_intensity: f32::NAN,
        lut_weight: -3.0,
    };
    let mut blender = PostProcessVolumeBlender::with_blend_duration(poisoned, f32::NAN);
    assert_eq!(blender.blend_duration_secs(), DEFAULT_PP_VOLUME_BLEND_DURATION_SECS);
    let cur = blender.current();
    assert!(cur.scene_highlights.iter().all(|v| v.is_finite() && (0.1..=4.0).contains(v)));
    assert!(cur.scene_midtones.iter().all(|v| v.is_finite() && (0.25..=4.0).contains(v)));
    assert!(cur.scene_shadows.iter().all(|v| v.is_finite() && (-1.0..=1.0).contains(v)));
    assert!(cur.bloom_scale.is_finite() && (0.0..=4.0).contains(&cur.bloom_scale));
    assert!(cur.dof_focus_distance.is_finite() && cur.dof_focus_distance >= 0.0);
    assert!(cur.vignette_intensity.is_finite() && (0.0..=1.0).contains(&cur.vignette_intensity));
    assert!(cur.lut_weight.is_finite() && (0.0..=1.0).contains(&cur.lut_weight));

    // Zero, negative, NaN, and Inf dt must be exact bit-identical no-ops.
    blender.set_target(indoor_shack_target());
    let snap = blender.current();
    for bad_dt in [0.0f32, -0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(blender.update(bad_dt), snap, "bad dt {bad_dt} must be a strict no-op");
    }

    // Zero blend duration snaps immediately on the next positive dt.
    blender.set_blend_duration(0.0);
    assert_eq!(blender.update(1.0 / 60.0), indoor_shack_target());

    // Huge finite dt settles cleanly without NaN/Inf.
    blender.set_blend_duration(0.35);
    blender.set_target(outdoor_pandora_target());
    assert_eq!(blender.update(1e6), outdoor_pandora_target());

    // Applying to PostProcessConfig preserves #1408 dual-octave bloom defaults & 352-byte ResolveParams.
    let mut cfg = PostProcessConfig::hdr(PostProcessSettings::default());
    let wide_weight_before = cfg.wide_bloom_weight;
    let wide_enabled_before = cfg.wide_bloom_enabled;
    PostProcessVolumeTarget::default().apply_to_config(&mut cfg);
    assert_eq!(cfg.wide_bloom_weight, wide_weight_before);
    assert_eq!(cfg.wide_bloom_enabled, wide_enabled_before);
    assert_eq!(cfg.wide_bloom_weight, DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    assert!((cfg.vignette_brightness - BL2_VIGNETTE_BRIGHTNESS).abs() < 1e-6);

    // #1408 dual-octave bloom invariants remain 100% bit-identical.
    let (qw, ww) = dual_octave_bloom_weights(DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    assert!((qw + ww - 1.0).abs() < 1e-6);
    assert_eq!(dual_octave_bloom_weights(0.0), (1.0, 0.0));
    assert_eq!(bloom_mip_sizes(1280, 720), ((320, 180), (160, 90)));
    assert_eq!(bloom_wide_step_scale_for_kernel(16.0), BLOOM_WIDE_BLUR_STEP_SCALE);
    assert!((bloom_wide_step_scale_for_kernel(200.0) - 2.15).abs() < 1e-6);

    // ResolveParams remains strictly 352 bytes and all 4 WGSL sources stay intact.
    let packed = pack_resolve_params((1280, 720), 3.0, &cfg, false);
    assert_eq!(packed.len(), 352);
    let wgsl = postprocess_wgsl_sources();
    assert_eq!(wgsl.len(), 4);
    assert!(wgsl.iter().all(|(_, src)| !src.is_empty()));
}

// ---------------------------------------------------------------------------
// 4. Material Defensive Hardening & `#1393` Terrain Lightmap Border Regression
// ---------------------------------------------------------------------------

#[test]
fn material_1393_terrain_lightmap_uv_border_invariant_bit_identical() {
    // Exact UE3 FTerrainComponent border = max(res, 4), total = s * res + 2 * border + 1
    // across res = 16, 8, 4, 1 (matching 16/16 Glacial_P TerrainComponents from #1393).
    let cases = [
        ([0.5f32, 0.25], [0.125f32, 0.5], 0i32, 0i32, 16i32, 16i32, 16i32),
        ([0.25f32, 0.5], [0.25f32, 0.125], 16i32, 32i32, 32i32, 16i32, 8i32),
        ([1.0f32, 1.0], [0.0f32, 0.0], 8i32, 4i32, 24i32, 24i32, 4i32),
        ([0.5f32, 0.5], [0.0f32, 0.25], 0i32, 0i32, 50i32, 50i32, 1i32),
    ];
    for (cs, cb, x0, y0, sx, sy, raw_res) in cases {
        let got = compute_terrain_lightmap_uv_scale_bias(cs, cb, x0, y0, sx, sy, raw_res);
        let res = f64::from(raw_res.max(1));
        let border = res.max(4.0);
        let tw = f64::from(sx) * res + 2.0 * border + 1.0;
        let th = f64::from(sy) * res + 2.0 * border + 1.0;
        let su = f64::from(cs[0]) * (res / tw);
        let sv = f64::from(cs[1]) * (res / th);
        let bu = f64::from(cb[0]) + f64::from(cs[0]) * ((border + 0.5) / tw) - f64::from(x0) * su;
        let bv = f64::from(cb[1]) + f64::from(cs[1]) * ((border + 0.5) / th) - f64::from(y0) * sv;
        let expected = [su as f32, sv as f32, bu as f32, bv as f32];
        for i in 0..4 {
            assert_eq!(
                got[i].to_bits(),
                expected[i].to_bits(),
                "#1393 terrain lightmap UV component {i} drifted for res={raw_res}"
            );
        }
        // Verify patch corners (x0, y0) and (x0+sx, y0+sy) map strictly inside [cb, cb + cs].
        let u_min = x0 as f32 * got[0] + got[2];
        let u_max = (x0 + sx) as f32 * got[0] + got[2];
        let v_min = y0 as f32 * got[1] + got[3];
        let v_max = (y0 + sy) as f32 * got[1] + got[3];
        assert!(u_min > cb[0] && u_max < cb[0] + cs[0]);
        assert!(v_min > cb[1] && v_max < cb[1] + cs[1]);
    }

    // Invalid / zero / non-finite inputs safely return identity fallback [1, 1, 0, 0].
    assert_eq!(
        compute_terrain_lightmap_uv_scale_bias([0.5, 0.5], [0.0, 0.0], 0, 0, 0, 16, 16),
        [1.0, 1.0, 0.0, 0.0]
    );
    assert_eq!(
        compute_terrain_lightmap_uv_scale_bias([f32::NAN, 0.5], [0.0, 0.0], 0, 0, 16, 16, 16),
        [1.0, 1.0, 0.0, 0.0]
    );
    assert_eq!(
        compute_terrain_lightmap_uv_scale_bias([0.5, 0.5], [f32::INFINITY, 0.0], 0, 0, 16, 16, 16),
        [1.0, 1.0, 0.0, 0.0]
    );
}

#[test]
fn material_finite_uv_emissive_and_shader_param_hardening() {
    // 1. sanitize_uv_scale: bit-identical for normal values, guards NaN/Inf/near-zero/extreme.
    assert_eq!(sanitize_uv_scale([2.5, -4.0], [1.0, 1.0]), [2.5, -4.0]);
    assert_eq!(sanitize_uv_scale([f32::NAN, f32::INFINITY], [3.0, 4.0]), [3.0, 4.0]);
    assert_eq!(sanitize_uv_scale([0.0, 1e-6], [2.0, 2.0]), [2.0, 2.0]);
    assert_eq!(
        sanitize_uv_scale([1e30, -1e30], [1.0, 1.0]),
        [MAX_SAFE_UV_SCALE, -MAX_SAFE_UV_SCALE]
    );
    assert_eq!(sanitize_uv_scale([f32::NAN, 0.0], [f32::NAN, 0.0]), [1.0, 1.0]);

    // 2. sanitize_emissive_rgb: bit-identical for valid HDR drives, guards NaN/Inf/negatives/spikes.
    assert_eq!(sanitize_emissive_rgb([0.5, 4.2, 12.0]), [0.5, 4.2, 12.0]);
    assert_eq!(sanitize_emissive_rgb([f32::NAN, -2.0, f32::INFINITY]), [0.0, 0.0, 0.0]);
    assert_eq!(sanitize_emissive_rgb([100.0, 0.0, f32::NEG_INFINITY]), [64.0, 0.0, 0.0]);

    // 3. SkyInputs::column guards non-finite time_of_day.
    let sky_ok = SkyInputs::new("Synth.Strip".into(), "Synth.Clouds".into(), 128.0, 1.0, 1.0, 1.0);
    assert_eq!(sky_ok.column(), 0.5);
    let mut sky_nan = sky_ok.clone();
    sky_nan.time_of_day = f32::NAN;
    assert_eq!(sky_nan.column(), 0.0);
    let mut sky_inf = sky_ok;
    sky_inf.time_of_day = f32::INFINITY;
    assert_eq!(sky_inf.column(), 0.0);

    // 4. MasterWorldColorizeParams::evaluate never emits NaN/Inf on poisoned masks/fields.
    let colorize = MasterWorldColorizeParams {
        masks_texture: None,
        highlights_intensity: f32::NAN,
        shadows_intensity: f32::INFINITY,
        midtone_a: [f32::NAN, 0.5, 0.5],
        hilight_a: [1.0, f32::INFINITY, 0.8],
        shadow_a: [0.1, 0.1, f32::NEG_INFINITY],
        midtone_b: [0.5, 0.5, 0.5],
        hilight_b: [0.8, 0.8, 0.8],
        shadow_b: [0.2, 0.2, 0.2],
        midtone_c: [0.6, 0.6, 0.6],
        hilight_c: [0.9, 0.9, 0.9],
        shadow_c: [0.1, 0.1, 0.1],
    };
    let col_out = colorize.evaluate([f32::NAN, f32::INFINITY, 0.0], [f32::NAN, 0.5, f32::INFINITY]);
    assert!(col_out.iter().all(|c| c.is_finite()), "colorize output must be finite: {col_out:?}");

    // 5. MasterRocksParams guards NaN/Inf UV scales, masks, and vertex-paint blending.
    let mut rocks_info = MaterialInfo::empty();
    rocks_info.base = Some(MASTER_ROCKS_PATH.into());
    rocks_info.vectors = vec![
        ("p_Diff_UVMod".into(), [1e30, 0.0, 0.0, 0.0]),
        ("p_Normal_UVMod".into(), [f32::NAN, 2.0, 0.0, 0.0]),
    ];
    rocks_info.scalars = vec![
        ("p_SnowUVScale".into(), f32::INFINITY),
        ("p_SnowNoiseUVScale".into(), 0.0),
    ];
    let mut rocks = resolve_master_rocks_params(&empty_scene_material(), &rocks_info)
        .expect("MasterRocksParams should resolve");
    assert_eq!(rocks.diff_uv_mod, [MAX_SAFE_UV_SCALE, 1.0]);
    assert_eq!(rocks.normal_uv_mod, [1.0, 1.0]);
    assert_eq!(rocks.snow_uv_scale, 1.0);
    assert_eq!(rocks.snow_noise_uv_scale, 1.0);
    rocks.snow_uv_scale = f32::NAN;
    rocks.snow_noise_uv_scale = f32::INFINITY;
    rocks.slope_exponent = f32::NAN;
    rocks.slope_scale = f32::INFINITY;
    rocks.snow_noise_mod = [f32::NAN, f32::INFINITY];
    rocks.vertex_paint_noise_mod = [f32::INFINITY, f32::NAN];
    assert_eq!(rocks.snow_world_uv([f32::NAN, 100.0]), [0.0, 0.0]);
    assert_eq!(rocks.noise_world_uv([100.0, f32::INFINITY]), [0.0, 0.0]);
    let sm = rocks.snow_mask(f32::NAN, f32::INFINITY);
    assert!(sm.is_finite() && (0.0..=1.0).contains(&sm));
    let vm = rocks.vertex_paint_mask(f32::NAN, f32::NEG_INFINITY);
    assert!(vm.is_finite() && (0.0..=1.0).contains(&vm));
    let (bd, bn) = rocks.blend_vertex_paint(
        [f32::NAN, 0.2, 0.3],
        [0.4, f32::INFINITY, 0.6],
        [0.0, f32::NAN, 1.0],
        [f32::INFINITY, 0.0, 1.0],
        f32::NAN,
        f32::INFINITY,
    );
    assert!(bd.iter().all(|c| c.is_finite()));
    assert!(bn.iter().all(|c| c.is_finite()));

    // 6. MasterIglooWallsParams guards Inf/Inf division and NaN/Inf UV scales & emissives.
    let mut igloo_info = MaterialInfo::empty();
    igloo_info.base = Some(MASTER_IGLOO_WALLS_PATH.into());
    igloo_info.vectors = vec![
        ("p_DiffuseUVScale".into(), [1e30, 1e30, 0.0, 0.0]),
        ("p_InternalGlowColor".into(), [0.4, 0.8, 1.0, 1.0]),
    ];
    let igloo = resolve_master_igloo_walls_params(
        MASTER_IGLOO_WALLS_PATH,
        &empty_scene_material(),
        &igloo_info,
    )
    .expect("MasterIglooWallsParams should resolve");
    assert_eq!(igloo.diffuse_uv_scale, [MAX_SAFE_UV_SCALE, MAX_SAFE_UV_SCALE]);
    let diff = igloo.evaluate_diffuse([f32::NAN, 0.5, f32::INFINITY], [0.4, f32::NAN, 0.4]);
    assert!(diff.iter().all(|c| c.is_finite()));
    let em = igloo.evaluate_emissive(
        [f32::INFINITY, 0.8, 1.0],
        [f32::NAN, 0.2, 0.2],
        [1.0, f32::INFINITY, 1.0],
        f32::INFINITY,
        f32::INFINITY,
        [1.0, f32::NAN, 1.0, f32::INFINITY],
    );
    assert!(em.iter().all(|c| c.is_finite() && (0.0..=4.0).contains(c)), "em={em:?}");

    // 7. extract_master_gun_params_with_masks ignores poisoned caller emissive & falls back cleanly.
    let named = DetMap::new();
    let scalars = vec![("p_EmissiveScale".into(), 2.0)];
    let vectors = vec![
        ("p_DColor".into(), [0.5, 0.5, 0.5, 1.0]),
        ("p_EmissiveColor".into(), [0.25, 0.5, 1.0, 1.0]),
    ];
    let masks = vec![("p_WeapClassSelect".into(), StaticComponentMask::new(true, false, false, false))];
    let gun = extract_master_gun_params_with_masks(
        Some("Common_Materials.Weapons.Master_Gun"),
        &named,
        &scalars,
        &vectors,
        &masks,
        [f32::NAN, 1.0, 0.0],
    )
    .expect("MasterGunGpuParams should resolve");
    assert_eq!(gun.emissive_color, [0.5, 1.0, 2.0]);
}
