//! Wave 38 Skinned Character (`anim/gpu.rs`) Exact BL2 HeightFog & Sun-Scattering Parity E2E tests.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Pure-CPU synthetic CI tests (zero `wgpu`, zero raw
//! trig, zero game payloads) verifying that `ow_host::anim::gpu` matches `ow_host::render::shaders`
//! exact BL2 `INV_LN2` sharp-ceiling classic slab, `raw_ue3_units` `exp2`, and directional sun
//! inscattering while preserving `SKINNED_HDR_CEILING = 16.0`, `skip_inline_fog`, and the
//! `140.0 uu` first-person viewmodel near-fog guard.

use ow_core::num::{exp_f64, ln_f64};
use ow_host::anim::gpu::{
    SKINNED_GLOBALS_BYTES, SKINNED_HDR_CEILING, SKINNED_HEIGHT_FOG_INV_LN2,
    SKINNED_HEIGHT_FOG_MIN_DIST_UU, SKINNED_HEIGHT_FOG_SLAB_BOTTOM_Z, SkinnedHeightFogEval,
    apply_skinned_fog_sun_inscatter, apply_skinned_height_fog_hdr,
    eval_skinned_classic_slab_transmittance, eval_skinned_exp_fog_transmittance,
    eval_skinned_height_fog, skinned_shader_wgsl,
};
use ow_host::lighting::{HeightFog, SceneLights};
use ow_host::render::{FogLayerParams, FogParams, HEIGHT_FOG_INV_LN2};

fn assert_near(actual: f32, expected: f32, eps: f32, label: &str) {
    assert!(
        actual.is_finite() && (actual - expected).abs() <= eps,
        "{label}: actual={actual} expected={expected} eps={eps}"
    );
}

#[test]
fn classic_slab_inv_ln2_sharp_ceiling_and_extinction_parity() {
    assert_near(SKINNED_HEIGHT_FOG_INV_LN2, HEIGHT_FOG_INV_LN2, 1e-7, "INV_LN2 constant");
    assert_near(SKINNED_HEIGHT_FOG_SLAB_BOTTOM_Z, -262_144.0, 1e-3, "SLAB_BOTTOM_Z constant");

    let mut fog = FogParams::height_fog([0.24, 0.36, 0.52], 500.0, 0.00025, 4_000.0, 0.0, 1.0, 0.0);
    fog.is_slab = true;
    fog.extinction_distance = 10_000.0;

    // 1. Strictly above sharp slab ceiling (Z = 4001 > 4000): zero fog (no legacy SLAB_TAPER_RATE bleed).
    let above = eval_skinned_height_fog(&fog, [0.0, 0.0, 4_001.0], [3_000.0, 0.0, 4_050.0], [1.0, 0.0, 0.0], false);
    assert_near(above.transmittance, 1.0, 1e-6, "above slab ceiling T");
    assert_eq!(above.inscatter, [0.0; 3], "above slab ceiling must produce zero inscatter");

    // 2. Inside slab below extinction distance: exact T = (1 - density)^(dist - start) and INV_LN2 inscatter.
    let dist = 4_500.0_f32;
    let inside = eval_skinned_height_fog(&fog, [0.0, 0.0, 1_000.0], [dist, 0.0, 1_000.0], [0.0, 0.0, 1.0], false);
    let path = f64::from(dist - 500.0);
    let want_t = exp_f64(path * ln_f64(1.0 - 0.00025)) as f32;
    let want_r = SKINNED_HEIGHT_FOG_INV_LN2 * (1.0 - want_t) * 0.24;
    let want_g = SKINNED_HEIGHT_FOG_INV_LN2 * (1.0 - want_t) * 0.36;
    let want_b = SKINNED_HEIGHT_FOG_INV_LN2 * (1.0 - want_t) * 0.52;
    assert_near(inside.transmittance, want_t, 1e-5, "inside slab T");
    assert_near(inside.inscatter[0], want_r, 1e-4, "inside slab R");
    assert_near(inside.inscatter[1], want_g, 1e-4, "inside slab G");
    assert_near(inside.inscatter[2], want_b, 1e-4, "inside slab B");

    // Parity against render::FogParams::eval_height_fog_transmittance_and_inscatter.
    let (ref_t, ref_insc) = fog.eval_height_fog_transmittance_and_inscatter(1_000.0, 1_000.0, dist);
    assert_near(inside.transmittance, ref_t, 1e-5, "render ref slab T");
    for k in 0..3 {
        assert_near(inside.inscatter[k], ref_insc[k], 1e-4, "render ref slab inscatter");
    }

    // 3. Past ExtinctionDistance: exact T = 0.0 and full INV_LN2 * color inscatter.
    let ext = eval_skinned_height_fog(&fog, [0.0, 0.0, 1_000.0], [12_000.0, 0.0, 1_000.0], [0.0, 0.0, 1.0], false);
    assert_near(ext.transmittance, 0.0, 1e-6, "extinction T");
    assert_near(ext.inscatter[0], SKINNED_HEIGHT_FOG_INV_LN2 * 0.24, 1e-4, "extinction R");
    assert_near(ext.inscatter[1], SKINNED_HEIGHT_FOG_INV_LN2 * 0.36, 1e-4, "extinction G");
    assert_near(ext.inscatter[2], SKINNED_HEIGHT_FOG_INV_LN2 * 0.52, 1e-4, "extinction B");
}

