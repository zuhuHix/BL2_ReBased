//! Wave 39: Pure-CPU synthetic CI tests for BL2 quadratic `Bloom_Scale^2` composite gain,
//! wide-octave veiling-glare shadow-floor protection, brightpass thresholding, `ResolveParams`
//! 352-byte ABI, `BL2_BLOOM_SCREEN_BLEND_THRESHOLD = 10.0`, and NaN/Inf resilience.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Strict Clean-Room Policy (`AGENTS.md` Rules 1-11):
//! - Uses 100% invented synthetic HDR values and pure-CPU helpers (zero `wgpu` calls, zero game
//!   payloads, zero hardcoded coordinates).
//! - Host-calibrated wide-octave bloom weight (`DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT = 0.35`) and
//!   veiling-glare floor thresholds (`WIDE_BLOOM_VEIL_FLOOR_LOW` / `WIDE_BLOOM_VEIL_FLOOR_HIGH`)
//!   are **UNVERIFIED** against a live running `Borderlands2.exe` session.

use ow_core::num::pow_f32;
use ow_host::lighting::PostProcessSettings;
use ow_host::postprocess::{
    BL2_BLOOM_SCREEN_BLEND_THRESHOLD, BL2_TONEMAPPER_RANGE, BLOOM_COMPOSITE_SCALE_GAIN,
    DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT, MAX_EFFECTIVE_BLOOM_SCALE, PostProcessConfig, ResolveParams,
    WIDE_BLOOM_VEIL_FLOOR_HIGH, WIDE_BLOOM_VEIL_FLOOR_LOW, dual_octave_bloom_weights,
    eval_bl2_bloom_composite_scale, eval_bloom_attenuation, eval_bloom_gather_weight,
    eval_tonemap_customizable_channel_params, eval_wide_bloom_veiling_factor, pack_bloom_params,
    pack_resolve_params, postprocess_wgsl_sources,
};