#[test]
fn dual_disjoint_classic_slabs_match_render_fog_parity() {
    let mut fog = FogParams::height_fog([0.18, 0.28, 0.45], 200.0, 0.00018, 6_000.0, 0.0, 1.0, 0.0);
    fog.is_slab = true;
    fog.extinction_distance = 50_000.0;
    fog.secondary = Some(FogLayerParams {
        color: [0.42, 0.30, 0.20],
        start: 100.0,
        max_opacity: 1.0,
        height: 2_500.0,
        height_falloff: 0.0,
        density: 0.00035,
        extinction_distance: 50_000.0,
        is_slab: true,
    });

    // Camera in top slab looking down into bottom slab.
    let eye_top = [0.0, 0.0, 4_000.0];
    let frag_bot = [3_000.0, 0.0, 1_000.0];
    let dz = frag_bot[2] - eye_top[2];
    let dist = ow_core::num::sqrt_f64(3_000.0_f64 * 3_000.0 + f64::from(dz) * f64::from(dz)) as f32;
    let eval_top = eval_skinned_height_fog(&fog, eye_top, frag_bot, [0.0, 0.0, 1.0], false);
    let (ref_t_top, ref_i_top) = fog.eval_height_fog_transmittance_and_inscatter(eye_top[2], frag_bot[2], dist);
    assert_near(eval_top.transmittance, ref_t_top, 1e-5, "dual slab top->bot T");
    for k in 0..3 {
        assert_near(eval_top.inscatter[k], ref_i_top[k], 1e-4, "dual slab top->bot inscatter");
    }

    // Camera in bottom slab looking up into top slab.
    let eye_bot = [0.0, 0.0, 1_000.0];
    let frag_top = [3_000.0, 0.0, 4_000.0];
    let eval_bot = eval_skinned_height_fog(&fog, eye_bot, frag_top, [0.0, 0.0, 1.0], false);
    let (ref_t_bot, ref_i_bot) = fog.eval_height_fog_transmittance_and_inscatter(eye_bot[2], frag_top[2], dist);
    assert_near(eval_bot.transmittance, ref_t_bot, 1e-5, "dual slab bot->top T");
    for k in 0..3 {
        assert_near(eval_bot.inscatter[k], ref_i_bot[k], 1e-4, "dual slab bot->top inscatter");
    }
}

#[test]
fn raw_ue3_units_exp2_and_prescaled_exp_parity() {
    // Direct helper check: raw UE3 units (`density * 0.001`, `height_falloff * 0.001`, `exp2`).
    let eye_z = 1_200.0_f32;
    let frag_z = 2_200.0_f32;
    let dist = 4_000.0_f32;
    let start = 250.0_f32;
    let density = 0.08_f32;
    let height = 1_000.0_f32;
    let falloff = 0.35_f32;
    let max_op = 0.85_f32;

    let t_raw = eval_skinned_exp_fog_transmittance(
        eye_z, frag_z, dist, start, density, height, falloff, max_op, true,
    );
    let ln2 = std::f64::consts::LN_2;
    let d0 = f64::from(density) * 0.001;
    let hf = f64::from(falloff) * 0.001;
    let d_cam = d0 * exp_f64(-(hf * f64::from(eye_z - height)).clamp(-20.0, 20.0) * ln2);
    let x = (f64::from(frag_z - eye_z) * hf).clamp(-20.0, 20.0);
    let i_line = (1.0 - exp_f64(-x * ln2)) / x;
    let tau = f64::from(dist - start) * d_cam * i_line;
    let want_t_raw = (exp_f64(-tau.clamp(0.0, 40.0) * ln2) as f32).max(1.0 - max_op);
    assert_near(t_raw, want_t_raw, 1e-5, "raw_ue3_units exp2 T");

    // End-to-end check with cooked `has_scene_fog = true` via `FogParams::from_scene` matching
    // `FogParams::eval_height_fog_transmittance_and_inscatter`.
    let mut exp_hf = HeightFog::default();
    exp_hf.height = height;
    exp_hf.color = [0.30, 0.38, 0.50];
    exp_hf.brightness = 1.0;
    exp_hf.density = density;
    exp_hf.start_distance = start;
    exp_hf.extinction_distance = 100_000_000.0;
    exp_hf.is_exponential = true;
    exp_hf.height_falloff = Some(falloff);
    exp_hf.max_opacity = Some(max_op);
    let mut scene_lights = SceneLights::default();
    scene_lights.height_fogs.push(exp_hf);
    let mut cooked_fog = FogParams::from_scene(&scene_lights, 1.0);
    cooked_fog.inscatter_strength = 0.0;
    let eye = [0.0, 0.0, eye_z];
    let horiz = ow_core::num::sqrt_f64(f64::from(dist) * f64::from(dist) - f64::from(frag_z - eye_z) * f64::from(frag_z - eye_z)) as f32;
    let frag = [horiz, 0.0, frag_z];
    let cooked_eval = eval_skinned_height_fog(&cooked_fog, eye, frag, [0.0, 0.0, 1.0], false);
    let (ref_t, ref_insc) = cooked_fog.eval_height_fog_transmittance_and_inscatter(eye_z, frag_z, dist);
    assert_near(cooked_eval.transmittance, ref_t, 1e-5, "cooked raw_ue3_units T parity");
    for k in 0..3 {
        assert_near(cooked_eval.inscatter[k], ref_insc[k], 1e-4, "cooked raw_ue3_units inscatter parity");
    }

    // Non-raw pre-scaled exponential fog respects max_opacity floor.
    let t_heavy = eval_skinned_exp_fog_transmittance(
        500.0, 500.0, 50_000.0, 0.0, 0.01, 1_000.0, 0.001, 0.72, false,
    );
    assert_near(t_heavy, 1.0 - 0.72, 1e-5, "prescaled exp max_opacity floor");
}

#[test]
fn sun_directional_phase_scattering_boosts_sunward_over_antisun_and_horizon() {
    let base_insc = [0.16, 0.22, 0.34];
    let t_total = 0.55;
    let sun_dir = [1.0, 0.0, 0.0];

    let sunward = apply_skinned_fog_sun_inscatter(base_insc, t_total, [1.0, 0.0, 0.0], sun_dir, 0.65);
    let oblique = apply_skinned_fog_sun_inscatter(base_insc, t_total, [0.5, 0.866, 0.0], sun_dir, 0.65);
    let antisun = apply_skinned_fog_sun_inscatter(base_insc, t_total, [-1.0, 0.0, 0.0], sun_dir, 0.65);
    let disabled = apply_skinned_fog_sun_inscatter(base_insc, t_total, [1.0, 0.0, 0.0], sun_dir, 0.0);

    // Anti-sun and disabled must leave base inscatter untouched.
    assert_eq!(antisun, base_insc, "anti-sun must not add forward Mie scatter");
    assert_eq!(disabled, base_insc, "strength=0 must be an exact zero-op");

    // Sunward must strictly exceed oblique, which must strictly exceed anti-sun, with warm R > G > B shift.
    assert!(
        sunward[0] > oblique[0] && oblique[0] > antisun[0],
        "sunward R must exceed oblique and anti-sun: sun={sunward:?} obl={oblique:?} anti={antisun:?}"
    );
    let dr = sunward[0] - base_insc[0];
    let dg = sunward[1] - base_insc[1];
    let db = sunward[2] - base_insc[2];
    assert!(
        dr > dg && dg > db && db > 0.0,
        "sun inscatter boost must carry warm [1.18, 0.96, 0.72] tint: delta=({dr}, {dg}, {db})"
    );

    // Horizon view (|view.z| = 0) has stronger horizon_bias than elevated sun-aligned view.
    let high_sun = [0.3, 0.0, 0.9539];
    let high_sunward = apply_skinned_fog_sun_inscatter(base_insc, t_total, high_sun, high_sun, 0.65);
    assert!(
        sunward[0] > high_sunward[0],
        "horizon sunward scattering must exceed high-elevation sunward scattering: horiz={sunward:?} high={high_sunward:?}"
    );
}