fn read_word(bytes: &[u8], idx: usize) -> f32 {
    let off = idx * 4;
    f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

/// Evaluates a synthetic 1D horizontal 7-tap Gaussian blur matching WGSL `fs_blur` weights
/// (`0.1964825502`, `2 * 0.2969069647`, `2 * 0.0944703978`, `2 * 0.0103813624`) on a 1D luminance
/// strip with clamp-to-edge boundaries.
fn blur_1d_strip(src: &[f32], step: f32) -> Vec<f32> {
    let n = src.len();
    if n == 0 {
        return Vec::new();
    }
    let sample = |x: f32| -> f32 {
        let clamped = x.clamp(0.0, (n - 1) as f32);
        let i0 = clamped.floor() as usize;
        let i1 = (i0 + 1).min(n - 1);
        let frac = clamped - i0 as f32;
        src[i0] * (1.0 - frac) + src[i1] * frac
    };
    let o1 = step * 1.411_764_7;
    let o2 = step * 3.294_117_6;
    let o3 = step * 5.176_470_6;
    let mut out = vec![0.0f32; n];
    for (i, dst) in out.iter_mut().enumerate() {
        let x = i as f32;
        let mut sum = sample(x) * 0.196_482_55;
        sum += (sample(x + o1) + sample(x - o1)) * 0.296_906_96;
        sum += (sample(x + o2) + sample(x - o2)) * 0.094_470_4;
        sum += (sample(x + o3) + sample(x - o3)) * 0.010_381_362;
        *dst = sum.max(0.0);
    }
    out
}

#[test]
fn resolve_params_352_bytes_screen_blend_10_and_quadratic_bloom_scale() {
    // 1. ABI lock: ResolveParams is strictly 352 bytes and BL2_BLOOM_SCREEN_BLEND_THRESHOLD == 10.0.
    assert_eq!(std::mem::size_of::<ResolveParams>(), 352);
    assert_eq!(BL2_BLOOM_SCREEN_BLEND_THRESHOLD, 10.0);
    assert_eq!(BLOOM_COMPOSITE_SCALE_GAIN, 1.0);

    // 2. Quadratic BL2 net bloom scale (TBloomGather * FUberPostProcessBlend = Bloom_Scale^2):
    //    sub-unity cooked scales (0.35, 0.4, 0.5, 0.6) attenuate bloom cleanly while 1.0 stays
    //    exact 1.0 and extreme scales clamp to MAX_EFFECTIVE_BLOOM_SCALE (2.0).
    assert!((eval_bl2_bloom_composite_scale(0.35) - 0.1225).abs() < 1e-5);
    assert!((eval_bl2_bloom_composite_scale(0.40) - 0.16).abs() < 1e-5);
    assert!((eval_bl2_bloom_composite_scale(0.50) - 0.25).abs() < 1e-5);
    assert!((eval_bl2_bloom_composite_scale(0.60) - 0.36).abs() < 1e-5);
    assert!((eval_bl2_bloom_composite_scale(1.00) - 1.00).abs() < 1e-6);
    assert!((eval_bl2_bloom_composite_scale(1.20) - 1.44).abs() < 1e-5);
    assert_eq!(
        eval_bl2_bloom_composite_scale(3.00),
        MAX_EFFECTIVE_BLOOM_SCALE
    );

    // 3. PostProcessConfig preserves linear effective_bloom_scale() readout while packing
    //    quadratic effective_bloom_composite_scale() into ResolveParams word 7 (flags.w)
    //    and BL2_BLOOM_SCREEN_BLEND_THRESHOLD (10.0) into word 67 (live_grade.w).
    let mut settings = PostProcessSettings::default();
    settings.enable_bloom = true;
    settings.bloom_scale = 0.5;
    settings.bloom_threshold = 1.0;
    let cfg = PostProcessConfig::hdr(settings);
    assert!((cfg.effective_bloom_scale() - 0.5).abs() < 1e-6);
    assert!((cfg.effective_bloom_composite_scale() - 0.25).abs() < 1e-6);
    assert_eq!(cfg.effective_bloom_screen_blend_threshold(), 10.0);

    let packed = pack_resolve_params((1280, 720), 10.0, &cfg, false);
    assert_eq!(packed.len(), 352);
    for idx in 0..(packed.len() / 4) {
        assert!(
            read_word(&packed, idx).is_finite(),
            "ResolveParams word {idx} must stay finite"
        );
    }
    assert!((read_word(&packed, 7) - 0.25).abs() < 1e-6);
    assert!((read_word(&packed, 67) - 10.0).abs() < 1e-6);
}

#[test]
fn bright_sky_neighboring_dark_shadow_preserves_shadow_floor_with_bounded_veiling_glare() {
    // Synthetic 1D step edge at 1/4-res (64 texels = 256 full-res px):
    //   x in 0..32: bright arctic sky (linear HDR = 1.80, above Bloom_Threshold = 1.0)
    //   x in 32..64: dark shadow trough (linear HDR = 0.03, nopost sRGB ~ 49 u8)
    let threshold = 1.0f32;
    let sky_hdr = 1.80f32;
    let shadow_hdr = 0.03f32;
    let bloom_scale = 0.50f32;

    let sky_w = eval_bloom_gather_weight([sky_hdr, sky_hdr, sky_hdr], threshold);
    let shadow_w = eval_bloom_gather_weight([shadow_hdr, shadow_hdr, shadow_hdr], threshold);
    assert_eq!(shadow_w, 0.0, "dark shadow must produce zero brightpass energy");
    assert!((sky_w - 0.40).abs() < 1e-6);

    let mut gathered_q = vec![0.0f32; 64];
    for v in &mut gathered_q[..32] {
        *v = sky_hdr * sky_w;
    }

    // Quarter-res Gaussian blur (step 1.35) + 1/8-res wide octave (downsampled 2x, step 2.15).
    let blurred_q = blur_1d_strip(&gathered_q, 1.35);
    let mut down_w = vec![0.0f32; 32];
    for i in 0..32 {
        down_w[i] = 0.5 * (blurred_q[2 * i] + blurred_q[2 * i + 1]);
    }
    let blurred_w = blur_1d_strip(&down_w, 2.15);

    // Default dual-octave blend weights stay energy-conserving and keep quarter dominant.
    let (q_def, w_def) = dual_octave_bloom_weights(DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT);
    assert!(((q_def + w_def) - 1.0).abs() < 1e-6);
    assert!(q_def > 0.65 && w_def > 0.25 && w_def < 0.35);

    // Compare shadow-floor luma lift inside the shadow trough (x = 40..56 in 1/4-res = 32..96 px
    // away from the bright sky edge) for Wave 39 calibrated bloom vs legacy linear 0.50 + raw 0.45.
    let atten = eval_bloom_attenuation([shadow_hdr; 3], BL2_BLOOM_SCREEN_BLEND_THRESHOLD);
    assert_eq!(atten, 1.0);
    let base_srgb_u8 =
        eval_tonemap_customizable_channel_params(shadow_hdr, 1.0, BL2_TONEMAPPER_RANGE, 0.0)
            * 255.0;

    let legacy_mix = 0.45f32 / 1.45f32;
    let new_scale = eval_bl2_bloom_composite_scale(bloom_scale);
    let mut max_new_lift = 0.0f32;
    let mut max_legacy_lift = 0.0f32;
    for x in 42..58usize {
        let q_val = blurred_q[x];
        let w_val = blurred_w[x / 2];

        let legacy_bloom = (q_val * (1.0 - legacy_mix) + w_val * legacy_mix) * bloom_scale * atten;
        let legacy_u8 = eval_tonemap_customizable_channel_params(
            shadow_hdr + legacy_bloom,
            1.0,
            BL2_TONEMAPPER_RANGE,
            0.0,
        ) * 255.0;

        let veil_keep = eval_wide_bloom_veiling_factor([w_val; 3]);
        let eff_alpha = w_def * veil_keep;
        let new_bloom = (q_val * (1.0 - eff_alpha) + w_val * eff_alpha) * new_scale * atten;
        let new_u8 = eval_tonemap_customizable_channel_params(
            shadow_hdr + new_bloom,
            1.0,
            BL2_TONEMAPPER_RANGE,
            0.0,
        ) * 255.0;

        max_legacy_lift = max_legacy_lift.max(legacy_u8 - base_srgb_u8);
        max_new_lift = max_new_lift.max(new_u8 - base_srgb_u8);
    }

    assert!(
        max_new_lift < max_legacy_lift,
        "Wave 39 bloom must reduce distant shadow-floor lift vs legacy: new={max_new_lift}, legacy={max_legacy_lift}"
    );
    assert!(
        max_new_lift < 6.0,
        "distant shadow-floor veiling lift must stay tightly bounded (< 6 u8), got {max_new_lift}"
    );

    // Deep inside the shadow trough (wide tail <= WIDE_BLOOM_VEIL_FLOOR_LOW), wide veiling factor
    // drops strictly to 0.0; on bright emitters (>= WIDE_BLOOM_VEIL_FLOOR_HIGH), it stays 1.0.
    assert_eq!(eval_wide_bloom_veiling_factor([0.0, 0.0, 0.0]), 0.0);
    assert_eq!(
        eval_wide_bloom_veiling_factor([WIDE_BLOOM_VEIL_FLOOR_LOW; 3]),
        0.0
    );
    assert_eq!(
        eval_wide_bloom_veiling_factor([WIDE_BLOOM_VEIL_FLOOR_HIGH; 3]),
        1.0
    );
    assert_eq!(eval_wide_bloom_veiling_factor([4.0, 2.0, 0.5]), 1.0);
    let mid_peak = 0.5 * (WIDE_BLOOM_VEIL_FLOOR_LOW + WIDE_BLOOM_VEIL_FLOOR_HIGH);
    let mid_veil = eval_wide_bloom_veiling_factor([mid_peak, 0.0, 0.0]);
    assert!(
        (mid_veil - 0.5).abs() < 1e-5,
        "midpoint veiling factor must be 0.5, got {mid_veil}"
    );
}

#[test]
fn brightpass_thresholding_and_screen_blend_attenuation_invariants() {
    // 1. Strict zero below/at Bloom_Threshold (protects dark shadows and SDR midtones).
    for peak in [0.0f32, 0.03, 0.25, 0.85, 1.0] {
        assert_eq!(
            eval_bloom_gather_weight([peak, peak * 0.5, peak * 0.25], 1.0),
            0.0,
            "peak={peak} <= threshold=1.0 must produce exact 0.0 brightpass weight"
        );
    }

    // 2. Exact BL2 TBloomGather 2.0-wide linear ramp above threshold:
    //    w = clamp((peak - threshold) * 0.5, 0.0, 1.0).
    assert!((eval_bloom_gather_weight([1.5, 0.2, 0.1], 1.0) - 0.25).abs() < 1e-6);
    assert!((eval_bloom_gather_weight([2.0, 0.2, 0.1], 1.0) - 0.50).abs() < 1e-6);
    assert!((eval_bloom_gather_weight([3.0, 0.2, 0.1], 1.0) - 1.00).abs() < 1e-6);
    assert_eq!(eval_bloom_gather_weight([25.0, 12.0, 4.0], 1.0), 1.0);

    // 3. Monotonicity across threshold..threshold+3.0.
    let mut prev = 0.0f32;
    for step in 1..=30 {
        let peak = 1.0 + (step as f32) * 0.1;
        let w = eval_bloom_gather_weight([peak, 0.0, 0.0], 1.0);
        assert!(w >= prev && w <= 1.0);
        prev = w;
    }

    // 4. Screen-blend luminance attenuation uses Rec.601 weights and exp2(-3 * luma) * 10.0.
    let dark_att = eval_bloom_attenuation([0.02, 0.02, 0.02], BL2_BLOOM_SCREEN_BLEND_THRESHOLD);
    let bright_att = eval_bloom_attenuation([2.0, 2.0, 2.0], BL2_BLOOM_SCREEN_BLEND_THRESHOLD);
    let expected_bright = (pow_f32(2.0, -6.0) * 10.0).clamp(0.0, 1.0);
    assert_eq!(dark_att, 1.0);
    assert!((bright_att - expected_bright).abs() < 1e-5);
    assert!(bright_att < 0.20);
}

#[test]
fn bloom_helpers_and_wgsl_sources_are_nan_inf_safe_and_preserve_verified_bl2_stages() {
    // 1. Non-finite and negative resilience across every bloom helper.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, -100.0, 0.0] {
        assert_eq!(eval_bl2_bloom_composite_scale(bad), 0.0);
        assert_eq!(dual_octave_bloom_weights(bad), (1.0, 0.0));
        let v = eval_wide_bloom_veiling_factor([bad, bad, bad]);
        assert!(v.is_finite() && (0.0..=1.0).contains(&v));
        assert_eq!(v, 0.0);
    }
    // Partial NaN in one channel must not poison valid channels in veiling factor.
    assert_eq!(
        eval_wide_bloom_veiling_factor([f32::NAN, 0.10, f32::NEG_INFINITY]),
        1.0
    );

    // 2. Uniform packers stay 100% finite under hostile NaN/Inf inputs.
    let bloom_bytes = pack_bloom_params(
        (0, 0),
        f32::NAN,
        f32::INFINITY,
        [f32::NAN, f32::NEG_INFINITY],
        f32::NAN,
        f32::INFINITY,
    );
    assert_eq!(bloom_bytes.len(), 32);
    for idx in 0..(bloom_bytes.len() / 4) {
        assert!(read_word(&bloom_bytes, idx).is_finite());
    }

    let mut hostile = PostProcessSettings::default();
    hostile.bloom_scale = f32::NAN;
    hostile.bloom_threshold = f32::NEG_INFINITY;
    hostile.bloom_screen_blend_threshold = f32::INFINITY;
    let mut cfg = PostProcessConfig::hdr(hostile);
    cfg.wide_bloom_weight = f32::NAN;
    assert_eq!(
        cfg.effective_wide_bloom_weight(),
        DEFAULT_BLOOM_WIDE_OCTAVE_WEIGHT
    );
    let resolve_bytes = pack_resolve_params((1280, 720), f32::NAN, &cfg, false);
    assert_eq!(resolve_bytes.len(), 352);
    for idx in 0..(resolve_bytes.len() / 4) {
        assert!(read_word(&resolve_bytes, idx).is_finite());
    }

    // 3. WGSL source audit: wide-octave veiling taper wired in BLOOM_SHADER while verified BL2
    //    Tonemapper_Customizable, Vignette_Gray, FLUTBlender, and exp2(-3*luma) stay intact.
    let sources = postprocess_wgsl_sources();
    assert_eq!(sources.len(), 4);
    let bloom_wgsl = &sources[0].1;
    let resolve_wgsl = &sources[2].1;
    assert!(bloom_wgsl.contains("fn fs_bloom_upsample_add("));
    assert!(bloom_wgsl.contains("smoothstep(0.005, 0.050, wide_peak)"));
    assert!(resolve_wgsl.contains("fn tonemap_customizable("));
    assert!(resolve_wgsl.contains("fn apply_bl2_hdr_vignette("));
    assert!(resolve_wgsl.contains("fn apply_flut_blender_grade("));
    assert!(resolve_wgsl.contains("exp2(-3.0 * scene_luma)"));
}