#[test]
fn skip_inline_fog_and_viewmodel_140uu_guard_and_hdr_ceiling_preserved() {
    let mut fog = FogParams::height_fog([0.25, 0.40, 0.85], 0.0, 0.001, 10_000.0, 0.0, 0.95, 0.55);
    fog.is_slab = true;
    let sun_dir = [1.0, 0.0, 0.0];

    // 1. skip_inline_fog = true suppresses all inline fog even at far distance.
    let skipped = eval_skinned_height_fog(&fog, [0.0, 0.0, 100.0], [5_000.0, 0.0, 100.0], sun_dir, true);
    assert_eq!(skipped, SkinnedHeightFogEval::IDENTITY, "skip_inline_fog must suppress all fog");

    // 2. Viewmodel near-fog guard: eye_dist <= 140.0 uu NEVER fogs.
    assert_near(SKINNED_HEIGHT_FOG_MIN_DIST_UU, 140.0, 1e-6, "viewmodel guard constant");
    for d in [0.0_f32, 35.0, 100.0, 139.9, 140.0] {
        let vm = eval_skinned_height_fog(&fog, [0.0, 0.0, 100.0], [d, 0.0, 100.0], sun_dir, false);
        assert_eq!(vm, SkinnedHeightFogEval::IDENTITY, "viewmodel at dist={d} must remain fog-free");
    }
    let world_actor = eval_skinned_height_fog(&fog, [0.0, 0.0, 100.0], [500.0, 0.0, 100.0], sun_dir, false);
    assert!(
        world_actor.transmittance < 0.8 && world_actor.inscatter[2] > 0.1,
        "world actor beyond 140 uu must receive fog: {world_actor:?}"
    );

    // 3. SKINNED_HDR_CEILING = 16.0 and 16-byte aligned Globals size preserved.
    assert_near(SKINNED_HDR_CEILING, 16.0, 1e-6, "SKINNED_HDR_CEILING");
    assert_eq!(SKINNED_GLOBALS_BYTES, 416);
    assert_eq!(SKINNED_GLOBALS_BYTES % 16, 0);

    let bright = apply_skinned_height_fog_hdr(
        [24.0, 12.0, 6.0],
        SkinnedHeightFogEval {
            transmittance: 1.0,
            inscatter: [4.0, 2.0, 1.0],
        },
    );
    assert_near(bright[0], SKINNED_HDR_CEILING, 1e-5, "HDR ceiling peak R");
    assert_near(bright[1] / bright[0], 0.5, 1e-5, "HDR ceiling preserves G/R hue");
    assert_near(bright[2] / bright[0], 0.25, 1e-5, "HDR ceiling preserves B/R hue");

    let mid = apply_skinned_height_fog_hdr(
        [2.0, 4.0, 6.0],
        SkinnedHeightFogEval {
            transmittance: 0.5,
            inscatter: [0.25, 0.5, 0.75],
        },
    );
    assert_near(mid[0], 1.25, 1e-5, "mid HDR composite R");
    assert_near(mid[1], 2.50, 1e-5, "mid HDR composite G");
    assert_near(mid[2], 3.75, 1e-5, "mid HDR composite B");
}

#[test]
fn nan_inf_and_degenerate_inputs_are_safely_sanitized() {
    let fog = FogParams::height_fog([f32::NAN, f32::INFINITY, -2.0], -50.0, f32::NAN, f32::INFINITY, -1.0, 2.5, f32::INFINITY);

    let bad_eye = eval_skinned_height_fog(&fog, [f32::NAN, 0.0, 0.0], [500.0, 0.0, 0.0], [f32::NAN; 3], false);
    assert_eq!(bad_eye, SkinnedHeightFogEval::IDENTITY);

    let bad_frag = eval_skinned_height_fog(&fog, [0.0; 3], [f32::INFINITY, 0.0, 0.0], [0.0; 3], false);
    assert_eq!(bad_frag, SkinnedHeightFogEval::IDENTITY);

    let t_slab = eval_skinned_classic_slab_transmittance(
        f32::NAN, 0.0, 1_000.0, 100.0, 50.0, 0.0, 0.01, f32::NEG_INFINITY,
    );
    assert_near(t_slab, 1.0, 1e-6, "degenerate slab T");

    let t_exp = eval_skinned_exp_fog_transmittance(
        0.0, f32::INFINITY, 1_000.0, 0.0, 0.01, 0.0, 0.01, 1.0, true,
    );
    assert_near(t_exp, 1.0, 1e-6, "degenerate exp T");

    let sun_bad = apply_skinned_fog_sun_inscatter(
        [f32::NAN, -5.0, 999.0],
        f32::NAN,
        [0.0, 0.0, 0.0],
        [f32::INFINITY, 0.0, 0.0],
        f32::INFINITY,
    );
    assert!(sun_bad.iter().all(|c| c.is_finite() && *c >= 0.0 && *c <= SKINNED_HDR_CEILING));
    assert_near(sun_bad[0], 0.0, 1e-6, "NaN inscatter sanitized to 0");
    assert_near(sun_bad[1], 0.0, 1e-6, "negative inscatter sanitized to 0");
    assert_near(sun_bad[2], SKINNED_HDR_CEILING, 1e-6, "overshoot inscatter capped at 16.0");

    let hdr_bad = apply_skinned_height_fog_hdr(
        [f32::NAN, f32::NEG_INFINITY, f32::INFINITY],
        SkinnedHeightFogEval {
            transmittance: f32::NAN,
            inscatter: [f32::NAN, -1.0, 100.0],
        },
    );
    assert!(hdr_bad.iter().all(|c| c.is_finite() && *c >= 0.0 && *c <= SKINNED_HDR_CEILING));
}

#[test]
fn wgsl_shader_syntax_and_parity_invariants() {
    let wgsl = skinned_shader_wgsl();

    // Required exact BL2 HeightFog + sun-scattering symbols and guards.
    for needle in [
        "const SKINNED_HDR_CEILING: f32 = 16.0;",
        "const INV_LN2: f32 = 1.44269504;",
        "const SLAB_BOTTOM_Z: f32 = -262144.0;",
        "fog_parity_extra: vec4<f32>,",
        "fn apply_fog_sun_inscatter(",
        "fn eval_classic_slab_transmittance(",
        "fn eval_exp_fog_transmittance(",
        "let raw_ue3_exp = globals.fog_parity_extra.x > 0.5;",
        "let skip_inline_fog = globals.fog2_extra.w > 0.5;",
        "if (!skip_inline_fog && has_eye && (fog_max > 0.0 || fog2_max > 0.0) && eye_dist > 140.0)",
        "out_rgb = out_rgb * fog.transmittance + fog.inscatter;",
        "out_rgb = clamp_hdr_rgb(out_rgb, SKINNED_HDR_CEILING);",
    ] {
        assert!(wgsl.contains(needle), "missing required WGSL invariant: {needle}");
    }

    // Legacy pre-Wave-8 slab taper & ad-hoc blue_excess / near_weight workarounds must be retired.
    for forbidden in [
        "SLAB_TAPER_RATE",
        "blue_excess",
        "near_weight",
        "hdr_blue_fog",
        "globals.rim_color",
    ] {
        assert!(!wgsl.contains(forbidden), "legacy fog hack still present in WGSL: {forbidden}");
    }

    // Balanced braces sanity check.
    let open_braces = wgsl.matches('{').count();
    let close_braces = wgsl.matches('}').count();
    assert_eq!(open_braces, close_braces, "WGSL braces must be balanced");

    // Every non-comment runtime `pow(` must remain strictly `pow(max(..., 1e-6)` guarded.
    for line in wgsl.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || !trimmed.contains("pow(") {
            continue;
        }
        assert!(
            trimmed.contains("pow(max(") && trimmed.contains("1e-6)"),
            "unguarded pow() in skinned WGSL: {trimmed}"
        );
    }
}
